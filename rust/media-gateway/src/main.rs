use axum::{
    body::Body, extract::{Path, Query, State}, http::{header, HeaderMap, StatusCode},
    response::Response, routing::get, Json, Router,
};
use futures_util::{StreamExt, TryStreamExt};
use hmac::{Hmac, Mac};
use mux_media_core::{playlist_id_from, valid_id, valid_playlist_id, Playlist, Quality, Video, PLAYLIST_ENTRY_LIMIT};
use serde::Deserialize;
use serde_json::json;
use sha2::Sha256;
use std::{collections::{HashMap, HashSet, VecDeque}, process::Stdio, sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH}};
use subtle::ConstantTimeEq;
use tokio::{io::AsyncReadExt, process::Command, sync::{Mutex, RwLock, Semaphore}};

#[derive(Clone)]
struct App {
    catalog: Arc<HashMap<String, Video>>,
    // Operator-approved playlists. Listing one admits its entries for /video and /stream.
    playlists: Arc<HashSet<String>>,
    listed: Arc<RwLock<HashMap<String, Vec<Video>>>>,
    extractor: Arc<str>,
    token: Arc<str>,
    client: reqwest::Client,
    permits: Arc<Semaphore>,
    requests: Arc<Mutex<VecDeque<Instant>>>,
    audio_enabled: bool,
    // The JavaScript runtime yt-dlp solves YouTube's player challenges with.
    // Without one YouTube offers no progressive formats.
    js_runtime: Option<&'static str>,
    // `youtube:player_client=<name>` for yt-dlp, when the operator picks the
    // YouTube client whose stream URLs their network is served.
    player_client: Option<Arc<str>>,
}
type Failure = (StatusCode, Json<serde_json::Value>);
fn error(status: StatusCode, code: &str) -> Failure {
    (status, Json(json!({"error": {"code": code}})))
}

/// How long a signed stream path stays valid. Players re-request ranges while
/// they play, so it covers a long video, but it is bound to one video and format.
const TICKET_TTL_SECS: u64 = 4 * 60 * 60;

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl App {
    fn ticket_mac(&self, id: &str, settings: &StreamQuery, expires: u64) -> Hmac<Sha256> {
        let mut mac = Hmac::<Sha256>::new_from_slice(self.token.as_bytes()).expect("HMAC accepts any key length");
        mac.update(format!("v1\n{id}\n{}\n{}\n{expires}", settings.quality.as_str(), settings.audio_only).as_bytes());
        mac
    }

    // A stream path for players that cannot send headers. The bearer token never enters the URL.
    fn ticket_path(&self, id: &str, settings: &StreamQuery, now: u64) -> String {
        let expires = now + TICKET_TTL_SECS;
        let signature: String = self.ticket_mac(id, settings, expires).finalize().into_bytes()
            .iter().map(|b| format!("{b:02x}")).collect();
        format!("/stream/{id}?quality={}&audio_only={}&expires={expires}&signature={signature}",
            settings.quality.as_str(), settings.audio_only)
    }

    fn ticket_valid(&self, id: &str, settings: &StreamQuery, now: u64) -> bool {
        let (Some(expires), Some(signature)) = (settings.expires, settings.signature.as_deref()) else { return false };
        if expires <= now || expires > now + TICKET_TTL_SECS || signature.len() != 64 {
            return false;
        }
        let Some(bytes) = (0..64).step_by(2)
            .map(|i| signature.get(i..i + 2).and_then(|pair| u8::from_str_radix(pair, 16).ok()))
            .collect::<Option<Vec<u8>>>() else { return false };
        self.ticket_mac(id, settings, expires).verify_slice(&bytes).is_ok()
    }

    async fn authorize(&self, headers: &HeaderMap) -> Result<(), Failure> {
        let actual = headers.get(header::AUTHORIZATION).and_then(|h| h.to_str().ok())
            .and_then(|h| h.strip_prefix("Bearer ")).unwrap_or("");
        if !bool::from(actual.as_bytes().ct_eq(self.token.as_bytes())) {
            return Err(error(StatusCode::UNAUTHORIZED, "unauthorized"));
        }
        self.take_quota().await
    }

    // Stream requests carry either the bearer header or a valid ticket; both count against the quota.
    async fn authorize_stream(&self, headers: &HeaderMap, id: &str, settings: &StreamQuery) -> Result<(), Failure> {
        if headers.contains_key(header::AUTHORIZATION) {
            return self.authorize(headers).await;
        }
        if !valid_id(id) || !self.ticket_valid(id, settings, unix_now()) {
            return Err(error(StatusCode::UNAUTHORIZED, "unauthorized"));
        }
        self.take_quota().await
    }

    async fn take_quota(&self) -> Result<(), Failure> {
        let mut requests = self.requests.lock().await;
        let now = Instant::now();
        while requests.front().is_some_and(|t| now.duration_since(*t) >= Duration::from_secs(60)) {
            requests.pop_front();
        }
        if requests.len() >= 60 {
            return Err(error(StatusCode::TOO_MANY_REQUESTS, "rate_limited"));
        }
        requests.push_back(now);
        Ok(())
    }

    async fn lookup(&self, id: &str) -> Result<Video, Failure> {
        if !valid_id(id) {
            return Err(error(StatusCode::BAD_REQUEST, "invalid_video_id"));
        }
        if let Some(video) = self.catalog.get(id) {
            return Ok(video.clone());
        }
        self.listed.read().await.values().flatten().find(|v| v.id == id).cloned()
            .ok_or_else(|| error(StatusCode::NOT_FOUND, "not_in_authorized_catalog"))
    }
}

