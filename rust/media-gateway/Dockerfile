FROM rust:1.92-bookworm AS build
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY rust ./rust
RUN cargo build --locked --release -p mux-media-gateway

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates ffmpeg python3 python3-venv && rm -rf /var/lib/apt/lists/* \
    && python3 -m venv /opt/extractor && /opt/extractor/bin/pip install --no-cache-dir yt-dlp \
    && useradd --system --create-home --uid 10001 gateway
ENV PATH="/opt/extractor/bin:$PATH"
COPY --from=build /build/target/release/mux-media-gateway /usr/local/bin/
USER gateway
EXPOSE 8080
ENTRYPOINT ["mux-media-gateway"]
