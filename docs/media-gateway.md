# Standalone Rust media gateway (draft)

This is the first implementation slice for an optional native media provider.
There are no Marathon, SailTube, Express, or react-native-video dependencies.

The gateway serves an operator-approved catalog. It does not offer global
YouTube search or unrestricted extraction. Only add videos for which platform
and rights-holder authorization permits this access and streaming. Do not
include protected music or content without applicable authorization. YouTube's
terms restrict automated access and redistribution; see https://www.youtube.com/t/terms.
Do not attempt to work around bot checks, age limits, geo-blocks, authentication,
DRM, or missing formats.

## Local development

From this repository root:

    cd rust/media-gateway
    cp .env.example .env
    cp catalog.example.json catalog.json
    cp playlists.example.json playlists.json
    # Replace the example secret with a random value; populate only authorized videos.
    docker compose up --build

Catalog schema: array of objects with id (11-character YouTube video ID), title,
channel, optional duration (seconds), thumbnail, and description. The example
catalog is empty by design. Audio-only is disabled unless explicitly configured
for media with suitable rights.

    curl http://localhost:8080/health
    curl -H "Authorization: Bearer $MEDIA_GATEWAY_TOKEN" 'http://localhost:8080/search?q=test'
    curl -H "Authorization: Bearer $MEDIA_GATEWAY_TOKEN" http://localhost:8080/video/ABCDEFGHIJK
    curl -D - -o /dev/null -H "Authorization: Bearer $MEDIA_GATEWAY_TOKEN" -H 'Range: bytes=0-1023' 'http://localhost:8080/stream/ABCDEFGHIJK?quality=720'

The sample ID is intentionally not in the catalog; the last two requests return
404 until an authorized entry is supplied. Use GET for range validation. Do not test live media until authorization is verified.

## Approved playlists

`MEDIA_PLAYLISTS` names a JSON array of playlist IDs the operator has approved
(public kinds only: `PL`, `UU`, `OL`, `RD`; 13 to 64 characters of
`[A-Za-z0-9_-]`). Account-bound lists such as liked videos (`LL`) or watch
later (`WL`) are refused at startup. The same rights rule applies: approve a
playlist only when every video in it may be accessed and streamed this way.

    curl -H "Authorization: Bearer $MEDIA_GATEWAY_TOKEN" http://localhost:8080/playlist/PLxxxxxxxxxxxxxxxx

`GET /playlist/{id}` runs `yt-dlp --flat-playlist` for an approved ID (first
200 entries, same timeout, output cap and concurrency permits as streaming) and
returns `{id, title, entries: [video]}`. Listing admits those entries to
`/video/{id}`, `/ticket/{id}` and `/stream/{id}` until the gateway restarts or
the playlist is listed again; list the playlist before streaming its entries.
Unknown, invalid and unapproved IDs fail with 400 or 404 before any process runs.

## Extractor runtime and upstream headers

yt-dlp needs a JavaScript runtime to read YouTube's player; without one
YouTube offers it no progressive (picture and sound in one file) formats and
streams fail with `format_unavailable`. Install `yt-dlp[default]` (it bundles
the challenge solver, so nothing is downloaded at run time) plus deno, node,
bun or quickjs, and name it in `MEDIA_JS_RUNTIME`.

googlevideo refuses a signed media URL fetched with a different client
identity than the one it was issued for. The gateway sends the extractor's
`User-Agent`, `Accept`, `Accept-Language` and `Sec-Fetch-Mode` with every
upstream request; it never carries cookies or authorization.

YouTube can refuse the URLs it issues to one of its clients on a given
network (`upstream_denied`) while serving another's. `MEDIA_PLAYER_CLIENT`
names the yt-dlp YouTube client to extract with (`youtube:player_client=`);
on the development network yt-dlp's default was refused and `tv_simply`
(360p progressive MP4) was served. The gateway uses no cookies or
proof-of-origin tokens.

## 1080p through a DASH manifest

YouTube's single files with picture and sound stop at 360p. Higher
resolutions come as a picture file and a sound file. `GET
/ticket/{id}?quality=1080&dash=true` returns a signed
`/dash/{id}/manifest.mpd` path. The manifest is a static on-demand MPD naming
two signed `/stream/{id}?track=video|audio` paths, with each file's
initialization and index byte ranges read from its `sidx` box; a DASH player
(ExoPlayer, so `ViroVideo`) fetches both by range. `quality=auto` means 1080p
here. The tracks' tickets expire with the manifest's.

`MEDIA_PLAYER_CLIENT` takes a comma-separated list. On the development
network `tv_simply,visionos` gave the 360p file from the first client and the
1080p pair from the second.

Extractions are reused for 20 minutes per video and format, because a DASH
player asks for a range every few seconds. A refused upstream request drops
the cached extraction. The request quota is 600 a minute for the same reason.

## Signed stream URLs

Some players (for example Viro's `ViroVideo`) take a URL and cannot send an
`Authorization` header. `GET /ticket/{id}?quality=auto&audio_only=false`
(bearer-authenticated, catalog or admitted IDs only) returns
`{path, expires}`: a `/stream/{id}` path with an HMAC-SHA256 signature keyed by
`MEDIA_GATEWAY_TOKEN`, bound to the video ID, quality and audio flag, valid for
4 hours. The bearer token never appears in a URL. Signed requests still count
against the request quota and stream concurrency limit. Rotating the token
invalidates outstanding tickets.

## Scope and limitations

- Axum, Tokio, Reqwest, and independent Cargo crates; bounded output, process timeout,
  global authenticated request quota, concurrent streams, no download persistence.
- Static authorized metadata search; typed client; video IDs only. No URL return to client.
- yt-dlp only executes on approved IDs; progressive AVC/AAC MP4 or opt-in M4A only.
  It will fail if compatible combined formats are unavailable. No format fabrication.
- Byte-range passthrough requires upstream support. No remuxed HLS, DASH, quality
  switching, sessions or retry-on-expiry yet. Each range request resolves afresh.
- No cookies. No redirects. Public HTTPS media host check.
  Production egress must additionally deny private/link-local address ranges
  (including DNS rebinding); use HTTPS, per-user auth, quotas, an inventory with
  rights provenance, and a pinned verified extractor build before deployment.
- The typed JS client returns a URI plus Authorization headers. It is NOT wired
  into MuxVideoView yet: native source typing, arbitrary URL loading, event identity,
  controls, platform playback validation and example UI are follow-up requirements.
  Existing Mux playback and native bridges are unchanged.
- Docker installs FFmpeg for future authorized remuxing; not yet used.
- Rust lockfile and actual CI/device outcomes must be checked before merging.
  No live media is fetched by automated tests.

## Validation checklist before release

- Reproducible Cargo and extractor versions, security review, egress policy.
- Integration test with owned synthetic media: auth, range, seek, cancellation,
  expiration, separate A/V packaging, and bounded resource usage.
- Native source union and platform URL/hdr plumbing, telemetry separation;
  iOS/Android/tvOS/Android TV first, then spatial and separately qualified QNX/Linux.
- Existing playback ID, DRM, controls and spatial regression tests.
- Settings/search/history/queue example UX; Zustand and NYC Tron UI.