#[derive(Deserialize)]
struct Search { q: String }
#[derive(Deserialize, Default)]
struct StreamQuery {
    #[serde(default)] quality: Quality,
    #[serde(default)] audio_only: bool,
    expires: Option<u64>,
    signature: Option<String>,
}

async fn health() -> Json<serde_json::Value> { Json(json!({"ok": true})) }

async fn search(State(app): State<App>, headers: HeaderMap, Query(query): Query<Search>)
    -> Result<Json<Vec<Video>>, Failure> {
    app.authorize(&headers).await?;
    let q = query.q.trim().to_lowercase();
    if q.is_empty() || q.len() > 200 {
        return Err(error(StatusCode::BAD_REQUEST, "invalid_query"));
    }
    let mut hits: Vec<_> = app.catalog.values().filter(|v|
        v.title.to_lowercase().contains(&q) || v.channel.to_lowercase().contains(&q))
        .cloned().collect();
    hits.sort_by(|a, b| a.id.cmp(&b.id));
    hits.truncate(10);
    Ok(Json(hits))
}

async fn video(State(app): State<App>, headers: HeaderMap, Path(id): Path<String>)
    -> Result<Json<Video>, Failure> {
    app.authorize(&headers).await?;
    Ok(Json(app.lookup(&id).await?))
}

// Bounded extractor run: fixed arguments, 25 s timeout, 2 MiB output cap, no stdin/stderr.
async fn run_extractor(program: &str, args: &[&str]) -> Result<Vec<u8>, Failure> {
    let mut child = Command::new(program).args(args)
        .stdin(Stdio::null()).stderr(Stdio::null()).stdout(Stdio::piped()).kill_on_drop(true)
        .spawn().map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "extractor_unavailable"))?;
    let stdout = child.stdout.take().ok_or_else(|| error(StatusCode::BAD_GATEWAY, "extractor_failed"))?;
    let mut bytes = Vec::new();
    let result = tokio::time::timeout(Duration::from_secs(25), async {
        stdout.take(2_097_153).read_to_end(&mut bytes).await?;
        if bytes.len() > 2_097_152 {
            return Err(std::io::Error::other("extractor output limit"));
        }
        child.wait().await
    }).await;
    match result {
        Ok(Ok(status)) if status.success() => Ok(bytes),
        _ => {
            let _ = child.kill().await;
            Err(error(StatusCode::BAD_GATEWAY, "extractor_failed_or_restricted"))
        }
    }
}

#[derive(Deserialize)]
struct Extraction {
    url: String,
    #[serde(default)] http_headers: HashMap<String, String>,
}

/// Request headers the extractor's stream URL was issued for. googlevideo
/// refuses a signed URL fetched with another client's User-Agent; only these
/// descriptive headers are carried over, never cookies or authorization.
fn upstream_headers(extracted: &HashMap<String, String>) -> HeaderMap {
    const CARRIED: [header::HeaderName; 4] = [header::USER_AGENT, header::ACCEPT,
        header::ACCEPT_LANGUAGE, header::HeaderName::from_static("sec-fetch-mode")];
    let mut out = HeaderMap::new();
    for (name, value) in extracted {
        let Ok(name) = header::HeaderName::try_from(name.as_str()) else { continue };
        let Ok(value) = header::HeaderValue::from_str(value) else { continue };
        if CARRIED.contains(&name) { out.insert(name, value); }
    }
    out
}

/// `MEDIA_JS_RUNTIME`: one of the runtimes yt-dlp supports, or unset.
fn js_runtime(raw: Option<&str>) -> Result<Option<&'static str>, String> {
    match raw {
        None | Some("") => Ok(None),
        Some(name) => ["deno", "node", "bun", "quickjs"].into_iter().find(|&r| r == name)
            .map(Some).ok_or_else(|| format!("MEDIA_JS_RUNTIME must be deno, node, bun or quickjs, not {name:?}")),
    }
}

fn approved_media_url(raw: &str) -> Option<reqwest::Url> {
    let url = reqwest::Url::parse(raw).ok()?;
    let host = url.host_str()?;
    if url.scheme() == "https" && url.port_or_known_default() == Some(443)
        && url.username().is_empty() && url.password().is_none()
        && host.ends_with(".googlevideo.com") {
        Some(url)
    } else { None }
}

/// `MEDIA_PLAYER_CLIENT`: a yt-dlp YouTube client name, as its extractor argument.
fn player_client(raw: Option<&str>) -> Result<Option<Arc<str>>, String> {
    match raw {
        None | Some("") => Ok(None),
        Some(name) if name.len() <= 32 && name.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') =>
            Ok(Some(format!("youtube:player_client={name}").into())),
        Some(name) => Err(format!("MEDIA_PLAYER_CLIENT must be lowercase letters and underscores, not {name:?}")),
    }
}

