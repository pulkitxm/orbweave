FROM ubuntu:24.04

ARG TARGETARCH
ARG VERSION=0.0.0

RUN apt-get update \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      ca-certificates \
      fonts-liberation \
      fonts-noto-color-emoji \
      fonts-noto-core \
      glib-networking \
      gstreamer1.0-libav \
      gstreamer1.0-plugins-bad \
      gstreamer1.0-plugins-good \
      libgtk-4-1 \
      libwebkitgtk-6.0-4 \
      tini \
      xauth \
      xvfb \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --create-home --uid 10001 agent \
 && mkdir -p /data \
 && chown agent:agent /data

COPY --chmod=0755 linux-${TARGETARCH}/orbweave /usr/local/bin/orbweave

USER agent
WORKDIR /home/agent
ENV XDG_DATA_HOME=/data \
    XDG_CACHE_HOME=/data/cache \
    WEBKIT_DISABLE_DMABUF_RENDERER=1 \
    GDK_BACKEND=x11
VOLUME ["/data"]
EXPOSE 7777

LABEL org.opencontainers.image.title="orbweave" \
      org.opencontainers.image.description="Headless orbweave for agents in containers and CI" \
      org.opencontainers.image.url="https://orbweave.pulkit.page" \
      org.opencontainers.image.source="https://github.com/pulkitxm/orbweave" \
      org.opencontainers.image.licenses="MIT" \
      org.opencontainers.image.version="${VERSION}" \
      io.modelcontextprotocol.server.name="io.github.pulkitxm/orbweave"

ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/orbweave"]
CMD ["serve", "--headless", "--listen", "0.0.0.0:7777"]
