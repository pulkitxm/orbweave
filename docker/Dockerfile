FROM rust:1.92-bookworm AS build
RUN apt-get update \
 && apt-get install -y --no-install-recommends libglib2.0-dev libgtk-4-dev libwebkitgtk-6.0-dev pkg-config \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY . .
RUN cargo build --release --locked --package orbweave

FROM debian:bookworm-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      ca-certificates tini xvfb xauth \
      libgtk-4-1 libwebkitgtk-6.0-4 libpoppler-glib8 \
      gstreamer1.0-plugins-base gstreamer1.0-plugins-good \
      fonts-liberation fonts-dejavu-core fonts-noto-color-emoji \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --create-home --uid 1000 agent \
 && mkdir -p /data \
 && chown agent:agent /data
COPY --from=build /src/target/release/orbweave /usr/local/bin/orbweave
USER agent
ENV ORBWEAVE_DATA_DIR=/data \
    ORBWEAVE_DOWNLOADS_DIR=/data/downloads \
    LIBGL_ALWAYS_SOFTWARE=1 \
    WEBKIT_DISABLE_COMPOSITING_MODE=1
VOLUME ["/data"]
EXPOSE 7777
ENTRYPOINT ["tini", "--", "orbweave"]
CMD ["serve", "--headless"]