// Only operator-approved IDs reach the extractor. No arbitrary URLs, cookies,
// downloaded files, or challenge/DRM bypass options.
async fn resolve(program: &str, js_runtime: Option<&str>, player_client: Option<&str>, id: &str,
    settings: &StreamQuery) -> Result<(reqwest::Url, HeaderMap), Failure> {
    let url = format!("https://www.youtube.com/watch?v={id}");
    let mut args = vec!["--ignore-config"];
    if let Some(runtime) = js_runtime { args.extend(["--js-runtimes", runtime]); }
    if let Some(client) = player_client { args.extend(["--extractor-args", client]); }
    args.extend(["--no-playlist", "--skip-download", "--dump-single-json", "--no-warnings", "-f",
        settings.quality.progressive_selector(settings.audio_only), "--", &url]);
    let bytes = run_extractor(program, &args).await?;
    let data: Extraction = serde_json::from_slice(&bytes)
        .map_err(|_| error(StatusCode::BAD_GATEWAY, "format_unavailable"))?;
    let media = approved_media_url(&data.url).ok_or_else(|| error(StatusCode::BAD_GATEWAY, "invalid_upstream"))?;
    Ok((media, upstream_headers(&data.http_headers)))
}

#[derive(Deserialize)]
struct FlatThumbnail { url: String }
#[derive(Deserialize)]
struct FlatEntry {
    id: Option<String>,
    title: Option<String>,
    channel: Option<String>,
    uploader: Option<String>,
    duration: Option<f64>,
    #[serde(default)] thumbnails: Vec<FlatThumbnail>,
}
#[derive(Deserialize)]
struct FlatPlaylist {
    title: Option<String>,
    #[serde(default)] entries: Vec<FlatEntry>,
}

fn approved_thumbnail(raw: &str) -> Option<String> {
    let url = reqwest::Url::parse(raw).ok()?;
    let host = url.host_str()?;
    (url.scheme() == "https" && url.username().is_empty() && url.password().is_none()
        && (host == "i.ytimg.com" || host.ends_with(".ytimg.com"))).then(|| url.to_string())
}

// Keeps entries with a valid video ID, once each, in playlist order, up to the limit.
fn parse_playlist(id: &str, bytes: &[u8]) -> Result<Playlist, Failure> {
    let flat: FlatPlaylist = serde_json::from_slice(bytes)
        .map_err(|_| error(StatusCode::BAD_GATEWAY, "playlist_unavailable"))?;
    let mut seen = HashSet::new();
    let entries = flat.entries.into_iter().filter_map(|entry| {
        let video_id = entry.id.filter(|v| valid_id(v))?;
        seen.insert(video_id.clone()).then(|| Video {
            title: entry.title.unwrap_or_default(),
            channel: entry.channel.or(entry.uploader).unwrap_or_default(),
            duration: entry.duration.filter(|d| d.is_finite() && *d >= 0.0).map(|d| d.round() as u64),
            thumbnail: entry.thumbnails.iter().rev().find_map(|t| approved_thumbnail(&t.url)),
            description: None,
            id: video_id,
        })
    }).take(PLAYLIST_ENTRY_LIMIT).collect();
    Ok(Playlist { id: id.to_owned(), title: flat.title.unwrap_or_default(), entries })
}

async fn playlist(State(app): State<App>, headers: HeaderMap, Path(id): Path<String>)
    -> Result<Json<Playlist>, Failure> {
    app.authorize(&headers).await?;
    if !valid_playlist_id(&id) {
        return Err(error(StatusCode::BAD_REQUEST, "invalid_playlist_id"));
    }
    if !app.playlists.contains(&id) {
        return Err(error(StatusCode::NOT_FOUND, "playlist_not_approved"));
    }
    let _permit = app.permits.clone().try_acquire_owned()
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "stream_capacity"))?;
    let url = format!("https://www.youtube.com/playlist?list={id}");
    let items = format!("1:{PLAYLIST_ENTRY_LIMIT}");
    let bytes = run_extractor(&app.extractor, &["--ignore-config", "--flat-playlist", "--skip-download",
        "--dump-single-json", "--no-warnings", "--playlist-items", &items, "--", &url]).await?;
    let listing = parse_playlist(&id, &bytes)?;
    app.listed.write().await.insert(id, listing.entries.clone());
    Ok(Json(listing))
}

async fn ticket(State(app): State<App>, headers: HeaderMap, Path(id): Path<String>,
    Query(settings): Query<StreamQuery>) -> Result<Json<serde_json::Value>, Failure> {
    app.authorize(&headers).await?;
    app.lookup(&id).await?;
    if settings.audio_only && !app.audio_enabled {
        return Err(error(StatusCode::FORBIDDEN, "audio_only_disabled"));
    }
    let now = unix_now();
    Ok(Json(json!({"path": app.ticket_path(&id, &settings, now), "expires": now + TICKET_TTL_SECS})))
}

