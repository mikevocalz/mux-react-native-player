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

## Scope and limitations

- Axum, Tokio, Reqwest, and independent Cargo crates; bounded output, process timeout,
  global authenticated request quota, concurrent streams, no download persistence.
- Static authorized metadata search; typed client; video IDs only. No URL return to client.
- yt-dlp only executes on approved IDs; progressive AVC/AAC MP4 or opt-in M4A only.
  It will fail if compatible combined formats are unavailable. No format fabrication.
- Byte-range passthrough requires upstream support. No remuxed HLS, DASH, quality
  switching, sessions or retry-on-expiry yet. Each range request resolves afresh.
- No cookies or provider bypasses. No redirects. Public HTTPS media host check.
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
