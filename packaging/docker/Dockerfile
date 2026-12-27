FROM ubuntu:24.04 AS latest

ARG TARGETARCH
ARG VERSION=0.0.0

RUN apt-get update \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      ca-certificates \
      fonts-dejavu-core \
      fonts-liberation \
      fonts-noto-color-emoji \
      glib-networking \
      gstreamer1.0-plugins-good \
      libgtk-4-1 \
      libpoppler-glib8t64 \
      libwebkitgtk-6.0-4 \
      tini \
      xauth \
      xvfb \
 && rm -rf /var/lib/apt/lists/* \
 && install -d -m 1777 /tmp/.X11-unix \
 && useradd --create-home --uid 10001 agent \
 && mkdir -p /data \
 && chown agent:agent /data

COPY --chmod=0755 linux-${TARGETARCH}/orbweave /usr/local/bin/orbweave

USER agent
WORKDIR /home/agent
ENV XDG_DATA_HOME=/data \
    XDG_CACHE_HOME=/data/cache \
    WEBKIT_DISABLE_DMABUF_RENDERER=1 \
    GDK_BACKEND=x11 \
    container=oci
VOLUME ["/data"]
EXPOSE 7777

LABEL org.opencontainers.image.title="orbweave" \
      org.opencontainers.image.description="Headless orbweave for agents in containers and CI" \
      org.opencontainers.image.url="https://orbweave.pulkit.page" \
      org.opencontainers.image.source="https://github.com/pulkitxm/orbweave" \
      org.opencontainers.image.licenses="MIT" \
      org.opencontainers.image.version="${VERSION}" \
      io.modelcontextprotocol.server.name="io.github.pulkitxm/orbweave"

HEALTHCHECK --interval=30s --timeout=5s --start-period=30s --retries=3 CMD ["/usr/local/bin/orbweave", "--no-launch", "doctor"]
ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/orbweave"]
CMD ["serve", "--headless"]

FROM latest AS full

USER root
RUN apt-get update \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      fonts-noto-cjk \
      fonts-noto-core \
      gstreamer1.0-libav \
      gstreamer1.0-plugins-bad \
 && rm -rf /var/lib/apt/lists/*
USER agent

FROM latest AS vnc

USER root
RUN apt-get update \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      novnc \
      websockify \
      x11vnc \
 && rm -rf /var/lib/apt/lists/*
COPY --chmod=0755 vnc.sh /usr/local/bin/orbweave-vnc
USER agent
ENV DISPLAY=:0
EXPOSE 6080
ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/orbweave-vnc"]
CMD ["serve", "--headless=reuse"]