async fn stream(State(app): State<App>, headers: HeaderMap, Path(id): Path<String>,
    Query(settings): Query<StreamQuery>) -> Result<Response, Failure> {
    app.authorize_stream(&headers, &id, &settings).await?;
    app.lookup(&id).await?;
    if settings.audio_only && !app.audio_enabled {
        return Err(error(StatusCode::FORBIDDEN, "audio_only_disabled"));
    }
    let permit = app.permits.clone().try_acquire_owned()
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "stream_capacity"))?;
    let (url, upstream) = resolve(&app.extractor, app.js_runtime, app.player_client.as_deref(), &id, &settings).await?;
    // googlevideo serves bytes only for a
    // `range=` query parameter of at most UPSTREAM_CHUNK bytes; a Range header is
    // refused. The client's range is answered by fetching those chunks in order.
    let (url, total) = media_length(&app.client, &upstream, url).await?;
    let requested = match headers.get(header::RANGE) {
        Some(value) => Some(parse_range(value.to_str().unwrap_or(""))
            .ok_or_else(|| error(StatusCode::BAD_REQUEST, "invalid_range"))?),
        None => None,
    };
    let (first, last) = match requested.map(|r| r.resolve(total)) {
        None => (0, total - 1),
        Some(Some(span)) => span,
        Some(None) => return Response::builder().status(StatusCode::RANGE_NOT_SATISFIABLE)
            .header(header::CONTENT_RANGE, format!("bytes */{total}")).body(Body::empty())
            .map_err(|_| error(StatusCode::BAD_GATEWAY, "stream_failed")),
    };
    let spans = chunk_spans(first, last);
    let client = app.client.clone();
    let fetch = move |(from, to): (u64, u64)| {
        let client = client.clone();
        let upstream = upstream.clone();
        // Appended as text: re-serializing the query would re-encode the
        // signed parameters and void the signature.
        let part = format!("{url}&range={from}-{to}");
        async move {
            let response = client.get(part).headers(upstream).send().await.map_err(std::io::Error::other)?;
            if !response.status().is_success() {
                return Err(std::io::Error::other("upstream refused a chunk"));
            }
            Ok(response)
        }
    };
    // The first chunk is fetched before answering so a refusal is a clean 502.
    let head = fetch(spans[0]).await.map_err(|_| error(StatusCode::BAD_GATEWAY, "upstream_denied"))?;
    let content_type = head.headers().get(header::CONTENT_TYPE).cloned()
        .unwrap_or_else(|| header::HeaderValue::from_static("video/mp4"));
    let rest = futures_util::stream::iter(spans.into_iter().skip(1)).then(fetch);
    let parts = futures_util::stream::once(async move { Ok(head) }).chain(rest)
        .map_ok(|response| response.bytes_stream().map_err(std::io::Error::other))
        .try_flatten();
    let mut out = Response::builder()
        .status(if requested.is_some() { StatusCode::PARTIAL_CONTENT } else { StatusCode::OK })
        .header(header::CACHE_CONTROL, "no-store").header(header::CONTENT_TYPE, content_type)
        .header(header::ACCEPT_RANGES, "bytes").header(header::CONTENT_LENGTH, last - first + 1);
    if requested.is_some() {
        out = out.header(header::CONTENT_RANGE, format!("bytes {first}-{last}/{total}"));
    }
    // The permit lives with the streamed body and is released on disconnect.
    let body = parts.map(move |chunk| { let _ = &permit; chunk });
    out.body(Body::from_stream(body)).map_err(|_| error(StatusCode::BAD_GATEWAY, "stream_failed"))
}

/// The media's exact length: `clen` when the URL carries it, otherwise from a
/// HEAD request. googlevideo may redirect HEAD to another of its hosts; up to
/// three redirects are followed, each checked like the extracted URL, and the
/// host that answered is the one streamed from.
async fn media_length(client: &reqwest::Client, upstream: &HeaderMap, mut url: reqwest::Url)
    -> Result<(reqwest::Url, u64), Failure> {
    let unavailable = || error(StatusCode::BAD_GATEWAY, "format_unavailable");
    if let Some(n) = url.query_pairs().find(|(k, _)| k == "clen").and_then(|(_, v)| v.parse::<u64>().ok()) {
        return if n > 0 { Ok((url, n)) } else { Err(unavailable()) };
    }
    for _ in 0..4 {
        let response = client.head(url.clone()).headers(upstream.clone()).send().await.map_err(|_| unavailable())?;
        if response.status().is_redirection() {
            let next = response.headers().get(header::LOCATION).and_then(|v| v.to_str().ok())
                .and_then(|location| url.join(location).ok())
                .and_then(|next| approved_media_url(next.as_str()))
                .ok_or_else(|| error(StatusCode::BAD_GATEWAY, "invalid_upstream"))?;
            url = next;
            continue;
        }
        if !response.status().is_success() {
            return Err(error(StatusCode::BAD_GATEWAY, "upstream_denied"));
        }
        let n = response.headers().get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok()).filter(|&n| n > 0).ok_or_else(unavailable)?;
        return Ok((url, n));
    }
    Err(error(StatusCode::BAD_GATEWAY, "invalid_upstream"))
}

/// The most bytes googlevideo serves for one `range=` request.
const UPSTREAM_CHUNK: u64 = 10 * 1024 * 1024;

