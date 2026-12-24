# Headless, VM, container and cloud-sandbox deployment

Status: research and design proposal, December 2026.
Scope: how an AI agent spins up `orbweave` by itself in Linux containers, macOS VMs, Windows VMs and sandboxes, CI runners, and hosted agent sandboxes; how it is reached remotely, watched live and taken over by a human; how fleets of isolated instances are run and seeded with logged-in sessions; and how all of it is benchmarked.

`orbweave` is the product and binary name throughout.

Confidence markers used below:

- **[verified]**: confirmed from the cited primary source.
- **[secondary]**: from a third-party write-up, forum or issue; plausible, re-check before depending on it.
- **[estimate]**: an engineering estimate that the benchmark plan in section 9 must replace with measured numbers.
- **[spike]**: unknown; needs a short prototype before we commit.

---

## 0. TL;DR decisions

1. **Linux v1 headless = WebKitGTK 4.1 (via wry `build_gtk`) on an Xvfb display that `orbweave` starts and owns itself.** No `xvfb-run`, no desktop environment. Software rendering, compositing off by default, bubblewrap sandbox auto-detected. This is the only path that works with wry today.
2. **Linux v2 "true no-display" = a second engine backend on WPE WebKit 2.50+ with the `headless` WPEPlatform.** wry has no WPE backend, so this means our own `engine-wpe` crate behind the same internal engine trait. It removes X11, GTK3 and the display server from the container.
3. **Wayland headless (weston `--backend=headless`, cage with `WLR_BACKENDS=headless`) is supported but not the default.** It buys nothing over Xvfb inside a container, and X11 gives us XTest for trusted input.
4. **macOS: there is no headless WKWebView without a GUI login session.** Ship an "accessory" (no Dock icon) headless mode that still needs a logged-in Aqua session. Run it in Tart VMs (auto-login images), on GitHub `macos-*` runners, or Anka/Orka. Apple caps macOS guests at 2 per physical Mac.
5. **Windows: supported on Windows 10/11 and Server desktop-experience VMs, Windows Sandbox and GitHub `windows-*` runners. Windows containers (Server Core, Nano) are declared unsupported for v1**; WebView2 has no documented container story and Server Core strips GUI and media components.
6. **Cloud sandboxes: one Docker image (`pulkitxm/orbweave`) is the unit of deployment.** E2B templates, Daytona snapshots, Modal `Image.from_registry`, Vercel Sandbox custom images, Fly Machines and Codespaces all consume it. Each provider's public-port feature exposes the control server.
7. **Remote access: loopback by default; any non-loopback bind requires a token and TLS (or an explicit `--behind-tls-proxy`).** Origin/Host validation per the MCP Streamable HTTP spec.
8. **Live view: built-in per-tab screencast (engine snapshot -> JPEG/WebP -> WebSocket with ack flow control), plus an optional `:vnc` image tag with x11vnc + noVNC for whole-display view.** Human takeover uses a single "control lease" that agents and humans hand back and forth.
9. **Fleet: `orbweave serve` is one daemon per data dir; `orbweave spawn` starts isolated instances and prints machine-readable connection info; `orbweave connect` and `orbweave attach` work the same for local and remote.** Sessions travel as encrypted, engine-neutral backup bundles.
10. **Benchmarks are a first-class CI job** (section 9) with explicit budgets: compressed image under 200 MB, cold start to ready under 1.5 s in a Linux container, idle instance under 150 MB PSS.

---

## 1. Linux headless

### 1.1 What wry actually supports

