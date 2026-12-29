use axum::{
    body::Body, extract::{Path, Query, State}, http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response}, routing::get, Json, Router,
};
use futures_util::StreamExt;
use mux_media_core::{valid_id, Quality, Video};
use serde::Deserialize;
use serde_json::json;
use std::{collections::{HashMap, VecDeque}, process::Stdio, sync::Arc, time::{Duration, Instant}};
use subtle::ConstantTimeEq;
use tokio::{io::AsyncReadExt, process::Command, sync::{Mutex, Semaphore}};

#[derive(Clone)]
struct App {
    catalog: Arc<HashMap<String, Video>>,
    token: Arc<str>,
    client: reqwest::Client,
    permits: Arc<Semaphore>,
    requests: Arc<Mutex<VecDeque<Instant>>>,
    audio_enabled: bool,
}
type Failure = (StatusCode, Json<serde_json::Value>);
fn error(status: StatusCode, code: &str) -> Failure {
    (status, Json(json!({"error": {"code": code}})))
}

impl App {
    async fn authorize(&self, headers: &HeaderMap) -> Result<(), Failure> {
        let actual = headers.get(header::AUTHORIZATION).and_then(|h| h.to_str().ok())
            .and_then(|h| h.strip_prefix("Bearer ")).unwrap_or("");
        if !bool::from(actual.as_bytes().ct_eq(self.token.as_bytes())) {
            return Err(error(StatusCode::UNAUTHORIZED, "unauthorized"));
        }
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

    fn lookup(&self, id: &str) -> Result<&Video, Failure> {
        if !valid_id(id) {
            return Err(error(StatusCode::BAD_REQUEST, "invalid_video_id"));
        }
        self.catalog.get(id).ok_or_else(|| error(StatusCode::NOT_FOUND, "not_in_authorized_catalog"))
    }
}

#[derive(Deserialize)]
struct Search { q: String }
#[derive(Deserialize, Default)]
struct StreamQuery {
    #[serde(default)] quality: Quality,
    #[serde(default)] audio_only: bool,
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
    Ok(Json(app.lookup(&id)?.clone()))
}

#[derive(Deserialize)]
struct Extraction { url: String }

fn approved_media_url(raw: &str) -> Option<reqwest::Url> {
    let url = reqwest::Url::parse(raw).ok()?;
    let host = url.host_str()?;
    if url.scheme() == "https" && url.port_or_known_default() == Some(443)
        && url.username().is_empty() && url.password().is_none()
        && host.ends_with(".googlevideo.com") {
        Some(url)
    } else { None }
}

// Only operator-approved IDs reach the extractor. No arbitrary URLs, cookies,
// downloaded files, alternate clients, or challenge/DRM bypass options.
async fn resolve(id: &str, settings: &StreamQuery) -> Result<reqwest::Url, Failure> {
    let url = format!("https://www.youtube.com/watch?v={id}");
    let mut child = Command::new("yt-dlp")
        .args(["--ignore-config", "--no-playlist", "--skip-download", "--dump-single-json",
            "--no-warnings", "-f", settings.quality.progressive_selector(settings.audio_only), "--", &url])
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
        Ok(Ok(status)) if status.success() => {},
        _ => {
            let _ = child.kill().await;
            return Err(error(StatusCode::BAD_GATEWAY, "extractor_failed_or_restricted"));
        }
    }
    let data: Extraction = serde_json::from_slice(&bytes)
        .map_err(|_| error(StatusCode::BAD_GATEWAY, "format_unavailable"))?;
    approved_media_url(&data.url).ok_or_else(|| error(StatusCode::BAD_GATEWAY, "invalid_upstream"))
}

async fn stream(State(app): State<App>, headers: HeaderMap, Path(id): Path<String>,
    Query(settings): Query<StreamQuery>) -> Result<Response, Failure> {
    app.authorize(&headers).await?;
    app.lookup(&id)?;
    if settings.audio_only && !app.audio_enabled {
        return Err(error(StatusCode::FORBIDDEN, "audio_only_disabled"));
    }
    let permit = app.permits.clone().try_acquire_owned()
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "stream_capacity"))?;
    let url = resolve(&id, &settings).await?;
    let mut request = app.client.get(url);
    if let Some(range) = headers.get(header::RANGE) {
        let value = range.to_str().map_err(|_| error(StatusCode::BAD_REQUEST, "invalid_range"))?;
        if !value.starts_with("bytes=") || value.len() > 100 || value.contains(',') {
            return Err(error(StatusCode::BAD_REQUEST, "invalid_range"));
        }
        request = request.header(header::RANGE, range.clone());
    }
    let upstream = request.send().await.map_err(|_| error(StatusCode::BAD_GATEWAY, "upstream_failed"))?;
    let status = upstream.status();
    if !matches!(status.as_u16(), 200 | 206 | 416) {
        return Err(error(StatusCode::BAD_GATEWAY, "upstream_denied"));
    }
    let mut out = Response::builder().status(status).header(header::CACHE_CONTROL, "no-store");
    for name in [header::CONTENT_TYPE, header::CONTENT_LENGTH, header::CONTENT_RANGE, header::ACCEPT_RANGES] {
        if let Some(value) = upstream.headers().get(&name) { out = out.header(name, value); }
    }
    // The permit lives with the streamed body and is released on disconnect.
    let body = upstream.bytes_stream().map(move |chunk| { let _ = &permit; chunk });
    out.body(Body::from_stream(body)).map_err(|_| error(StatusCode::BAD_GATEWAY, "stream_failed"))
}

fn router(app: App) -> Router {
    Router::new().route("/health", get(health)).route("/search", get(search))
        .route("/video/{id}", get(video)).route("/stream/{id}", get(stream).head(|| async { StatusCode::METHOD_NOT_ALLOWED })).with_state(app)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let token = std::env::var("MEDIA_GATEWAY_TOKEN")?;
    if token.len() < 32 { return Err("MEDIA_GATEWAY_TOKEN requires at least 32 characters".into()); }
    let path = std::env::var("MEDIA_CATALOG").unwrap_or_else(|_| "catalog.json".into());
    let videos: Vec<Video> = serde_json::from_slice(&tokio::fs::read(path).await?)?;
    let mut catalog = HashMap::new();
    for video in videos {
        if !valid_id(&video.id) || catalog.insert(video.id.clone(), video).is_some() {
            return Err("invalid or duplicate catalog entry".into());
        }
    }
    let client = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10)).read_timeout(Duration::from_secs(30))
        .no_proxy().build()?;
    let app = App { catalog: Arc::new(catalog), token: token.into(), client,
        permits: Arc::new(Semaphore::new(4)), requests: Arc::new(Mutex::new(VecDeque::new())),
        audio_enabled: matches!(std::env::var("MEDIA_ENABLE_AUDIO_ONLY").as_deref(), Ok("true")) };
    let bind = std::env::var("MEDIA_BIND").unwrap_or_else(|_| "127.0.0.1:8080".into());
    let listener = tokio::net::TcpListener::bind(bind).await?;
    axum::serve(listener, router(app)).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_https_googlevideo_urls_accepted() {
        assert!(approved_media_url("https://r1.googlevideo.com/path").is_some());
        for url in ["http://r1.googlevideo.com/path", "https://googlevideo.com.evil.test/path",
            "https://127.0.0.1/path", "https://user@r1.googlevideo.com/path",
            "https://r1.googlevideo.com:444/path"] {
            assert!(approved_media_url(url).is_none(), "{url}");
        }
    }
}