/// A single `bytes=` range: `a-b`, `a-` or the suffix `-n`.
#[derive(Clone, Copy, Debug, PartialEq)]
enum ByteRange { From(u64, Option<u64>), Suffix(u64) }

impl ByteRange {
    /// The inclusive span within `total` bytes, or None when unsatisfiable.
    fn resolve(self, total: u64) -> Option<(u64, u64)> {
        match self {
            Self::From(first, _) if first >= total => None,
            Self::From(first, last) => Some((first, last.map_or(total - 1, |l| l.min(total - 1)))),
            Self::Suffix(0) => None,
            Self::Suffix(n) => Some((total.saturating_sub(n), total - 1)),
        }
    }
}

fn parse_range(value: &str) -> Option<ByteRange> {
    let spec = value.strip_prefix("bytes=")?;
    if value.len() > 100 || spec.contains(',') { return None; }
    let (a, b) = spec.trim().split_once('-')?;
    let number = |t: &str| (!t.is_empty() && t.bytes().all(|c| c.is_ascii_digit())).then(|| t.parse::<u64>().ok()).flatten();
    match (a.is_empty(), b.is_empty()) {
        (true, false) => Some(ByteRange::Suffix(number(b)?)),
        (false, true) => Some(ByteRange::From(number(a)?, None)),
        (false, false) => {
            let (first, last) = (number(a)?, number(b)?);
            (first <= last).then_some(ByteRange::From(first, Some(last)))
        }
        (true, true) => None,
    }
}

/// `first..=last` split into consecutive spans of at most UPSTREAM_CHUNK bytes.
fn chunk_spans(first: u64, last: u64) -> Vec<(u64, u64)> {
    let mut spans = Vec::new();
    let mut from = first;
    while from <= last {
        let to = last.min(from + UPSTREAM_CHUNK - 1);
        spans.push((from, to));
        from = to + 1;
    }
    spans
}

fn router(app: App) -> Router {
    Router::new().route("/health", get(health)).route("/search", get(search))
        .route("/video/{id}", get(video)).route("/playlist/{id}", get(playlist))
        .route("/ticket/{id}", get(ticket))
        .route("/stream/{id}", get(stream).head(|| async { StatusCode::METHOD_NOT_ALLOWED })).with_state(app)
}

fn load_catalog(bytes: &[u8]) -> Result<HashMap<String, Video>, Box<dyn std::error::Error>> {
    let videos: Vec<Video> = serde_json::from_slice(bytes)?;
    let mut catalog = HashMap::new();
    for video in videos {
        if !valid_id(&video.id) || catalog.insert(video.id.clone(), video).is_some() {
            return Err("invalid or duplicate catalog entry".into());
        }
    }
    Ok(catalog)
}