- wry's Linux backend is WebKitGTK (`webkit2gtk-4.1`, GTK 3). Build deps: `libwebkit2gtk-4.1-dev` on Debian/Ubuntu, `webkit2gtk4.1-devel` on Fedora, `webkit2gtk-4.1` on Arch. **[verified]** ([wry README](https://docs.rs/crate/wry/0.56.0/source/README.md))
- wry's own winit/tao child-webview path is "Linux (X11 Only)"; for X11 **and** Wayland the README recommends `WebViewBuilderExtUnix::build_gtk` with a GTK container. **[verified]** (same source)
- wry has **no headless or offscreen API** and no WPE backend. A 2023 discussion proposed WPE as a replacement for webkit2gtk; nothing shipped. **[verified]** ([wry discussion #996](https://github.com/tauri-apps/wry/discussions/996))
- Escape hatch: wry exposes the native objects (`WebViewExtUnix::webview()` -> `webkit2gtk::WebView`, `WebViewExtMacOS::webview()` -> `WKWebView`, `WebViewExtWindows::controller()` -> `ICoreWebView2Controller`). Screenshots, screencast, data stores and trusted input all go through these, not through wry.

Consequence: because `build_gtk` takes any `gtk::Container`, headless mode on Linux can host each tab's `WebKitWebView` in a `gtk::OffscreenWindow` (GTK 3) instead of a tao window. That still needs a GDK display connection (X11 or Wayland), but nothing is ever mapped on screen, and every tab is its own surface for snapshotting. **[spike]**: confirm WebKitGTK does not treat views in an offscreen window as hidden (hidden views get timer and rAF throttling, which would hurt agent tabs). Fallback: one mapped, full-size toplevel per agent tab on the virtual display.

### 1.2 Option comparison

| Option | Needs display server | Works with wry | Trusted input path | Extra RAM over engine [estimate] | Maturity in CI | Verdict |
|---|---|---|---|---|---|---|
| WebKitGTK + **Xvfb** | Yes, Xvfb (in-memory X server) | Yes | XTest (`XTestFakeKeyEvent`), or GDK event synthesis | 15 to 30 MB (Xvfb at 1920x1080x24, framebuffer about 8 MB) | Highest: the standard for GTK/WebKit tests | **v1 default** |
| WebKitGTK + **weston `--backend=headless`** | Yes, Wayland compositor in memory | Yes, via `build_gtk` | Weston test protocol or virtual keyboard/pointer protocols; no XTest | 20 to 40 MB | Good: Weston's own CI uses it; GL via surfaceless EGL or pixman fallback | Supported, opt-in |
| WebKitGTK + **cage** (`WLR_BACKENDS=headless`) | Yes, wlroots kiosk compositor | Yes, via `build_gtk` | `wlr-virtual-pointer`, `virtual-keyboard` | 15 to 30 MB | Medium: headless backend is a wlroots feature, cage docs do not cover it | Not recommended |
| **WPE WebKit** + `WPE_PLATFORM=headless` | **No** | No (own backend needed) | WebKit automation / WPE input event API | 0 (no display server, no GTK) | WPEPlatform was a preview behind `ENABLE_WPE_PLATFORM` in 2.46 and 2.48; folded into libWPEWebKit in 2.50 | **v2 target** |
| GTK **Broadway** (`GDK_BACKEND=broadway`) | broadwayd (HTML5 streaming) | Technically | Browser input through broadwayd | Small | Low; no accelerated compositing, slow | Curiosity only |

Sources: Weston headless backend runs in memory and is meant to capture outputs and test clients; default renderer is GL with pixman fallback, `--renderer` replaces `--use-pixman` **[verified]** ([weston(1)](https://man.archlinux.org/man/weston.1.en), [headless GL commit](https://gitlab.freedesktop.org/pq/weston/-/commit/049f2a428270d95c13cbf61d7125af5d9c0b4516)). `wlheadless-run` lists weston, kwin, mutter, gnome-kiosk and cage as headless compositors **[verified]** ([wlheadless-run(1)](https://manpages.ubuntu.com/manpages/noble/man1/wlheadless-run.1.html)). WPE headless "produces no on-screen output, and is meant for testing and CI", selected with `WPE_PLATFORM=headless` **[verified]** ([WPE FAQ](https://wpewebkit.org/about/faq.html)). WPEPlatform preview status in 2.46/2.48 and the 2.50 merge into the main library **[verified]** ([WPE 2.46 highlights](https://wpewebkit.org/blog/2024-wpewebkit-2.46.html), [WPE 2.48 blog](https://wpewebkit.org/blog/2025-04-11-wpewebkit-2.48.html), [Debian NEWS 2.50.4](https://sources.debian.org/src/wpewebkit/2.50.4-1/NEWS)). The 2.48.4 release fixed DRM device-node detection for the headless and Wayland platforms **[verified]** ([2.48.4 release](https://wpewebkit.org/release/wpewebkit-2.48.4.html)). WebKitGTK has no native headless mode; the WPT docs say to use a virtual display **[verified]** ([WPT WebKitGTK MiniBrowser](https://web-platform-tests.org/running-tests/webkitgtk_minibrowser.html)).

### 1.3 v1 design: `orbweave` owns its own Xvfb

`orbweave serve --headless` on Linux:

1. If `--display` is given, or `$DISPLAY` / `$WAYLAND_DISPLAY` is set and `--headless=reuse` is chosen, use that.
2. Otherwise start `Xvfb -displayfd <fd> -screen 0 1920x1080x24 -nolisten tcp -noreset +extension XTEST`. `-displayfd` makes Xvfb pick a free display number and write it to the fd, so N instances never race on `:99`.
3. Set `prctl(PR_SET_PDEATHSIG, SIGTERM)` on the child so Xvfb dies with us; reap it on shutdown.
4. Set `GDK_BACKEND=x11` and `DISPLAY=:N` for our own process before GTK init.
5. If `--headless=wayland` is chosen, the same flow starts `weston --backend=headless --renderer=pixman --width=1920 --height=1080 --socket=orbweave-<id>` and sets `WAYLAND_DISPLAY`.
6. If `--headless=wpe` (v2), no display server is started at all.

Why not `xvfb-run`: it is a shell wrapper with display-number races (`-a` probes), it hides Xvfb failures, and agents would need to remember it. Owning the process gives `orbweave doctor` real diagnostics.

### 1.4 Rendering and GPU-off settings

Defaults applied by `orbweave` in headless mode on Linux (user env wins if already set):

| Variable | Default in headless | Why |
|---|---|---|
| `LIBGL_ALWAYS_SOFTWARE=1` | on | Force Mesa llvmpipe; containers have no `/dev/dri`. |
| `WEBKIT_DISABLE_COMPOSITING_MODE=1` | on (profile `compat`) | Turns accelerated compositing off. Most robust under Xvfb + llvmpipe, where AC is known to misbehave. **[verified]** ([WebKit env vars](https://trac.webkit.org/wiki/EnvironmentVariables), [Qubes issue 9595](https://github.com/QubesOS/qubes-issues/issues/9595)) |
| `WEBKIT_DMABUF_RENDERER_FORCE_SHM=1` | on when compositing is left on (profile `fast`) | Keeps AC but moves buffers through shared memory instead of DMA-BUF. Preferred over `WEBKIT_DISABLE_DMABUF_RENDERER=1`, which segfaults on `document.startViewTransition()` in a 2026 report. **[secondary]** ([WebKit bug 324730](https://bugs.webkit.org/show_bug.cgi?id=324730), [bug 306993](https://bugs.webkit.org/show_bug.cgi?id=306993), [Tauri Linux graphics guide](https://v2.tauri.app/de/develop/debug/linux-graphics/)) |
| `NO_AT_BRIDGE=1` | on | Stops GTK 3 from trying to reach the AT-SPI bus and logging warnings in bus-less containers. |
| `WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1` | **only** if the bubblewrap probe fails | See 1.5. |
| `WEBKIT_DISABLE_MEMORY_PRESSURE_MONITOR` | off | Keep it; we want WebKit to react to cgroup memory pressure. **[verified]** (WebKit env vars) |

Two rendering profiles, selectable with `--render compat|fast`, and both are in the benchmark matrix: `compat` (no compositing, lowest risk, slower CSS 3D/WebGL/video) and `fast` (compositing on llvmpipe with SHM buffers).

GPU passthrough (`--device /dev/dri`, NVIDIA container toolkit) is out of scope for v1; agents rarely need it, and it is where the WebKitGTK rendering regressions cluster ([WebKit bug 261874](https://bugs.webkit.org/show_bug.cgi?id=261874)).

### 1.5 The web-process sandbox inside containers

WebKitGTK sandboxes web processes with bubblewrap + `xdg-dbus-proxy` (both are hard dependencies of `libwebkit2gtk-4.1-0` in Debian trixie **[verified]**, [packages.debian.org](https://packages.debian.org/trixie/libwebkit2gtk-4.1-0)). bubblewrap needs unprivileged user namespaces, which Docker's default seccomp profile usually blocks. WebKit has had container detection logic for Docker and OCI engines since 2019/2023 **[secondary]** ([bug 201914](https://bugs.webkit.org/show_bug.cgi?id=201914), [Sandbox.cpp](https://sources.debian.org/src/webkit2gtk/2.51.2-1/Source/WTF/wtf/glib/Sandbox.cpp)).

Policy:

1. At startup, probe `bwrap --unshare-user --ro-bind / / true`. If it succeeds, keep the WebKit sandbox on.
2. If it fails and we detect a container (`/.dockerenv`, `/run/.containerenv`, cgroup markers, or `container=` env), set `WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1`, log a warning, and expose `sandbox: "container-only"` in `/healthz` and `orbweave doctor`. WebKit maintainers explicitly discourage this variable outside such cases ([webkit-dev thread](https://lists.webkit.org/archives/list/webkit-dev@lists.webkit.org/thread/PNFQGDLLQKDMCOFHBUK2KPFMAWY4HMHE)).
3. Outside a container, a failed probe is a hard error unless `--allow-unsandboxed` is passed.
4. Documented hardening for people who want the inner sandbox in Docker: run with a seccomp profile that allows `clone`/`unshare` with `CLONE_NEWUSER`, or use Podman rootless, gVisor, Kata, or a Firecracker-based sandbox (E2B, Vercel, Fly), where the outer VM is the real boundary.

### 1.6 Other container gotchas

- **Init process**: WebKit spawns WebProcess and NetworkProcess children. Use `tini` as PID 1 (or `docker run --init`) so zombies are reaped and signals propagate.
- **/dev/shm**: Docker's default is 64 MB. WebKit's SHM buffer path and GStreamer use shared memory; recommend `--shm-size=512m` (or `--ipc=private` with a larger tmpfs). **[estimate]**: measure failures at 64 MB in the benchmark.
- **D-Bus**: WebKitGTK runs without a session bus, but some GIO features log noise. Run under `dbus-run-session` only in the `:vnc` desktop variant; the plain image runs without D-Bus.
- **Keyring / Secret Service**: absent in containers. The vault falls back to an encrypted file store (section 6.5).
- **Locale and timezone**: set `LANG=C.UTF-8`, and pass `TZ` through; sites behave differently by locale, and agents should be able to set `--locale` and `--timezone` per space.
- **Non-root user**: run as UID 1000 `agent`; data dir `/data` owned by it.

### 1.7 Fonts

The single biggest visual difference between a container and a desktop. Minimum set for correct layout of the mainstream web:

| Package (Debian trixie) | Purpose | Approx. installed size [estimate] |
|---|---|---|
| `fonts-liberation2` | Metric-compatible Arial, Times New Roman, Courier New. Prevents layout shifts on sites that name MS fonts. | 3 MB |
| `fonts-dejavu-core` | Broad Latin/Greek/Cyrillic fallback, fontconfig default | 3 MB |
| `fonts-noto-color-emoji` | Emoji | 10 MB |
| `fonts-noto-core` (optional `-full` tag) | Most scripts | 30 to 40 MB |
| `fonts-noto-cjk` (optional `-full` tag) | Chinese, Japanese, Korean | 60 to 90 MB |

Run `fc-cache -f` at build time so first page load does not pay for cache generation. Ship two tags: `latest` (first three) and `latest-full` (all). Windows Server Core containers, by comparison, ship with fonts removed and need font packages added ([Microsoft: font packages](https://learn.microsoft.com/en-us/virtualization/windowscontainers/deploy-containers/font-packages)).

### 1.8 Memory model (to be measured)

WebKit is multi-process: UI process (our binary + GTK), one NetworkProcess per data store/session, and WebProcesses (per site, with process swap on navigation). Expected footprint in headless, `compat` profile, **[estimate]**:

| Component | PSS |
|---|---|
| `orbweave` UI process (Rust + GTK + WebKit UI side) | 50 to 80 MB |
| NetworkProcess | 20 to 35 MB |
| WebProcess, `about:blank` | 30 to 45 MB |
| WebProcess, typical content page | 80 to 200 MB |
| Xvfb 1920x1080x24 | 15 to 30 MB |
| WPE headless instead of GTK + Xvfb | saves 30 to 60 MB per instance (no X server, no GTK3) |

Use PSS (from `/proc/<pid>/smaps_rollup`), not RSS, and sum over the whole process tree; WebKit processes share large read-only mappings (`libwebkit2gtk`, ICU), and RSS double counts them.

### 1.9 v2: WPE backend plan

- Target WPE WebKit 2.50 or newer, `wpe-webkit-2.0` + `wpe-platform-2.0` pkg-config modules. In 2.50 WPEPlatform is no longer a standalone library, but the `wpeplatform-2.0` module remains **[verified]** (WPE search summary of 2.50 NEWS; re-check exact module names against the installed `.pc` files).
- No maintained Rust bindings found; generate with `gir` from the installed GIR files into `crates/engine-wpe-sys` + a thin safe wrapper. **[spike]**: confirm GIR files ship in Debian's `libwpewebkit-2.0-dev`.
- Distribution: Debian packages `wpewebkit` (2.50.4 in testing at time of writing) **[verified]** ([sources.debian.org](https://sources.debian.org/src/wpewebkit/2.50.4-1/NEWS)); availability in Ubuntu LTS is the risk. Fallback: build WPE in a dedicated base image `pulkitxm/orbweave-wpe-base` and reuse it.
- Feature gap to check: per-view snapshot API, input event injection, cookie manager parity with GTK (both share `WebKitNetworkSession`/`WebKitWebsiteDataManager` concepts).
- Playwright ships its own patched WebKit for Linux in both GTK and WPE flavours; whether it uses WPE for headless today could not be confirmed from primary sources here **[spike]**, but its existence shows WPE headless is viable at scale ([community WPE Playwright image](https://hub.docker.com/r/jacoblincool/playwright)).

---

## 2. Docker image

### 2.1 Dockerfile sketch (v1, WebKitGTK + Xvfb)

```dockerfile
# syntax=docker/dockerfile:1.7
FROM rust:1-slim-trixie AS build
RUN apt-get update && apt-get install -y --no-install-recommends \
      build-essential pkg-config libwebkit2gtk-4.1-dev libssl-dev \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked --bin orbweave \
    && install -Dm755 target/release/orbweave /out/orbweave

FROM debian:trixie-slim AS runtime
ENV DEBIAN_FRONTEND=noninteractive
RUN apt-get update && apt-get install -y --no-install-recommends \
      libwebkit2gtk-4.1-0 \
      xvfb xauth \
      ca-certificates tini curl \
      fontconfig fonts-liberation2 fonts-dejavu-core fonts-noto-color-emoji \
    && rm -rf /var/lib/apt/lists/* /usr/share/doc/* /usr/share/man/* \
    && fc-cache -f \
    && useradd --create-home --uid 1000 agent \
    && install -d -o agent -g agent /data
COPY --from=build /out/orbweave /usr/local/bin/orbweave
ENV LANG=C.UTF-8 \
    LIBGL_ALWAYS_SOFTWARE=1 \
    NO_AT_BRIDGE=1 \
    <NAME>_HEADLESS=xvfb \
    <NAME>_DATA_DIR=/data
USER agent
VOLUME ["/data"]
EXPOSE 7777
HEALTHCHECK --interval=10s --timeout=3s --start-period=10s \
  CMD ["orbweave", "health", "--local"]
ENTRYPOINT ["/usr/bin/tini", "--", "orbweave"]
CMD ["serve", "--headless", "--listen", "0.0.0.0:7777", "--auth", "token-file:/run/secrets/orbweave-token"]
```

Notes:

- Build in the same Debian release as the runtime so the glibc and `libwebkit2gtk-4.1` ABI match. The release binary should be the same one shipped to apt/AUR/snap users, so a container run is a faithful test of the product.
- `--no-install-recommends` matters: WebKitGTK's recommends pull in large GStreamer plugin sets. Hard dependencies already include `gstreamer1.0-plugins-base` and `-good` per Debian metadata.
- Multi-arch: build `linux/amd64` and `linux/arm64` with `docker buildx`; arm64 matters for Apple Silicon hosts, Graviton and Modal/Fly arm machines.

### 2.2 Variant tags

| Tag | Adds | Use |
|---|---|---|
| `pulkitxm/orbweave:latest` | as above | Agents, CI, cloud sandboxes |
| `pulkitxm/orbweave:full` | `fonts-noto-core`, `fonts-noto-cjk` | International sites, screenshots, demo videos |
| `pulkitxm/orbweave:vnc` | `x11vnc`, `novnc`, `websockify`, a tiny WM (`openbox` or none) | Whole-display human view on port 6080 |
| `pulkitxm/orbweave:wpe` (v2) | WPE runtime instead of GTK + Xvfb | True no-display, smallest memory |
| `pulkitxm/orbweave:devcontainer` | build deps | Codespaces and contributor dev |

### 2.3 Expected image size **[estimate, to be measured]**

| Layer | Compressed | Uncompressed |
|---|---|---|
| `debian:trixie-slim` | about 28 MB | about 75 MB |
| `libwebkit2gtk-4.1-0` itself | 24 MB download | 97.5 MB installed **[verified]** ([Debian package page](https://packages.debian.org/trixie/libwebkit2gtk-4.1-0)) |
| WebKit transitive deps (GTK3, ICU, GStreamer base/good, Mesa llvmpipe, libsoup3, etc.) | 70 to 100 MB | 250 to 350 MB |
| Xvfb + xauth | about 4 MB | about 10 MB |
| Fonts (default set) + CA certs + tini + curl | about 10 MB | about 20 MB |
| `orbweave` binary (LTO, stripped) | 6 to 10 MB | 15 to 25 MB |
| **Total `latest`** | **about 150 to 190 MB** | **about 470 to 580 MB** |
| `full` | +60 to 90 MB | +100 to 140 MB |

Reference points: the `playwright/webkit` image is about 732 MB compressed, Docker's hardened Playwright image about 715 MB **[verified]** ([Docker Hub playwright/webkit](https://hub.docker.com/r/playwright/webkit), [Docker hardened Playwright](https://hub.docker.com/hardened-images/catalog/dhi/playwright)). Budget: `latest` must stay under 200 MB compressed; CI fails above it.

Trimming levers if over budget: drop Mesa DRI drivers except `swrast`/llvmpipe, `dpkg --path-exclude` for locales and docs, Alpine/musl variant later (Alpine packages `webkit2gtk-4.1`), or WPE which drops GTK3 and X.

### 2.4 Running it

```bash
docker run -d --name agent-browser --init --shm-size=512m \
  -p 127.0.0.1:7777:7777 \
  -v agent-browser-data:/data \
  -e <NAME>_TOKEN="$(openssl rand -hex 32)" \
  pulkitxm/orbweave:latest serve --headless --listen 0.0.0.0:7777 --auth token-env:<NAME>_TOKEN
```

Note the host side binds `127.0.0.1`: the container listens on all interfaces inside its network namespace, but the host only exposes loopback. Remote exposure is a separate, deliberate step (section 5).

---

## 3. macOS VMs and CI

### 3.1 The hard constraint

WKWebView needs a WindowServer connection, which means a logged-in GUI (Aqua) session. A process started from a plain SSH session without a GUI login cannot create windows. There is no WebKit equivalent of WPE headless on macOS.

So `orbweave` "headless" on macOS means:

- `NSApplication.setActivationPolicy(.accessory)`: no Dock icon, no menu bar takeover, no focus stealing.
- Agent tabs live in borderless, off-screen `NSWindow`s sized to the requested viewport. WKWebView not attached to a window stops rendering, and occluded windows get throttled, so the window stays "visible" to AppKit but placed off any screen. **[spike]**: measure timer/rAF throttling for off-screen vs occluded vs `orderOut` windows; do not use the private `_windowOcclusionDetectionEnabled` SPI.
- Hold an `NSProcessInfo.beginActivity(options: [.userInitiated, .idleSystemSleepDisabled])` token while agents run, to stop App Nap from throttling background work. Release it when idle so tab sleeping still saves power.
- Launch from SSH into the GUI session with `launchctl asuser $(id -u) orbweave serve --headless`, or install a per-user LaunchAgent (`orbweave service install`).

### 3.2 Screen recording and TCC

ScreenCaptureKit needs the Screen Recording TCC permission, which cannot be granted non-interactively on stock CI images. Therefore the screencast and video recorder must use `WKWebView.takeSnapshot(with:)` frames fed into `AVAssetWriter` (no TCC needed, captures only our own content). This is also the right choice everywhere for privacy: we never capture the user's screen, only our tab.

### 3.3 VM options

| Tool | Model | macOS guest limit | Agent-friendly bits | Notes |
|---|---|---|---|---|
| **Tart** (Cirrus Labs) | CLI over Apple Virtualization.framework, VM images in OCI registries | 2 per host (Apple SLA, enforced by the framework) | `tart clone ghcr.io/cirruslabs/macos-sequoia-base:latest m1`, `tart run m1 --no-graphics &`, `ssh admin@$(tart ip m1)`, `tart run --dir=src:~/src`; Cirrus images auto-login a GUI user | Fair-source licence (FSL); free for most use, check terms for large fleets. Integrations: GitHub Actions runners, GitLab, Buildkite, Packer, Orchard for clusters. ([tart.run](https://tart.run/)) |
| **Anka** (Veertu) | Commercial, registry + Build Cloud controller | 2 per host | REST API, CI plugins | Paid; good for enterprise fleets. |
| **UTM** | GUI app on QEMU/Virtualization.framework, `utmctl` CLI | 2 per host for macOS guests | `utmctl start`, `utmctl ip-address` | Fine for a human's manual testing; weak for automation. |
| **Orka** (MacStadium) | Hosted Mac fleets with K8s-style API | 2 per host | Hosted | Paid hosted option. |
| **GitHub-hosted `macos-*` runners** | Hosted VMs | n/a | Auto-logged-in GUI session; WKWebView windows work | **No nested virtualization** on arm64 runners, so no Tart inside them. ([runner-images #9254](https://github.com/actions/runner-images/issues/9254), [Apple DTS: no nested virt for macOS guests](https://developer.apple.com/forums/thread/827663)) |

Apple limit: the macOS SLA allows up to two additional macOS instances in VMs per Mac, section 2.B(iii), and Virtualization.framework returns `VZErrorVirtualMachineLimitExceeded` for a third **[secondary]** ([Apple forums thread 826102](https://developer.apple.com/forums/thread/826102), [Eclectic Light: how Apple limits VMs](https://eclecticlight.co/2022/08/04/virtualisation-on-apple-silicon-macs-8-how-apple-limits-vms/)). Fleet consequence: macOS scale comes from many tabs and many spaces per VM, not many VMs.

### 3.4 How an agent launches it on macOS

```bash
tart clone ghcr.io/cirruslabs/macos-sequoia-base:latest agent-mac
tart run agent-mac --no-graphics &
IP=$(tart ip agent-mac --wait 120)
scp orbweave-aarch64-apple-darwin.tar.gz admin@$IP:
ssh admin@$IP 'tar xzf orbweave-*.tar.gz && launchctl asuser $(id -u) ./orbweave spawn --headless --listen 0.0.0.0:7777 --json'
```

`spawn --json` returns connection info (section 7) that the agent then passes to `orbweave connect`.

On a GitHub runner the same is just `brew install pulkitxm/tap/orbweave && orbweave spawn --headless --json`.

---

## 4. Windows

### 4.1 Where WebView2 is available

- WebView2 apps run on Windows 10/11 and Windows Server 2016, 2019, 2022 and SAC; support follows Edge's OS list. The Evergreen Runtime is part of Windows 11. **[verified]** ([WebView2 distribution](https://learn.microsoft.com/microsoft-edge/webview2/concepts/distribution))
- Install when missing: the ~2 MB Evergreen Bootstrapper (online) or the Standalone installer (offline). **[verified]** (same source). `orbweave`'s installers (winget, choco, scoop) check for the runtime and run the bootstrapper silently with `/silent /install`.
- On Windows Server with Remote Desktop Services, Edge Update may install the runtime on its own, and it then cannot be uninstalled. **[verified]** ([MS troubleshooting](https://learn.microsoft.com/en-my/troubleshoot/microsoft-edge/development/webview2-unexpected-install-windows-server))
- Multi-instance on Server 2016/2022 had a `0x8007139F` failure in `EnsureCoreWebView2Async`, fixed in runtime 129.0.2779.0 or newer. `orbweave doctor` should require a runtime at least that new. **[verified]** ([WebView2Feedback #4731](https://github.com/MicrosoftEdge/WebView2Feedback/issues/4731))

### 4.2 Elevation and services

WebView2 creation hangs when the host runs as a Windows Service under an admin account; Microsoft calls it "a WebView2 limitation with no workaround", and a non-admin service account works. LocalSystem is blocked. **[verified]** ([WebView2Feedback #3458](https://github.com/MicrosoftEdge/WebView2Feedback/issues/3458))

Design consequences:

- `orbweave serve` on Windows must never run as a service under LocalSystem or an elevated admin token. `orbweave service install` registers a per-user logon Scheduled Task (runs in the user's interactive session), not a Windows Service.
- `orbweave` refuses to start elevated unless `--allow-elevated` is passed, and warns that WebView2 may hang.

### 4.3 Windows Sandbox

Windows 11 24H2 added a `wsb` CLI: `wsb start --config "<Configuration>...</Configuration>"` returns an id; `wsb share`, `wsb ip`, `wsb connect`, `wsb stop`, `wsb list`. `wsb exec` runs a command but has **no stdout/stderr retrieval**, and `ExistingLogin` needs an active session first (via `wsb connect`). **[verified]** ([Windows Sandbox CLI](https://learn.microsoft.com/en-us/windows/security/application-security/application-isolation/windows-sandbox/windows-sandbox-cli)) `.wsb` files support `MappedFolders` and `LogonCommand`. **[verified]** ([.wsb configuration](https://learn.microsoft.com/en-us/windows/security/application-security/application-isolation/windows-sandbox/windows-sandbox-configure-using-wsb-file))

Because `exec` has no I/O, the agent talks to `orbweave` over the network, not over `exec`:

```xml
<Configuration>
  <MappedFolders>
    <MappedFolder>
      <HostFolder>C:\agent\name-bin</HostFolder>
      <SandboxFolder>C:\name</SandboxFolder>
      <ReadOnly>true</ReadOnly>
    </MappedFolder>
  </MappedFolders>
  <LogonCommand>
    <Command>C:\name\orbweave.exe serve --headless --listen 0.0.0.0:7777 --auth token-file:C:\name\token --tls self-signed</Command>
  </LogonCommand>
</Configuration>
```

Then `wsb ip --id <id>` and `orbweave connect https://<ip>:7777 --token-file C:\agent\name-bin\token --fingerprint <printed>`. **[spike]**: confirm the WebView2 runtime is present in the sandbox image (it is based on the host OS, so on Windows 11 it should be), and that WebView2 initializes under `WDAGUtilityAccount`.

`orbweave spawn --target windows-sandbox` can wrap all of this on a Windows host.

### 4.4 Windows containers: unsupported in v1

- No Microsoft documentation describes WebView2 in Windows containers. Adjacent reports: QtWebEngine fails to start in a Server Core container, and Chromium-based HTML-to-PDF crashes at init there **[secondary]** ([Qt forum](https://forum.qt.io/post/812566), [Syncfusion thread](https://www.syncfusion.com/forums/197232/pdf-to-html-conversion-fails-on-docker-windows-server-core)). Microsoft removed components including fonts from base container images **[verified]** ([font packages](https://learn.microsoft.com/en-us/virtualization/windowscontainers/deploy-containers/font-packages)), and Server Core containers lack Media Foundation ([Docker forum](https://forums.docker.com/t/windows-server-core-ltsc-2022-container-unable-to-install-media-foundation-server-media-foundation/150842)).
- Containers also have no interactive desktop session; WebView2 needs an HWND parent and DirectComposition, and Microsoft already treats service/session-0 hosting as unsupported (4.2).
- Decision: document "use a Windows VM or Windows Sandbox". **[spike, low priority]**: try `mcr.microsoft.com/windows/server:ltsc2025` (the full Server image, more APIs than Server Core) with the fixed-version runtime and a visual-hosting (`CoreWebView2CompositionController`) controller on a message-only window. Only promote if it passes the full smoke suite.

### 4.5 GitHub `windows-*` runners and cloud Windows

- Hosted Windows runners run jobs in an interactive desktop session, which is why WebView2 apps (for example Tauri's WebDriver tests with `msedgedriver`) run there. Whether the WebView2 Runtime is preinstalled on `windows-2025` could not be confirmed from the image docs here **[spike]**; check the runner image's "Included Software" list, and in any case run the bootstrapper in CI (idempotent). ([runner-images releases](https://github.com/actions/runner-images/releases))
- Runner jobs execute as an administrator account. **[spike]**: verify WebView2 works for an elevated interactive process (Edge 112 changed behaviour for elevated hosts, per #3458); if not, launch `orbweave` through a de-elevated scheduled task inside the job.
- Cloud Windows: Azure/AWS Windows Server with Desktop Experience VMs, and Daytona's Windows computer-use sandboxes ([Daytona computer use](https://www.daytona.io/docs/en/computer-use)). Same model: install via winget/choco, then `serve --listen` with token + TLS.

### 4.6 Windows live view and input

- Frames: `ICoreWebView2::CapturePreview` (PNG/JPEG into a stream) for per-tab screencast; Windows.Graphics.Capture for higher FPS of our own window (no consent prompt for own-process windows).
- Trusted input in background tabs: host agent tabs with `CoreWebView2CompositionController` (visual hosting) and use `SendMouseInput`/`SendPointerInput`; keyboard via the controller's focus + `SendInput` only when the window is foreground, otherwise CDP-like `Input.dispatchKeyEvent` through `CallDevToolsProtocolMethodAsync`, which WebView2 exposes. This is a Windows-only advantage: WebView2 gives us the DevTools Protocol for free.

---

## 5. Remote control, live view, human takeover

### 5.1 Binding and auth rules

| Bind | Auth | Transport | Allowed |
|---|---|---|---|
| Unix socket / named pipe (default for local CLI and stdio MCP) | filesystem permissions (0600, per-user dir) | n/a | Always |
| `127.0.0.1:<port>` | token required by default, `--auth none` allowed only on loopback | HTTP | Yes |
| Any non-loopback address | **token mandatory** | **TLS mandatory**, unless `--behind-tls-proxy` | Yes, with a loud startup banner |

Rules from the MCP Streamable HTTP spec, applied to our whole HTTP surface (MCP endpoint, REST, WebSocket): validate `Origin` on every connection to stop DNS rebinding, bind to localhost when local, authenticate every connection; session id travels in `Mcp-Session-Id`. **[verified]** ([MCP transports 2025-06-18](https://modelcontextprotocol.io/specification/2025-06-18/basic/transports))

Additional rules:

- **Host header allowlist**: loopback names plus whatever `--public-url` says. Rejects rebinding even when Origin is absent (non-browser clients).
- **Tokens**: 256-bit random, shown once, stored as an Argon2/SHA-256 hash in the data dir. Scopes: `view` (read frames and state), `control` (drive tabs), `admin` (spaces, backups, vault fill policy, token management). TTL optional. `Authorization: Bearer <token>`.
- **WebSockets from the viewer page**: browsers cannot set headers on WS, so the viewer exchanges its token for a 60-second single-use ticket (`POST /v1/tickets`) and opens `wss://.../v1/stream?ticket=...`.
- **TLS**: `--tls cert:<crt>,key:<key>`, or `--tls self-signed`, which generates a P-256 cert with rustls/rcgen, stores it in the data dir, and prints its SHA-256 fingerprint. Clients pin it: `orbweave connect https://host:7777 --fingerprint sha256:AB12...`. `--tls acme:<domain>` (via `rustls-acme`) for Fly-style public hosts.
- **Connection string** printed by `serve`/`spawn`, one value an agent can pass around: `orbweave+https://host:7777/?fp=sha256:AB12...` with the token kept separate (env or file), never inside the URL by default.
- **Vault boundary is unchanged remotely**: remote callers can request "fill login for example.com in tab X"; they never receive secret values. Admin scope is needed to change fill policy.
- **Audit log**: every control action with token id, tab, origin, action; `/v1/audit` and `orbweave logs --audit`.

### 5.2 Live view options

| Method | Scope | Latency/FPS [estimate] | Cost | Where |
|---|---|---|---|---|
| **Built-in screencast** (default) | per tab | 100 to 250 ms, 5 to 15 fps adaptive | low; only damaged frames | All platforms |
| Built-in H.264/VP8 stream (later) | per tab | under 100 ms, 30 fps | GStreamer on Linux (`vp8enc` is in plugins-good, already a dependency); VideoToolbox on macOS; Media Foundation on Windows | v2 |
| **noVNC over x11vnc** (`:vnc` tag) | whole virtual display | 100 to 300 ms | x11vnc + websockify | Linux containers |
| Provider desktop streams | whole VM desktop | provider-specific | none for us | E2B desktop, Daytona computer use, Vercel screen-relay |

Built-in screencast protocol, modelled on the Chrome DevTools `Page.startScreencast` / `screencastFrameAck` pattern so slow viewers never build a backlog:

```
client -> {"op":"screencast.start","tab":"t_42","format":"webp","quality":70,"maxWidth":1280,"everyNthFrame":1}
server -> binary frame: header {seq, tab, w, h, scale, ts} + image bytes
client -> {"op":"screencast.ack","seq":118}
server sends frame seq+1 only after ack, and only if the tab painted since seq
```

Frame sources: WebKitGTK `webkit_web_view_get_snapshot` (cairo surface), WPE snapshot API, macOS `WKWebView.takeSnapshot`, Windows `CapturePreview`. Encode with `image`/`zune-jpeg`/`webp` crates off the UI thread. Damage detection: compare a downscaled hash of the last frame to skip identical frames.

The same frame pipeline feeds the demo-video recorder (frames + timestamps to an encoder), so live view and recording share one code path.

### 5.3 Human takeover

A single **control lease** per tab (and per instance for global actions), the same model Vercel's screen-relay uses ("Release control" / "Take control", agent commands return `busy` while the human holds it) **[verified]** ([Vercel desktop streaming](https://vercel.com/docs/sandbox/examples/desktop-streaming)).

States: `agent` (default for agent tabs), `human`, `paused`.

- `POST /v1/tabs/{id}/lease {"holder":"human"}` from the viewer. Agent calls on that tab then return `409 {"error":"lease_held","holder":"human"}`; MCP tools return a structured "waiting for human" result instead of failing silently.
- Agents can ask for help: MCP tool `request_human({tab, reason: "captcha" | "2fa" | "confirm_purchase" | "other", message})` emits an MCP notification and prints/returns a viewer URL with a short-lived view+control ticket. When the human releases the lease, the agent's pending call resolves.
- Input injection for takeover: Linux Xvfb uses XTest (trusted, real `isTrusted` events). Wayland-headless uses virtual pointer/keyboard protocols. WPE uses its input event API. macOS synthesizes `NSEvent`s into the tab's window via `sendEvent`. Windows uses composition-controller input (4.6). JS-dispatched events are never used for takeover because sites detect `isTrusted=false`.
- The visible-window user (desktop app) also sees agent tabs in the sidebar and can click "take over", which simply moves the tab from its off-screen host into the visible window; the lease flips to `human`.

---

## 6. Fleet and session model

### 6.1 Units

- **Instance**: one `orbweave serve` process tree, owning exactly one data dir (exclusive lock file `data-dir/.lock`). Has its own NetworkProcess per space, its own display (Linux), its own control endpoint.
- **Space**: an isolated cookie/storage data store inside an instance. Engine mapping: WebKitGTK `WebKitNetworkSession`/`WebKitWebsiteDataManager` with per-space base dirs; macOS `WKWebsiteDataStore(forIdentifier:)` (macOS 14+); WebView2 per-space `CoreWebView2Profile` (`ProfileName`) inside one user data folder.
- **Ephemeral space**: in-memory data store (WebKitGTK ephemeral session, `WKWebsiteDataStore.nonPersistent()`, WebView2 `IsInPrivateModeEnabled`). Destroyed on close.
- **Agent tab**: a tab bound to a space and a lease, hosted off-screen.

Isolation ladder an agent can choose:

| Need | Use | Overhead [estimate] |
|---|---|---|
| Parallel tasks sharing the user's login | many agent tabs in the user's space | one WebProcess per site |
| Parallel tasks, isolated cookies | ephemeral spaces in one instance | plus one NetworkProcess per space, about 25 MB |
| Crash/resource isolation | separate instances (`spawn`) | plus UI process and display, about 80 to 110 MB |
| Hostile content / multi-tenant | separate container or microVM per instance | provider cost |

### 6.2 Commands and flags

```
orbweave serve --headless[=xvfb|wayland|wpe|accessory] \
             --data-dir <dir> | --ephemeral \
             --listen <addr:port> | --socket <path> \
             --auth token-env:VAR | token-file:PATH | none \
             --tls self-signed | cert:...,key:... | acme:<domain> | --behind-tls-proxy \
             --public-url https://... \
             --viewport 1920x1080 --device-scale 1 \
             --locale en-US --timezone UTC \
             --max-tabs 50 --max-pss 2G --idle-timeout 30m \
             --seed <bundle> [--seed-key ...] \
             --render compat|fast
```

- `--ephemeral`: data dir on tmpfs (`$XDG_RUNTIME_DIR` or `/dev/shm`), removed on exit; all spaces ephemeral.
- `--idle-timeout`: no control connections and no running agent tasks for that long -> clean shutdown (cloud sandboxes stop billing). Tab sleeping and auto-archive keep working inside long-lived instances.
- `--max-pss`: when the tree exceeds it, sleep least-recently-used non-leased tabs first, then refuse new tabs with `503 capacity`.

### 6.3 Instance registry

Every instance writes `$XDG_RUNTIME_DIR/orbweave/instances/<id>.json` (macOS: `~/Library/Caches/orbweave/instances`, Windows: `%LOCALAPPDATA%\orbweave\instances`):

```json
{"id":"i_7fk2","pid":48121,"started":"2026-12-24T10:12:03Z","data_dir":"/data","ephemeral":false,
 "endpoints":{"socket":"/run/user/1000/orbweave/i_7fk2.sock","http":"https://0.0.0.0:7777"},
 "tls_fingerprint":"sha256:AB12...","display":":7","engine":"webkitgtk-2.54.5","headless":"xvfb",
 "labels":{"task":"checkout-flow"}}
```

`orbweave ls` reads the registry and health-checks each entry; stale entries (dead pid) are pruned. Labels let orchestrators find "the instance for task X".

### 6.4 Launching N isolated instances

```bash
orbweave spawn --count 8 --ephemeral --headless --json --label batch=nightly
```

returns a JSON array of connection infos. Under the hood: 8 processes, 8 Xvfb displays via `-displayfd`, 8 sockets, ports auto-assigned when `--listen 127.0.0.1:0`. For containers, the equivalent is N containers from the same image; for Kubernetes, a Deployment with one instance per pod and a headless Service.

Guidance in docs and `orbweave doctor --capacity`: on a 4 vCPU / 8 GB box expect roughly 20 to 40 light agent tabs in one instance, or 8 to 12 separate instances **[estimate]**, finalized by the benchmark in section 9.

### 6.5 Seeding a container with logged-in sessions

Goal: a remote agent in a fresh container is already logged in to the user's GitHub, Linear, etc.

**Bundle format** (`.nbk`, name TBD): a zip, encrypted with [age](https://age-encryption.org/) (X25519 recipients or passphrase), containing:

```
manifest.json      {version, created, source_engine, source_os, spaces:[...], includes:[...]}
spaces/<space>/cookies.json        engine-neutral: name, value, domain, path, expires, secure, httpOnly, sameSite, partitionKey
spaces/<space>/storage/<origin>.json   localStorage + sessionStorage snapshot (optional)
spaces/<space>/engine/<engine>/...      raw engine dirs (IndexedDB, Cache Storage), only usable on the same engine
vault/ (absent unless --include-vault and the target has a recipient key)
```

Why engine-neutral cookies: WebKitGTK (libsoup SQLite), macOS (`WKHTTPCookieStore`, binarycookies) and WebView2 (Chromium cookie DB, DPAPI-encrypted on Windows) store cookies differently. Export through each engine's cookie API (`webkit_cookie_manager_get_all_cookies`, `WKHTTPCookieStore.getAllCookies`, `CoreWebView2CookieManager.GetCookiesAsync`) and import the same way. So a macOS user's GitHub session can seed a Linux container.

Commands:

```bash
orbweave backup export --space Work --include cookies,storage --to work.nbk --recipient age1q...
orbweave spawn --headless --ephemeral --seed work.nbk --seed-key-env <NAME>_AGE_KEY --json
orbweave backup import work.nbk --space Work
```

In the Docker image, `--seed` also accepts `env:<VAR>` (base64 bundle) and `file:/run/secrets/...`, so Fly secrets, Modal secrets, E2B envs and K8s secrets all work without baking sessions into images.

Rules and caveats:

- Never write a bundle into a container image layer or an E2B/Daytona snapshot that others can start; seed at start time only.
- Default excludes: vault, passwords, payment data, history. `--include-vault` needs an explicit admin token and a target recipient key, and the target must use the encrypted file vault (Linux containers have no Secret Service).
- Session cookies bound to IP, device or TLS fingerprint (some banks, Google risk checks) may be invalidated on a new host. `backup export --check` lists cookies likely to fail (short-lived, `__Host-` with device binding hints) so agents know to fall back to vault sign-in.
- Bundle TTL: `manifest.expires` (default 24 h), refused after expiry.
- Seeding into a long-lived instance merges by (domain, path, name); `--replace` wipes the space first.

### 6.6 Health and observability

- `GET /healthz` (process alive), `GET /readyz` (engine initialized, display up, can create a tab in under N ms), `GET /metrics` (Prometheus: tabs by state, PSS by process type, frames/s, lease waits, vault fills, errors).
- `orbweave health --local` used by Docker `HEALTHCHECK`, E2B ready command, Daytona and Fly checks.

---

## 7. CLI for agents: spawn, launch, connect, attach

Principles: every command has `--json`; exit codes are stable; nothing prompts unless `--interactive`; contexts work like `kubectl` contexts so later commands need no flags.

### 7.1 Verbs

| Command | Meaning |
|---|---|
| `orbweave launch [url]` | Start or focus the **user's interactive browser** (GUI). Agents use it only when they want the user to see something. |
| `orbweave spawn [--target local\|docker\|tart\|windows-sandbox\|e2b\|daytona\|modal\|vercel\|fly] [opts]` | Create a **new isolated headless instance**, wait until ready, print connection info, register it as a context. |
| `orbweave connect <url\|instance-id\|context>` | Verify reachability, auth and TLS fingerprint of an existing instance (local or remote) and make it the current context. |
| `orbweave attach [instance] [--tab id] [--view\|--events\|--takeover]` | Attach to a running instance: open the live viewer (`--view`, opens the browser or prints the URL), stream events as NDJSON (`--events`), or take the control lease (`--takeover`). |
| `orbweave serve` | Foreground daemon (what `spawn` runs under the hood; what containers run as CMD). |
| `orbweave ls` / `orbweave kill <id\|--all\|--label k=v>` / `orbweave logs <id>` | Fleet management. |
| `orbweave context ls\|use\|rm` | Saved connections. |
| `orbweave doctor [--capacity] [--json]` | Engine lib version, display/WPE availability, bubblewrap probe, fonts, `/dev/shm` size, WebView2 runtime version, TCC, elevation. |
| `orbweave mcp [--connect ctx] [--spawn-if-missing]` | stdio MCP server; with `--spawn-if-missing` it auto-spawns a headless local instance, so an agent config needs one line and zero setup. |

### 7.2 Spawn output

```bash
$ orbweave spawn --headless --ephemeral --json
{"id":"i_7fk2","context":"i_7fk2","engine":"webkitgtk-2.54.5","headless":"xvfb",
 "socket":"/run/user/1000/orbweave/i_7fk2.sock","http":"http://127.0.0.1:41873",
 "mcp":"http://127.0.0.1:41873/mcp","viewer":"http://127.0.0.1:41873/view",
 "token_file":"/run/user/1000/orbweave/i_7fk2.token","ready_ms":912}
```

Remote targets add `tls_fingerprint` and the provider's public URL; the token is always returned as a file path or env var name, never inline, unless `--print-token` is given.

### 7.3 Targets

| `--target` | What `spawn` does |
|---|---|
| `local` (default) | fork `orbweave serve` detached, own Xvfb or accessory mode |
| `docker` | `docker run -d --init --shm-size=512m -p 127.0.0.1:0:7777 pulkitxm/orbweave:<version>`, reads mapped port |
| `tart` | clone + run VM, wait for IP, upload binary, `launchctl asuser` serve |
| `windows-sandbox` | `wsb start` with generated config, `wsb ip`, connect |
| `e2b` / `daytona` / `modal` / `vercel` / `fly` | provider SDK/CLI calls from section 8, using the user's provider credentials from env |

Provider targets are thin adapters, kept in a separate crate so the core binary stays small; they can also be documented as plain shell recipes for agents that prefer native provider CLIs.

### 7.4 Agent-facing env vars

`<NAME>_URL`, `<NAME>_TOKEN` / `<NAME>_TOKEN_FILE`, `<NAME>_FINGERPRINT`, `<NAME>_CONTEXT`. Every command and the MCP server honour them, so a CI step can export three variables and every later tool call reaches the right instance.

### 7.5 Exit codes

`0` ok, `2` usage, `10` engine missing (prints install hint per OS), `11` display unavailable, `12` sandbox probe failed, `20` auth failed, `21` TLS fingerprint mismatch, `30` lease held by human, `31` capacity, `40` provider error.

---

## 8. Cloud sandboxes: launch recipes

All recipes use the same image and the same `serve` flags. Token generation happens **at start time**, never at image or snapshot build time.

### 8.1 E2B

- Firecracker microVM sandboxes. Templates are built from a base image or from E2B's `desktop` template (Xvfb + XFCE + x11vnc + noVNC on 6080) **[verified]** ([E2B desktop template](https://e2b.dev/docs/template/examples/desktop)).
- The template start command runs at the end of the build, E2B waits for the ready command, then **snapshots the sandbox with the process running** **[verified]** ([E2B start and ready command](https://e2b.dev/docs/template/start-ready-command)). That means `orbweave` can be pre-booted in the snapshot, so a new sandbox resumes with the browser already initialized.
- Because the snapshot is shared, the token must not be baked in. Pattern: start `serve --listen 0.0.0.0:7777 --auth deferred`, which accepts only `POST /v1/auth/claim` from inside the VM (loopback) to set the token; after creating a sandbox, the agent runs `sandbox.commands.run("orbweave auth claim --token-env T", envs={"T": token})`.
- Public URL from the SDK's `getHost(7777)` / `get_host(7777)`.

```ts
const sbx = await Sandbox.create("pulkitxm-orbweave");
await sbx.commands.run(`orbweave auth claim --token-env T`, { envs: { T: token } });
const url = `https://${sbx.getHost(7777)}`;
```

### 8.2 Daytona

- `sandbox.computer_use.start()` brings up Xvfb, xfce4, x11vnc and noVNC; custom snapshots must include `xvfb xfce4 xfce4-terminal x11vnc` **[verified]** ([Daytona computer use](https://www.daytona.io/docs/en/computer-use), [VNC access](https://www.daytona.io/docs/vnc-access/)).
- For agent-only use, skip computer use entirely: create the sandbox from `pulkitxm/orbweave` and run `serve`; `orbweave` brings its own Xvfb. Use computer use only when a human wants the whole desktop.
- Expose the control port with Daytona preview links (token-protected URLs per port).

### 8.3 Modal

```python
image = modal.Image.from_registry("pulkitxm/orbweave:latest")
sb = modal.Sandbox.create(
    "orbweave", "serve", "--headless", "--listen", "0.0.0.0:7777",
    "--auth", "token-env:ORBWEAVE_TOKEN", "--behind-tls-proxy",
    image=image, encrypted_ports=[7777],
    secrets=[modal.Secret.from_dict({"ORBWEAVE_TOKEN": token})],
    app=app, timeout=3600,
)
url = sb.tunnels()[7777].url
```

`encrypted_ports` are TLS-terminated tunnels; `inbound_cidr_allowlist` is only enforced on encrypted tunnels **[verified]** ([Modal sandbox networking](https://modal.com/docs/guide/sandbox-networking)). Hence `--behind-tls-proxy`. Modal also publishes a Browser Use over VNC example as a reference for whole-desktop viewing ([Modal VNC example](https://modal.com/docs/examples/computer_use_vnc)).

### 8.4 Vercel Sandbox

- Firecracker microVMs; current default managed image is Ubuntu-based with `apt-get`, older `al-` images are Amazon Linux 2023 with `dnf` and amd64 only **[verified]** ([system specifications](https://vercel.com/docs/sandbox/system-specifications), [runtimes](https://vercel.com/docs/sandbox/concepts/runtimes)).
- Desktop streaming via screen-relay: `sandbox create --name desktop -p 8080 --image vercel-labs/screen-relay/sandbox-desktop:latest`, `screen-relay up -d --public $(sandbox domain desktop 8080)`, H.264 over WebCodecs, one controller at a time **[verified]** ([desktop streaming](https://vercel.com/docs/sandbox/examples/desktop-streaming)).
- Our recipe: `sandbox create --name agent-browser -p 7777 --image pulkitxm/orbweave:latest`, `sandbox exec agent-browser -- orbweave spawn --headless --listen 0.0.0.0:7777 --auth token-env:T --behind-tls-proxy`, URL from `sandbox domain agent-browser 7777`. Sandboxes are persistent by default and resume from snapshot, so the data dir survives stops; that is useful for a long-lived "agent profile" sandbox.
- For a human to watch the whole desktop, run `orbweave` under `screen-relay run`; otherwise use our built-in viewer.

### 8.5 Fly Machines

```bash
fly machine run pulkitxm/orbweave:latest \
  --port 443:7777/tcp:tls:http \
  --vm-memory 2048 --vm-cpus 2 \
  --volume data:/data \
  --autostop=suspend --autostart \
  -e <NAME>_PUBLIC_URL=https://app-name.fly.dev \
  --env-file ./secrets.env \
  serve --headless --listen 0.0.0.0:7777 --auth token-env:<NAME>_TOKEN --behind-tls-proxy
```

Fly terminates TLS at the edge; `suspend` keeps memory state so the browser resumes warm. Store the token with `fly secrets set`. A volume gives a persistent logged-in profile per user.

### 8.6 GitHub Codespaces and devcontainers

- Agent-only: install deps + `orbweave` in the devcontainer and run `postStartCommand: orbweave serve --headless --socket ...`; Codespaces port forwarding is private by default, which matches our loopback default.
- Human viewing: add the `desktop-lite` feature (noVNC on 6080, VNC on 5901, Fluxbox, password `vscode` by default) **[verified]** ([desktop-lite feature](https://github.com/devcontainers/features/tree/main/src/desktop-lite)), or just open our built-in viewer through a forwarded port.
- Publish our own feature `ghcr.io/pulkitxm/features/orbweave` that installs the binary + runtime deps and optionally starts `serve`.

### 8.7 GitHub Actions (all three OSes)

```yaml
jobs:
  e2e:
    strategy:
      matrix: { os: [ubuntu-24.04, macos-15, windows-2025] }
    runs-on: ${{ matrix.os }}
    steps:
      - uses: pulkitxm/setup-orbweave@v1
      - run: orbweave spawn --headless --ephemeral --json > instance.json
      - run: orbweave doctor --json
      - run: npx your-agent-tests --browser-url "$(jq -r .http instance.json)"
```

`setup-orbweave` installs via the native channel per OS (apt/PPA + `libwebkit2gtk-4.1-0` on Ubuntu, brew on macOS, winget + WebView2 bootstrapper on Windows) and caches it.

### 8.8 Summary matrix

| Environment | Engine | Display | Launch | Expose | Whole-desktop view | Status |
|---|---|---|---|---|---|---|
| Docker / K8s | WebKitGTK | own Xvfb | `docker run` | `-p` / Service | `:vnc` tag | v1 |
| Docker (WPE) | WPE | none | `docker run` | same | n/a | v2 |
| E2B | WebKitGTK | own Xvfb | template + claim | `getHost` | desktop template | v1 |
| Daytona | WebKitGTK | own Xvfb | snapshot | preview link | computer use | v1 |
| Modal | WebKitGTK | own Xvfb | `Sandbox.create` | `encrypted_ports` | `:vnc` | v1 |
| Vercel Sandbox | WebKitGTK | own Xvfb | `sandbox create --image` | `sandbox domain` | screen-relay | v1 |
| Fly Machines | WebKitGTK | own Xvfb | `fly machine run` | Fly proxy TLS | `:vnc` | v1 |
| Codespaces | WebKitGTK | own Xvfb | devcontainer | port forward | desktop-lite | v1 |
| Tart macOS VM | WKWebView | GUI login | ssh + `launchctl asuser` | VM IP | Screen Sharing | v1 |
| GH macOS runner | WKWebView | runner GUI session | `spawn` | loopback | n/a | v1 |
| Windows VM / runner | WebView2 | interactive session | `spawn` / scheduled task | IP + TLS | RDP | v1 |
| Windows Sandbox | WebView2 | sandbox session | `wsb start` + LogonCommand | `wsb ip` | `wsb connect` | v1 [spike] |
| Windows containers | WebView2 | none | n/a | n/a | n/a | unsupported |

---

## 9. Benchmark plan

The goal is to back the "tiny, minimal CPU/RAM" claim with reproducible numbers, catch regressions in CI, and replace every **[estimate]** in this document.

### 9.1 Metrics

| ID | Metric | How measured |
|---|---|---|
| M1 | Image size, compressed and uncompressed, per tag/arch | `docker buildx imagetools inspect --raw` layer sizes; `docker image inspect -f '{{.Size}}'`; `dive --ci` for wasted space |
| M2 | Install size per channel (brew, apt, winget, npm, PyPI wheel) | package manager metadata + `du` after install |
| M3 | Cold start to ready | wall time from `exec` to first `200` on `/readyz` that includes "created a tab and loaded about:blank"; `hyperfine --warmup 2 --runs 30` |
| M4 | Warm start (snapshot resume) | E2B resume, Fly `suspend` resume, Vercel resume: time to `/readyz` |
| M5 | Time to first frame of `https://example.com` style page served locally | `spawn` -> `navigate` -> `load` event -> first screencast frame |
| M6 | Idle footprint | PSS sum over the process tree (`smaps_rollup`), cgroup `memory.current` in containers; macOS `footprint` / `vmmap --summary`; Windows private working set via `Get-Process` incl. `msedgewebview2.exe` children |
| M7 | Per-tab marginal memory | footprint at N = 1, 5, 10, 25, 50 agent tabs on the corpus, slope of the line |
| M8 | Idle CPU | `pidstat -u 1 60` (Linux), `top -l` / `powermetrics` (macOS), `typeperf` (Windows) with 10 sleeping tabs, 1 active tab, 0 tabs |
| M9 | Sleep effectiveness | footprint and CPU before/after tab sleep; wake latency of a slept tab |
| M10 | Parallel agent throughput | completed tasks per minute for K concurrent agents running a scripted flow (login with vault, fill a form, submit, screenshot) on the local corpus |
| M11 | Screencast | fps achieved, p50/p95 frame latency (server timestamp vs client receive), bytes/s, CPU cost of encoding |
| M12 | Takeover latency | lease flip to first human input applied |
| M13 | Stability | 8-hour soak: crashes, leaks (PSS slope), zombie processes, Xvfb leaks |
| M14 | Rendering profile delta | M5, M6, M8, M11 under `--render compat` vs `fast` |
| M15 | Web compat smoke | pass rate on a fixed list of 50 popular sites (recorded, see 9.3) + a small WPT subset |
| M16 | Engine performance | Speedometer 3, JetStream 2, MotionMark run locally (vendored copies) per engine/profile |

### 9.2 Matrix

- **Linux backends**: WebKitGTK + Xvfb (`compat`, `fast`), WebKitGTK + weston headless, WPE headless (when v2 lands).
- **Hosts**: GitHub `ubuntu-24.04` (x64), `ubuntu-24.04-arm`, a fixed self-hosted 4 vCPU / 8 GB box for low-noise numbers, plus one provider each from E2B, Modal, Fly, Vercel for M4 and M10 (run weekly, not per PR, to control cost).
- **macOS**: GitHub `macos-15` (arm64), a Tart VM on a fixed Mac mini for low-noise numbers.
- **Windows**: GitHub `windows-2025`, one Windows 11 VM.
- **Baselines** on the same hosts and corpus: Playwright Chromium headless, `chrome-headless-shell`, Playwright WebKit, and (where present) agent-browser projects built on CDP. Baselines are what make the "tiny" claim credible.

### 9.3 Corpus and determinism

- A local static corpus served by a tiny Rust HTTP server inside the bench harness: `about:blank`, a text article, a heavy news-style page, a SPA dashboard (React build), a form-heavy page, a login page wired to a fake auth server, a video page, a CSS 3D/WebGL page. Pages are recorded once (HAR or saved assets) and versioned, so numbers do not drift with the live web.
- The 50-site compat smoke (M15) is the only live-web test, run nightly, reporting pass/fail and screenshots, never gating PRs.
- Fixed viewport 1280x800, DPR 1, `TZ=UTC`, `LANG=C.UTF-8`, fonts from the `latest` image.
- Each metric: at least 10 runs, report median, p95, and MAD; drop the first warmup run.

### 9.4 Harness

- `crates/bench` (binary `orbweave-bench`): drives instances through the public control API only (same path agents use), collects process-tree stats via `sysinfo` + `/proc` on Linux, platform tools elsewhere, writes `results/<git-sha>/<host>/<scenario>.json`.
- Startup micro-benchmarks via `hyperfine --export-json`.
- Container metrics via cgroup v2 files (`memory.current`, `memory.peak`, `cpu.stat`) read from inside the container, which works the same on every provider.
- Results schema: `{sha, date, host, os, arch, engine, engine_version, profile, scenario, metric, unit, samples:[...], median, p95}`.

### 9.5 CI integration

- `bench-pr.yml`: on PRs touching engine, rendering, screencast or Dockerfile: M1, M3, M6, M8 on `ubuntu-24.04` only; comment a delta table; fail on budget breach.
- `bench-nightly.yml`: full matrix minus providers; publish JSON + charts to a `bench` branch / GitHub Pages; alert when a metric regresses more than 10 percent against the 7-day median.
- `bench-weekly.yml`: provider runs (M4, M10), soak test (M13), engine perf (M16).

### 9.6 Budgets (initial, revisit after first real data)

| Budget | Target | Hard fail |
|---|---|---|
| `latest` image, compressed, amd64 | under 180 MB | over 200 MB |
| Cold start to ready, Linux container, 4 vCPU | under 1.0 s | over 1.5 s |
| Idle instance, 1 blank tab, PSS (incl. Xvfb) | under 150 MB | over 200 MB |
| Marginal light agent tab | under 60 MB | over 90 MB |
| Idle CPU, 10 sleeping tabs | under 0.5 percent of one core | over 2 percent |
| Screencast p95 latency on LAN | under 250 ms | over 500 ms |
| Versus Chromium headless on the same corpus | at least 40 percent less PSS at N=10 tabs | parity |

### 9.7 Spikes to run first (each one to two days)

1. WebKitGTK views in `gtk::OffscreenWindow`: throttling, snapshot correctness, input delivery.
2. `compat` vs `fast` rendering under Xvfb in Docker: crash rate on the corpus, M5/M6/M8.
3. bubblewrap probe matrix: Docker default seccomp, Docker with custom seccomp, Podman rootless, gVisor, E2B, Fly.
4. macOS off-screen WKWebView throttling and App Nap behaviour in accessory mode.
5. WebView2 on GitHub `windows-2025`: runtime present, elevated launch, composition-controller input.
6. WPE 2.50+ headless with a minimal C launcher in Debian testing: memory delta vs GTK + Xvfb (decides whether v2 is worth it).
7. Windows Sandbox: WebView2 present and working under `WDAGUtilityAccount`.

---

## 10. Phased rollout

| Phase | Deliverables |
|---|---|
| P0 | `serve --headless` on Linux with own Xvfb; env defaults; sandbox probe; `doctor`; Docker `latest` image; loopback-only control; `spawn`/`ls`/`kill` local |
| P1 | Token + TLS + Origin/Host checks; built-in screencast + viewer; control lease + `request_human`; `connect`/`attach`; GitHub Action; benchmark PR job |
| P2 | macOS accessory headless; Tart recipe; Windows scheduled-task mode; Windows Sandbox target; nightly benchmark matrix |
| P3 | Backup bundles + `--seed`; provider targets (E2B, Daytona, Modal, Vercel, Fly); Codespaces feature; `:vnc` and `:full` tags |
| P4 | WPE backend + `:wpe` tag; H.264/VP8 stream; weekly provider benchmarks |

## 11. Open risks

- WebKitGTK rendering regressions under software GL change between minor versions; pin a tested WebKitGTK range in `doctor` and in the image.
- `WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS` in containers means the outer container/VM is the only boundary for agent-browsed content; document it clearly and prefer microVM providers for untrusted browsing.
- WPE availability on Ubuntu LTS and Rust bindings effort could push v2 out; Xvfb remains a fine fallback.
- macOS cannot be truly headless and cannot scale past 2 VMs per Mac; set expectations in docs.
- Session seeding can trip provider risk systems; treat it as convenience with a vault sign-in fallback, never as the only way in.
- Windows container demand will appear from enterprise CI; the honest answer for now is a Windows VM.

## Sources

- wry README 0.56: https://docs.rs/crate/wry/0.56.0/source/README.md
- wry WPE discussion: https://github.com/tauri-apps/wry/discussions/996
- WPE FAQ (headless platform): https://wpewebkit.org/about/faq.html
- WPE 2.46 highlights: https://wpewebkit.org/blog/2024-wpewebkit-2.46.html
- WPE 2.48 blog: https://wpewebkit.org/blog/2025-04-11-wpewebkit-2.48.html
- WPE 2.48.4 release: https://wpewebkit.org/release/wpewebkit-2.48.4.html
- WPE 2.50.4 NEWS (Debian): https://sources.debian.org/src/wpewebkit/2.50.4-1/NEWS
- WPT WebKitGTK MiniBrowser (virtual display needed): https://web-platform-tests.org/running-tests/webkitgtk_minibrowser.html
- WebKit environment variables: https://trac.webkit.org/wiki/EnvironmentVariables
- Qubes compositing issue: https://github.com/QubesOS/qubes-issues/issues/9595
- WebKit bug 324730 (DMABUF disable crash): https://bugs.webkit.org/show_bug.cgi?id=324730
- WebKit bug 306993: https://bugs.webkit.org/show_bug.cgi?id=306993
- WebKit bug 261874: https://bugs.webkit.org/show_bug.cgi?id=261874
- Tauri Linux graphics guide: https://v2.tauri.app/de/develop/debug/linux-graphics/
- WebKit bug 201914 (bubblewrap in Docker): https://bugs.webkit.org/show_bug.cgi?id=201914
- WebKit Sandbox.cpp: https://sources.debian.org/src/webkit2gtk/2.51.2-1/Source/WTF/wtf/glib/Sandbox.cpp
- webkit-dev thread on the sandbox env var: https://lists.webkit.org/archives/list/webkit-dev@lists.webkit.org/thread/PNFQGDLLQKDMCOFHBUK2KPFMAWY4HMHE
- Debian libwebkit2gtk-4.1-0 (trixie): https://packages.debian.org/trixie/libwebkit2gtk-4.1-0
- weston(1): https://man.archlinux.org/man/weston.1.en
- weston headless GL commit: https://gitlab.freedesktop.org/pq/weston/-/commit/049f2a428270d95c13cbf61d7125af5d9c0b4516
- cage(1): https://man.archlinux.org/man/cage.1.en
- wlheadless-run(1): https://manpages.ubuntu.com/manpages/noble/man1/wlheadless-run.1.html
- Playwright WebKit image: https://hub.docker.com/r/playwright/webkit
- Docker hardened Playwright: https://hub.docker.com/hardened-images/catalog/dhi/playwright
- Community WPE Playwright image: https://hub.docker.com/r/jacoblincool/playwright
- Tart: https://tart.run/
- Eclectic Light, Apple VM limits: https://eclecticlight.co/2022/08/04/virtualisation-on-apple-silicon-macs-8-how-apple-limits-vms/
- Apple forums, 2 VM limit: https://developer.apple.com/forums/thread/826102
- Apple forums, no nested virt for macOS guests: https://developer.apple.com/forums/thread/827663
- runner-images #9254 (arm64 mac no virtualization): https://github.com/actions/runner-images/issues/9254
- runner-images releases: https://github.com/actions/runner-images/releases
- WebView2 distribution: https://learn.microsoft.com/microsoft-edge/webview2/concepts/distribution
- WebView2 unexpected install on Server: https://learn.microsoft.com/en-my/troubleshoot/microsoft-edge/development/webview2-unexpected-install-windows-server
- WebView2Feedback #3458 (service/admin): https://github.com/MicrosoftEdge/WebView2Feedback/issues/3458
- WebView2Feedback #4731 (Server multi-instance): https://github.com/MicrosoftEdge/WebView2Feedback/issues/4731
- Windows Sandbox CLI: https://learn.microsoft.com/en-us/windows/security/application-security/application-isolation/windows-sandbox/windows-sandbox-cli
- Windows Sandbox .wsb config: https://learn.microsoft.com/en-us/windows/security/application-security/application-isolation/windows-sandbox/windows-sandbox-configure-using-wsb-file
- Windows container font packages: https://learn.microsoft.com/en-us/virtualization/windowscontainers/deploy-containers/font-packages
- Qt forum, QtWebEngine in Server Core: https://forum.qt.io/post/812566
- Syncfusion, Chromium in Server Core: https://www.syncfusion.com/forums/197232/pdf-to-html-conversion-fails-on-docker-windows-server-core
- Media Foundation missing in Server Core: https://forums.docker.com/t/windows-server-core-ltsc-2022-container-unable-to-install-media-foundation-server-media-foundation/150842
- MCP transports (Streamable HTTP security): https://modelcontextprotocol.io/specification/2025-06-18/basic/transports
- E2B desktop template: https://e2b.dev/docs/template/examples/desktop
- E2B start and ready command: https://e2b.dev/docs/template/start-ready-command
- Daytona computer use: https://www.daytona.io/docs/en/computer-use
- Daytona VNC access: https://www.daytona.io/docs/vnc-access/
- Modal sandbox networking: https://modal.com/docs/guide/sandbox-networking
- Modal VNC computer-use example: https://modal.com/docs/examples/computer_use_vnc
- Vercel Sandbox desktop streaming: https://vercel.com/docs/sandbox/examples/desktop-streaming
- Vercel Sandbox system specifications: https://vercel.com/docs/sandbox/system-specifications
- Vercel Sandbox runtimes: https://vercel.com/docs/sandbox/concepts/runtimes
- devcontainers desktop-lite: https://github.com/devcontainers/features/tree/main/src/desktop-lite
- age encryption: https://age-encryption.org/