fn load_playlists(bytes: &[u8]) -> Result<HashSet<String>, Box<dyn std::error::Error>> {
    // Each entry is a playlist ID or its youtube.com link.
    let ids: Vec<String> = serde_json::from_slice(bytes)?;
    let mut playlists = HashSet::new();
    for entry in ids {
        let Some(id) = playlist_id_from(&entry) else {
            return Err("invalid approved playlist".into());
        };
        if !playlists.insert(id) {
            return Err("invalid or duplicate approved playlist".into());
        }
    }
    Ok(playlists)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let token = std::env::var("MEDIA_GATEWAY_TOKEN")?;
    if token.len() < 32 { return Err("MEDIA_GATEWAY_TOKEN requires at least 32 characters".into()); }
    let path = std::env::var("MEDIA_CATALOG").unwrap_or_else(|_| "catalog.json".into());
    let catalog = load_catalog(&tokio::fs::read(path).await?)?;
    let playlists = match std::env::var("MEDIA_PLAYLISTS") {
        Ok(path) => load_playlists(&tokio::fs::read(path).await?)?,
        Err(_) => HashSet::new(),
    };
    let client = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10)).read_timeout(Duration::from_secs(30))
        .no_proxy().build()?;
    let app = App { catalog: Arc::new(catalog), playlists: Arc::new(playlists),
        listed: Arc::new(RwLock::new(HashMap::new())),
        extractor: std::env::var("MEDIA_EXTRACTOR").unwrap_or_else(|_| "yt-dlp".into()).into(),
        token: token.into(), client,
        permits: Arc::new(Semaphore::new(4)), requests: Arc::new(Mutex::new(VecDeque::new())),
        audio_enabled: matches!(std::env::var("MEDIA_ENABLE_AUDIO_ONLY").as_deref(), Ok("true")),
        js_runtime: js_runtime(std::env::var("MEDIA_JS_RUNTIME").ok().as_deref())?,
        player_client: player_client(std::env::var("MEDIA_PLAYER_CLIENT").ok().as_deref())? };
    let bind = std::env::var("MEDIA_BIND").unwrap_or_else(|_| "127.0.0.1:8080".into());
    let listener = tokio::net::TcpListener::bind(bind).await?;
    axum::serve(listener, router(app)).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use std::os::unix::fs::PermissionsExt;
    use tower::ServiceExt;

    const TOKEN: &str = "0123456789abcdef0123456789abcdef";
    const LIST: &str = "PLrAXtmErZgOeiKm4sgNOknGvNjby9efdf";

    fn app(extractor: &str, playlists: &[&str]) -> App {
        App { catalog: Arc::new(HashMap::new()),
            playlists: Arc::new(playlists.iter().map(|p| p.to_string()).collect()),
            listed: Arc::new(RwLock::new(HashMap::new())), extractor: extractor.into(),
            token: TOKEN.into(), client: reqwest::Client::new(),
            permits: Arc::new(Semaphore::new(4)), requests: Arc::new(Mutex::new(VecDeque::new())),
            audio_enabled: false, js_runtime: None, player_client: None }
    }

    // A stand-in extractor that prints `output` only when called with the exact
    // flat-playlist arguments for LIST, and exits with `code`.
    fn fake_extractor(name: &str, output: &str, code: i32) -> String {
        let path = std::env::temp_dir().join(format!("mux-gateway-{name}-{}", std::process::id()));
        let expected = format!("--ignore-config --flat-playlist --skip-download --dump-single-json \
            --no-warnings --playlist-items 1:{PLAYLIST_ENTRY_LIMIT} -- https://www.youtube.com/playlist?list={LIST}");
        std::fs::write(&path, format!("#!/bin/sh\n[ \"$*\" = '{expected}' ] || exit 3\ncat <<'JSON'\n{output}\nJSON\nexit {code}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path.to_string_lossy().into_owned()
    }

    async fn get(app: &App, path: &str, token: Option<&str>) -> (StatusCode, serde_json::Value) {
        let mut request = Request::get(path);
        if let Some(token) = token { request = request.header(header::AUTHORIZATION, format!("Bearer {token}")); }
        let response = router(app.clone()).oneshot(request.body(Body::empty()).unwrap()).await.unwrap();
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null))
    }

    const LISTING: &str = r#"{"id":"PLrAXtmErZgOeiKm4sgNOknGvNjby9efdf","title":"Approved list","entries":[
        {"id":"aaaaaaaaaaa","title":"One","channel":"Owner","duration":61.6,
         "thumbnails":[{"url":"https://i.ytimg.com/vi/aaaaaaaaaaa/hq.jpg"},{"url":"https://evil.test/x.jpg"}]},
        {"id":"--help","title":"Injected"},
        {"id":"aaaaaaaaaaa","title":"Duplicate"},
        {"id":"bbbbbbbbbbb","title":"Two","uploader":"Uploader","duration":null},
        {"title":"No id"}]}"#;

    #[test]
    fn only_descriptive_extractor_headers_reach_googlevideo() {
        let extracted: HashMap<String, String> = [("User-Agent", "Mozilla/5.0 (TV)"),
            ("Accept-Language", "en-us"), ("Sec-Fetch-Mode", "navigate"), ("Cookie", "SID=secret"),
            ("Authorization", "Bearer x"), ("Host", "evil.test"), ("Accept", "bad\nvalue")]
            .into_iter().map(|(k, v)| (k.into(), v.into())).collect();
        let carried = upstream_headers(&extracted);
        assert_eq!(carried.get(header::USER_AGENT).unwrap(), "Mozilla/5.0 (TV)");
        assert_eq!(carried.get(header::ACCEPT_LANGUAGE).unwrap(), "en-us");
        assert_eq!(carried.get("sec-fetch-mode").unwrap(), "navigate");
        assert_eq!(carried.len(), 3);
    }

    #[test]
    fn js_runtime_is_one_yt_dlp_supports() {
        assert_eq!(js_runtime(None), Ok(None));
        assert_eq!(js_runtime(Some("node")), Ok(Some("node")));
        for bad in ["python", "node --exec", "--remote-components"] { assert!(js_runtime(Some(bad)).is_err(), "{bad}"); }
    }

    #[tokio::test]
    async fn resolving_names_the_js_runtime_and_keeps_the_stream_headers() {
        let path = std::env::temp_dir().join(format!("mux-gateway-resolve-{}", std::process::id()));
        let selector = Quality::default().progressive_selector(false);
        let expected = format!("--ignore-config --js-runtimes node --extractor-args youtube:player_client=tv_simply \
            --no-playlist --skip-download \
            --dump-single-json --no-warnings -f {selector} -- https://www.youtube.com/watch?v=aaaaaaaaaaa");
        std::fs::write(&path, format!("#!/bin/sh\n[ \"$*\" = '{expected}' ] || exit 3\n\
            echo '{{\"url\":\"https://r1.googlevideo.com/videoplayback?c=TVHTML5\",\"http_headers\":{{\"User-Agent\":\"TV\",\"Cookie\":\"x\"}}}}'\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let settings: StreamQuery = serde_json::from_value(json!({})).unwrap();
        let (url, headers) = resolve(path.to_str().unwrap(), Some("node"),
            player_client(Some("tv_simply")).unwrap().as_deref(), "aaaaaaaaaaa", &settings).await.unwrap();
        assert_eq!(url.host_str(), Some("r1.googlevideo.com"));
        assert_eq!(headers.get(header::USER_AGENT).unwrap(), "TV");
        assert!(headers.get(header::COOKIE).is_none());
        assert!(resolve(path.to_str().unwrap(), None, None, "aaaaaaaaaaa", &settings).await.is_err());
        for bad in ["tv simply", "web;x", "TV", "a,b"] { assert!(player_client(Some(bad)).is_err(), "{bad}"); }
        assert_eq!(player_client(None), Ok(None));
    }

    #[test]
    fn only_https_googlevideo_urls_accepted() {
        assert!(approved_media_url("https://r1.googlevideo.com/path").is_some());
        for url in ["http://r1.googlevideo.com/path", "https://googlevideo.com.evil.test/path",
            "https://127.0.0.1/path", "https://user@r1.googlevideo.com/path",
            "https://r1.googlevideo.com:444/path"] {
            assert!(approved_media_url(url).is_none(), "{url}");
        }
    }

    #[test]
    fn playlist_listing_keeps_valid_unique_entries_in_order() {
        let list = parse_playlist(LIST, LISTING.as_bytes()).unwrap();
        assert_eq!(list.title, "Approved list");
        let ids: Vec<_> = list.entries.iter().map(|v| v.id.as_str()).collect();
        assert_eq!(ids, ["aaaaaaaaaaa", "bbbbbbbbbbb"]);
        assert_eq!(list.entries[0].duration, Some(62));
        assert_eq!(list.entries[0].thumbnail.as_deref(), Some("https://i.ytimg.com/vi/aaaaaaaaaaa/hq.jpg"));
        assert_eq!(list.entries[1].channel, "Uploader");
        assert_eq!(list.entries[1].thumbnail, None);
    }

    #[test]
    fn playlist_listing_is_capped() {
        let entries: Vec<_> = (0..PLAYLIST_ENTRY_LIMIT + 5).map(|n| json!({"id": format!("v{n:010}")})).collect();
        let bytes = serde_json::to_vec(&json!({"title": "Long", "entries": entries})).unwrap();
        assert_eq!(parse_playlist(LIST, &bytes).unwrap().entries.len(), PLAYLIST_ENTRY_LIMIT);
        assert!(parse_playlist(LIST, b"not json").is_err());
    }

    #[test]
    fn byte_ranges_parse_and_resolve() {
        assert_eq!(parse_range("bytes=0-"), Some(ByteRange::From(0, None)));
        assert_eq!(parse_range("bytes=5-9"), Some(ByteRange::From(5, Some(9))));
        assert_eq!(parse_range("bytes=-500"), Some(ByteRange::Suffix(500)));
        for bad in ["bytes=9-5", "bytes=-", "bytes=0-1,4-5", "items=0-1", "bytes=a-b", "bytes=+1-2"] {
            assert_eq!(parse_range(bad), None, "{bad}");
        }
        assert_eq!(ByteRange::From(0, None).resolve(100), Some((0, 99)));
        assert_eq!(ByteRange::From(90, Some(500)).resolve(100), Some((90, 99)));
        assert_eq!(ByteRange::From(100, None).resolve(100), None);
        assert_eq!(ByteRange::Suffix(30).resolve(100), Some((70, 99)));
        assert_eq!(ByteRange::Suffix(300).resolve(100), Some((0, 99)));
    }

    #[test]
    fn spans_cover_the_range_in_upstream_sized_chunks() {
        let spans = chunk_spans(5, 2 * UPSTREAM_CHUNK + 10);
        assert_eq!(spans.len(), 3);
        assert_eq!(spans[0], (5, UPSTREAM_CHUNK + 4));
        assert_eq!(spans[2].1, 2 * UPSTREAM_CHUNK + 10);
        assert!(spans.windows(2).all(|w| w[1].0 == w[0].1 + 1 && w[0].1 - w[0].0 + 1 == UPSTREAM_CHUNK));
        assert_eq!(chunk_spans(7, 7), vec![(7, 7)]);
    }

    #[test]
    fn approved_playlists_file_is_strict() {
        assert_eq!(load_playlists(format!("[\"{LIST}\"]").as_bytes()).unwrap().len(), 1);
        assert!(load_playlists(format!("[\"{LIST}\",\"{LIST}\"]").as_bytes()).is_err());
        assert!(load_playlists(b"[\"LLabcdefghijklmnop\"]").is_err());
        let link = format!("[\"https://youtube.com/playlist?list={LIST}&si=abc\"]");
        assert!(load_playlists(link.as_bytes()).unwrap().contains(LIST));
        assert!(load_playlists(format!("[\"{LIST}\",\"https://www.youtube.com/playlist?list={LIST}\"]").as_bytes()).is_err());
    }

    #[tokio::test]
    async fn playlist_route_requires_auth_valid_id_and_approval() {
        let app = app("/nonexistent/extractor", &[LIST]);
        assert_eq!(get(&app, &format!("/playlist/{LIST}"), None).await.0, StatusCode::UNAUTHORIZED);
        assert_eq!(get(&app, &format!("/playlist/{LIST}"), Some("wrong")).await.0, StatusCode::UNAUTHORIZED);
        let (status, body) = get(&app, "/playlist/LLabcdefghijklmnop", Some(TOKEN)).await;
        assert_eq!((status, body["error"]["code"].as_str()), (StatusCode::BAD_REQUEST, Some("invalid_playlist_id")));
        let (status, body) = get(&app, "/playlist/PLnotApprovedButValid", Some(TOKEN)).await;
        assert_eq!((status, body["error"]["code"].as_str()), (StatusCode::NOT_FOUND, Some("playlist_not_approved")));
        let (status, body) = get(&app, &format!("/playlist/{LIST}"), Some(TOKEN)).await;
        assert_eq!((status, body["error"]["code"].as_str()), (StatusCode::SERVICE_UNAVAILABLE, Some("extractor_unavailable")));
    }

    #[tokio::test]
    async fn listing_an_approved_playlist_admits_its_entries() {
        let app = app(&fake_extractor("ok", LISTING, 0), &[LIST]);
        assert_eq!(get(&app, "/video/aaaaaaaaaaa", Some(TOKEN)).await.0, StatusCode::NOT_FOUND);
        let (status, body) = get(&app, &format!("/playlist/{LIST}"), Some(TOKEN)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["id"], LIST);
        assert_eq!(body["entries"].as_array().unwrap().len(), 2);
        let (status, body) = get(&app, "/video/bbbbbbbbbbb", Some(TOKEN)).await;
        assert_eq!((status, body["title"].as_str()), (StatusCode::OK, Some("Two")));
        assert_eq!(get(&app, "/video/ccccccccccc", Some(TOKEN)).await.0, StatusCode::NOT_FOUND);
        let (status, body) = get(&app, "/stream/bbbbbbbbbbb?audio_only=true", Some(TOKEN)).await;
        assert_eq!((status, body["error"]["code"].as_str()), (StatusCode::FORBIDDEN, Some("audio_only_disabled")));
    }

    #[tokio::test]
    async fn tickets_authorize_one_video_and_format_until_they_expire() {
        let app = app(&fake_extractor("ticket", LISTING, 0), &[LIST]);
        assert_eq!(get(&app, "/ticket/bbbbbbbbbbb", Some(TOKEN)).await.0, StatusCode::NOT_FOUND);
        assert_eq!(get(&app, &format!("/playlist/{LIST}"), Some(TOKEN)).await.0, StatusCode::OK);
        assert_eq!(get(&app, "/ticket/bbbbbbbbbbb", None).await.0, StatusCode::UNAUTHORIZED);
        let (status, body) = get(&app, "/ticket/bbbbbbbbbbb?quality=720", Some(TOKEN)).await;
        assert_eq!(status, StatusCode::OK);
        let path = body["path"].as_str().unwrap();
        assert!(path.starts_with("/stream/bbbbbbbbbbb?quality=720&audio_only=false&expires="), "{path}");
        assert!(!path.contains(TOKEN));

        let query = |raw: &str| -> StreamQuery {
            serde_urlencoded::from_str(raw.split_once('?').unwrap().1).unwrap()
        };
        let now = unix_now();
        let signed = query(path);
        assert!(app.ticket_valid("bbbbbbbbbbb", &signed, now));
        assert!(!app.ticket_valid("aaaaaaaaaaa", &signed, now));
        assert!(!app.ticket_valid("bbbbbbbbbbb", &signed, now + TICKET_TTL_SECS + 1));
        assert!(!app.ticket_valid("bbbbbbbbbbb", &query(&path.replace("quality=720", "quality=1080")), now));
        assert!(!app.ticket_valid("bbbbbbbbbbb", &query(&path.replace("audio_only=false", "audio_only=true")), now));
        let forged = format!("{}{}", &path[..path.len() - 1], if path.ends_with('0') { '1' } else { '0' });
        assert!(!app.ticket_valid("bbbbbbbbbbb", &query(&forged), now));
        let other_key = App { token: "fedcba9876543210fedcba9876543210".into(), ..app.clone() };
        assert!(!other_key.ticket_valid("bbbbbbbbbbb", &signed, now));

        // Without a ticket or header the stream is refused before extraction.
        assert_eq!(get(&app, "/stream/bbbbbbbbbbb", None).await.0, StatusCode::UNAUTHORIZED);
        assert_eq!(get(&app, &forged.replace("bbbbbbbbbbb", "aaaaaaaaaaa"), None).await.0, StatusCode::UNAUTHORIZED);
        // A valid ticket passes auth and reaches the extractor, which here only serves the playlist call.
        let (status, body) = get(&app, path, None).await;
        assert_eq!((status, body["error"]["code"].as_str()), (StatusCode::BAD_GATEWAY, Some("extractor_failed_or_restricted")));
    }

    #[tokio::test]
    async fn failed_extraction_is_a_gateway_error_and_admits_nothing() {
        let app = app(&fake_extractor("fail", LISTING, 1), &[LIST]);
        let (status, body) = get(&app, &format!("/playlist/{LIST}"), Some(TOKEN)).await;
        assert_eq!((status, body["error"]["code"].as_str()), (StatusCode::BAD_GATEWAY, Some("extractor_failed_or_restricted")));
        assert_eq!(get(&app, "/video/aaaaaaaaaaa", Some(TOKEN)).await.0, StatusCode::NOT_FOUND);
    }
}
