# Benchmarking plan

Status: proposal, v1. Scope: every performance claim the browser will make ("tiny", "minimal CPU/RAM", "agent-first", "fast in parallel") gets a reproducible benchmark, a target number, and a CI gate.

Naming: this document uses `orbweave` for the binary and CLI, `Orbweave` for the app bundle, and `ORBWEAVE_` for environment variables.

## 0. Principles

1. Measure what we ship. Benchmarks run the release binary built with the `release` profile (`lto = "fat"`, `codegen-units = 1`, `strip = true`, `panic = "abort"`). Bench instrumentation is a runtime flag (`--bench-log <path>`), not a separate build, and costs nothing when the flag is off.
2. Count everything. Memory, CPU and energy are reported for the whole process set the browser causes to exist: our UI process, every WebKit or WebView2 helper, the MCP server process, sandbox wrappers. A number for "our process only" is never a headline.
3. Same machine, same conditions, interleaved. Every comparison runs competitors on the same machine in the same session, in randomized interleaved order, with the same window size and the same corpus.
4. Deterministic first, live second. Gated numbers come from a locally served, recorded corpus. Live sites are measured for realism and compatibility, never gated.
5. Medians and tails, with confidence intervals. Report median and p95 (p99 for latency with 200+ samples), bootstrap 95% CI for the median, and the measured noise floor of the machine.
6. Engine-bound results are labelled. Speedometer, JetStream and MotionMark mostly measure the system engine (WebKit or Blink-in-WebView2). We track them to detect our own overhead and misconfiguration, not to claim engine wins.
7. Privacy. Benchmarks never use the owner's real profile, history, cookies or logged-in sessions. Every run uses a fresh, synthetic profile. Logged-in agent scenarios use synthetic accounts on locally hosted apps.

## 1. Reference hardware and environments

Gated numbers come only from dedicated bare-metal machines. Hosted CI runners are VMs with no GPU and noisy neighbours, so they are used only for deterministic metrics (sizes, instruction counts, token counts).

| ID | Machine | OS | Engine under test | Role |
|---|---|---|---|---|
| `mac-ref` | Mac mini, Apple Silicon (M4 base, 16 GB), wired Ethernet, one 1080p or 4K display at fixed scale | Latest macOS, pinned per quarter | WKWebView (system WebKit) | Primary reference, nightly gates, competitor runs |
| `mac-laptop` | MacBook Air Apple Silicon, 16 GB | Latest macOS | WKWebView | Energy and battery rundown only |
| `linux-ref` | Intel or AMD desktop with RAPL, 16 GB, discrete or iGPU, X11 and Wayland sessions | Ubuntu LTS (the PPA target) | WebKitGTK 4.1 / 6.0 from the distro | Nightly gates, RAPL energy, `iai-callgrind` |
| `win-ref` | Intel or AMD desktop or NUC, 16 GB, bare metal (not a VM) | Windows 11, pinned feature update | WebView2 Evergreen runtime, version recorded | Nightly gates, private working set |
| `gh-hosted` | GitHub-hosted `macos-latest`, `ubuntu-latest`, `windows-latest` | as provided | n/a | Per-PR deterministic gates only |

Each self-hosted machine is a registered GitHub Actions runner with a `bench` label, runs nothing else, and has auto-updates deferred. OS or engine updates happen on a schedule, followed by an automatic re-baseline (section 13.5).

## 2. Machine preparation and run hygiene

The harness runs a preflight and refuses to produce gated results if any check fails. The preflight result is stored in every result file.

Common checks (all OSes):

- AC power connected, battery above 95% (laptops), power mode "balanced/automatic" (not low power, not boost-locked), recorded.
- 1-minute load average below 0.3 and CPU idle above 97% for 10 consecutive seconds before each suite.
- No other browser, Electron app, or WebView host running (process name denylist, see 5.6).
- Thermal state nominal; wait in 10 s steps up to 5 minutes for it to return to nominal between suites.
- Fixed display configuration: one display, fixed resolution and scale, recorded. Light appearance, default system font size, notifications silenced (Focus / Do Not Disturb).
- Network: wired, Wi-Fi off for corpus runs (removes Wi-Fi scanning wakeups); live-site runs record the network.
- Clock: NTP sync allowed, but all durations use monotonic clocks only.

macOS:

- `sudo mdutil -i off` on the bench volume, Time Machine off, iCloud Drive sync paused, Software Update automatic downloads off.
- `caffeinate -dimsu` held by the harness for the run.
- Thermal: `pmset -g therm` and `powermetrics --samplers thermal` pressure level must be "Nominal".
- Quit Safari, Mail, Notes and other WebKit hosts so WebKit helper processes on the system are attributable.

Linux:

- `cpupower frequency-set -g performance` for micro and startup suites; `schedutil` for energy suites (record which).
- Disable `tracker-miner`, `packagekit` and unattended upgrades during runs.
- Run the browser under `systemd-run --user --scope` so its cgroup gives a second, independent process accounting.
- Record X11 vs Wayland, compositor, Mesa or NVIDIA driver version.

Windows:

- Power plan "Balanced" for energy, "High performance" for startup and micro (record which).
- Pause Windows Update for the run window. Defender real-time scanning stays on (users have it), but add a second startup variant with a Defender exclusion on the install dir to separate AV cost.
- Disable SysMain (Superfetch) only for "cold" startup variants.

Fixed browser configuration for every browser under test:

- Fresh profile directory per browser per suite.
- Window: 1280x800 logical points, positioned at (0, 0) on the main display, not fullscreen, not maximized. Device scale factor recorded.
- No extensions. Content blocking: off for the "engine parity" runs, on for the "as shipped" runs, labelled separately (our default is `block_trackers: true`).
- First-run UI suppressed: Chrome and Edge `--no-first-run --no-default-browser-check --disable-sync`; Firefox user.js with `browser.aboutwelcome.enabled=false` and telemetry off; Safari, Arc and Orion profiles pre-warmed once and then reset to a snapshot of the profile directory.
- Our browser in bench mode: update checks off, telemetry off, backup off, `restore_session` as specified per scenario, sleep and archive timers configurable in seconds via `ORBWEAVE_BENCH_TAB_SLEEP_AFTER_S`.

## 3. Bench mode inside the app

A small, always-compiled bench surface in the shipping binary. Activated only by `--bench-log <path>` or `ORBWEAVE_BENCH_LOG=<path>`.

### 3.1 Milestone log

JSON Lines, one object per event, timestamps from the system-wide monotonic clock so the harness and the app share a time base:

- macOS: `clock_gettime_nsec_np(CLOCK_UPTIME_RAW)` (same base as `mach_absolute_time`).
- Linux: `clock_gettime(CLOCK_MONOTONIC)`.
- Windows: `QueryPerformanceCounter`.

```json
{"ev":"process_start","t_ns":123456789,"src":"os"}
{"ev":"main_entered","t_ns":123461000}
{"ev":"state_loaded","t_ns":123470000,"tabs":512,"bytes":184320}
{"ev":"event_loop_ready","t_ns":123480000}
{"ev":"window_created","t_ns":123495000}
{"ev":"chrome_first_paint","t_ns":123530000}
{"ev":"webview_created","t_ns":123540000,"tab":"t_ab12","space":"s_01"}
{"ev":"nav_committed","t_ns":123610000,"tab":"t_ab12"}
{"ev":"content_fcp","t_ns":123660000,"tab":"t_ab12","page_ms":48.2}
{"ev":"helper_pid","pid":4512,"kind":"webcontent","tab":"t_ab12"}
{"ev":"idle","t_ns":124100000}
```

- `process_start` is read from the OS (macOS `proc_pidinfo(PROC_PIDTBSDINFO)` start time, Linux `/proc/self/stat` field 22, Windows `GetProcessTimes`) and converted to the monotonic base, so time spent in the loader and dyld before `main` is included.
- `chrome_first_paint`: the first frame of our own UI (sidebar, URL bar) presented. If the chrome is native, use the first `CATransaction` commit completion / `WM_PAINT` after show / GTK `frame-clock` after-paint. If the chrome is a webview, use the double `requestAnimationFrame` signal below.
- `content_fcp`: a bench-only user script registers a `PerformanceObserver` for `paint` (`first-contentful-paint`) and, as a fallback, a double `requestAnimationFrame` after `DOMContentLoaded`, then posts to the UI process over the existing IPC. Logged with receive time (conservative: includes IPC latency, about 1 ms).
- `helper_pid`: the app reports the engine helper processes it knows about (section 5.6).
- `--bench-exit-after <milestone>` makes the app exit right after a milestone so hyperfine can time launches.

### 3.2 Bench commands over the agent channel

The same command channel agents use, plus a few bench-only verbs (only accepted when bench mode is on):

- `bench.milestones` returns the in-memory milestone log.
- `bench.helpers` returns helper PIDs with kind and owning tab or space.
- `bench.sleep_now <tab>` and `bench.wake <tab>` force tab sleep and wake.
- `bench.gc` asks every webview to run a full GC (`window.gc` is not available in WKWebView, so this is best effort: dispatch a memory pressure notification on macOS with `memory_pressure -S -l warn` from the harness instead).
- `bench.frame_probe <tab>` returns the timestamp of the next presented frame for that tab.

## 4. Harness architecture and tooling

### 4.1 Layout

```
crates/
  bench/            harness binary: `cargo run -p bench --release -- <suite>`
  bench-probe/      platform probes: process tree, memory, CPU, wakeups, energy
  bench-report/     JSON to markdown and SVG charts, baseline comparison
benches/            criterion and iai-callgrind benches for internal hot paths, per crate
bench/
  suites/*.toml     suite definitions (scenarios, N, warmups, browsers, gates)
  corpus/           corpus manifest, WPR archive hashes (archives stored as release assets or Git LFS)
  pages/            synthetic pages (blank, text, heavy DOM, video, timers, forms)
  arena/            local agent task apps (mini-arena) and task definitions
  baselines/        pinned baselines per machine ID
  budgets.json      absolute budgets and regression thresholds
```

`crates/*` is already the workspace member glob, so the three bench crates join the workspace with `publish = false`.

### 4.2 Libraries and tools

| Need | Choice | Notes |
|---|---|---|
| Cross-platform process list, CPU time, RSS | `sysinfo` | Enumeration, parent PIDs, names, cumulative CPU time, RSS. RSS is reported but never summed as a headline. |
| Linux PSS/USS/swap | `procfs` | Reads `/proc/<pid>/smaps_rollup` (`Pss`, `Private_Clean`, `Private_Dirty`, `SwapPss`). |
| macOS phys_footprint, wakeups, energy | `libc` FFI to `proc_pid_rusage(RUSAGE_INFO_V6)` | `ri_phys_footprint`, `ri_interrupt_wkups`, `ri_pkg_idle_wkups`, `ri_user_time`/`ri_system_time`, `ri_billed_energy`, `ri_energy_nj` where the OS provides it. Works for same-user PIDs without `task_for_pid`. Cross-checked against Apple's `footprint` tool. |
| macOS attribution of XPC helpers | `responsibility_get_pid_responsible_for_pid` (libsystem, unexported in headers, used by Activity Monitor) plus process-set diffing | See 5.6. |
| Windows memory and CPU | `windows` crate | `GetProcessMemoryInfo` with `PROCESS_MEMORY_COUNTERS_EX2` (`PrivateWorkingSetSize`, `PrivateUsage`), `QueryProcessCycleTime`, `GetProcessTimes`, Toolhelp32 snapshot for parent PIDs, WebView2 `ICoreWebView2Environment8::GetProcessInfos` for helper kinds. |
| Startup timing | `hyperfine` | `--warmup`, `--prepare`, `--runs`, `--export-json`. Harness also records its own spawn timestamps for first-paint metrics hyperfine cannot see. |
| Internal hot paths | `criterion` | Statistically sound wall-clock microbenchmarks, local and nightly. |
| Deterministic CI microbench | `iai-callgrind` | Instruction and cache-access counts under Valgrind on Linux; stable enough for per-PR gates on hosted runners. |
| Size attribution | `cargo-bloat`, `cargo-llvm-lines` | Per-crate and per-function size, LLVM IR line counts for monomorphization bloat. |
| Page corpus record/replay | Web Page Replay (`wpr`, Go, from catapult) | Records HTTP/1.1, HTTP/2 traffic into `.wprgo` archives; replays deterministically with its own root CA. |
| Local TLS trust | `mkcert` style root install of the WPR CA | Installed in system trust store on bench machines only. |
| Network shaping | macOS `dnctl` + `pfctl` (dummynet), Linux `tc netem`, Windows `clumsy` | Two profiles: loopback unthrottled, and "cable": 20 ms RTT, 50/10 Mbps. |
| Competitor automation | `thirtyfour` (W3C WebDriver from Rust) with `safaridriver`, `chromedriver`, `msedgedriver`, `geckodriver`; AppleScript/`open -a` for Arc and Orion | Driver use is limited to navigation and result reading; metrics come from self-reporting pages (4.3) so driver overhead is not measured. |
| Token counting | `tiktoken-rs` (`o200k_base`) offline; Anthropic `count_tokens` API in weekly runs | Offline count is the gated metric; Claude counts are reported weekly. |
| Statistics | `statrs` plus a small bootstrap implementation in `bench-report` | Medians, percentiles, bootstrap CI, Mann-Whitney U. |
| Trend storage and charts | `benchmark-action/github-action-benchmark` (custom JSON, "smaller is better" / "bigger is better") pushing to a `bench-data` branch, plus our markdown report | Established action for history and alert comments. |
| Video capture for visual metrics | ScreenCaptureKit (macOS), `ffmpeg` with `gdigrab`/`ddagrab` (Windows), `ffmpeg x11grab` / PipeWire (Linux) | Monthly visual validation of first paint and tab switch (sections 6.3, 9.3). |
| Tool pinning | Nix flake dev shell for harness tools (hyperfine, wpr, ffmpeg, valgrind) and a `bench/tools.lock` with versions for Windows (winget/scoop pinned) | Tool versions recorded in every result file. |

### 4.3 Self-reporting pages and the collector

To measure any browser the same way, corpus pages and synthetic pages are served through a local collector (part of `bench`, `hyper`-based, on `127.0.0.1`). A small script injected at replay time (WPR supports script injection; synthetic pages include it directly) posts a beacon to the collector with:

- `performance.timeOrigin`, Navigation Timing 2 entries (`responseStart`, `domContentLoadedEventEnd`, `loadEventEnd`), `first-contentful-paint`, `largest-contentful-paint` where the engine supports it, and a "settled" timestamp (no new resources and no long tasks for 1 s).
- User agent, `devicePixelRatio`, `innerWidth`/`innerHeight` (verifies the fixed window size).

The collector records the receive time on the harness monotonic clock. This gives "launch to first paint" and "navigation to load" for every browser, including Arc and Orion which have no WebDriver.

## 5. Metrics catalogue and measurement methods

### 5.1 Binary and install size

Measured per target: `aarch64-apple-darwin`, `x86_64-apple-darwin`, universal macOS, `x86_64-pc-windows-msvc`, `aarch64-pc-windows-msvc`, `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`.

Metrics:

- `binary.bytes`: stripped release executable.
- `bundle.bytes`: `Orbweave.app` total (`du -sk --apparent-size` equivalent via the harness walking files, counting apparent bytes, not blocks).
- `artifact.<kind>.bytes`: every distributed artifact. `.tar.gz`, `.zip`, `.dmg`, `.msi`/installer `.exe`, `.deb`, `.rpm`, `.snap`, AUR `-bin` tarball, npm tarball (`npm pack --dry-run --json`), PyPI wheels per platform, Docker image (`docker image inspect --format '{{.Size}}'`, compressed size from the registry manifest), Nix closure (`nix path-info -rS`), Homebrew bottle or cask download.
- `installed.<channel>.bytes`: disk used after install via each channel on a clean VM snapshot (brew, curl install.sh, winget, scoop, choco, snap, apt PPA, npm, uvx cache, cargo binstall). Measured release-only.
- `deps.runtime`: list of runtime shared libraries (`otool -L`, `ldd`, `dumpbin /dependents`) to catch accidental new dynamic deps.
- Attribution: `cargo bloat --release --crates -n 30` and `cargo bloat --release -n 50` stored with each nightly result so a size regression shows which crate grew.

Notes:

- Linux binary size excludes WebKitGTK (a system dependency); `.deb` dependency list is tracked so we do not accidentally pull new heavy packages.
- Docker and Nix closures include WebKitGTK and a virtual display; tracked for trend, gated only against our own baseline.
- Windows: WebView2 runtime is preinstalled on Windows 11; the Evergreen bootstrapper is not bundled. `WebView2Loader` is linked statically by `webview2-com`, so no extra DLL ships.

### 5.2 Startup

Scenarios (each for our browser and each competitor):

| Scenario | Definition |
|---|---|
| `cold_first_launch` | First launch after install from a fresh download (macOS includes Gatekeeper and notarization check; Windows includes SmartScreen and Defender first scan). Measured 5 times on restored VM or volume snapshots, release-only. |
| `cold` | After dropping file caches: macOS `sudo purge`, Linux `sync; echo 3 > /proc/sys/vm/drop_caches`, Windows RAMMap `-Et` (empty standby list). Fresh profile. |
| `warm` | Immediately after a previous launch and quit, caches hot. Fresh profile. |
| `warm_restore_10` | Warm, profile with 10 restored tabs (lazy restore on, as shipped). |
| `warm_restore_500` | Warm, profile with 500 tabs across 5 spaces and 20 folders, lazy restore on. Tests state load and sidebar render scale. |
| `cli_version` | `orbweave --version`. CLI process cost. |
| `cli_roundtrip` | `orbweave tab list --json` against a running app. Includes CLI start, connect, command, response, exit. |
| `mcp_initialize` | Time from spawning `orbweave mcp` (stdio) to the `initialize` response, and to `tools/list` response. |

Metrics per launch (milestones from 3.1):

- `t.main` = `main_entered - process_start`
- `t.chrome_first_paint` = `chrome_first_paint - spawn`
- `t.content_fcp` = `content_fcp - spawn`, start page is the local synthetic `blank-ntp.html` (a small new tab page) so the network is not measured.
- `t.idle` = time until the app logs `idle` (no pending work for 500 ms).
- hyperfine total wall time with `--bench-exit-after content_fcp`.

Commands:

```sh
hyperfine --warmup 3 --runs 30 --export-json out/startup-warm.json \
  --prepare 'rm -rf /tmp/bench-profile && cp -R bench/profiles/fresh /tmp/bench-profile' \
  'Orbweave.app/Contents/MacOS/orbweave --profile /tmp/bench-profile --bench-log /tmp/b.jsonl --bench-exit-after content_fcp --window 1280x800 bench://blank-ntp'

hyperfine --runs 15 --export-json out/startup-cold.json \
  --prepare 'sync && sudo purge && rm -rf /tmp/bench-profile && cp -R bench/profiles/fresh /tmp/bench-profile' \
  '...same command...'
```

Competitors: the harness spawns the browser with the start URL pointing at the collector, records spawn time, and reads the FCP beacon (4.3). Browsers are force-quit and their helper processes confirmed gone (poll up to 5 s) between runs. For Safari, Arc and Orion, `open -a` adds LaunchServices latency; for fairness our browser is also measured through `open -a` in a parallel variant, and the direct-exec number is labelled.

### 5.3 Idle CPU and wakeups

Scenarios, each 10 minutes after a 60 s settle, sampled every 1 s:

| Scenario | Setup |
|---|---|
| `idle_blank_focused` | One tab, `blank-ntp`, window focused, no input. |
| `idle_blank_occluded` | Same, window fully covered by another window. |
| `idle_blank_minimized` | Same, window minimized. |
| `idle_static_10` | 10 corpus pages with no animation (text, docs pages), one visible. |
| `idle_typical_10` | 10 corpus pages from the "typical" set (with timers, carousels, analytics scripts replayed), one visible. |
| `idle_agent_server` | `idle_blank_focused` plus MCP HTTP server listening and one stdio MCP client connected, no commands. |
| `idle_sleeping_50` | 50 tabs open, 40 asleep by policy, one visible static page. |

Metrics, per process and summed over the attributed tree:

- `cpu.pct`: CPU time delta / wall time, as percent of one core.
- `wakeups.per_s`: macOS `ri_interrupt_wkups + ri_pkg_idle_wkups` delta per second; Linux voluntary plus involuntary context switches from `/proc/<pid>/task/*/status` per second, and timer expiries via `perf stat -e timer:hrtimer_expire_entry,sched:sched_wakeup -p <pids>` in a parallel detailed run; Windows context switch rate via `Get-Counter '\Thread(*)\Context Switches/sec'` filtered by PID, cross-checked with `xperf`/WPR CPU scheduling trace in weekly runs.
- `threads`: thread count per process (catches thread leaks).
- Cross-check on macOS: `top -l 0 -s 1 -stats pid,command,cpu,idlew,power` must agree within 10%.

Our UI process must run its event loop with `ControlFlow::Wait`; any periodic work (sleep scheduler, archive sweep, backup) must use one coalesced timer with at least 60 s period and tolerant leeway (`NSTimer.tolerance`, `timerfd` with slack, `SetCoalescableTimer`).

### 5.4 Memory

Scenarios:

| Scenario | Setup |
|---|---|
| `mem_1` | One tab, `blank-ntp`. |
| `mem_1_heavy` | One tab, heavy corpus page (large SPA). |
| `mem_10` | 10 tabs, fixed list from the corpus "mix-10" set, opened sequentially, each loaded to "settled", last one visible. |
| `mem_50` | 50 tabs from "mix-50", sleeping **disabled**. Engine cost of 50 live pages. |
| `mem_50_shipped` | 50 tabs, sleeping enabled with bench timers (sleep after 60 s, `max_awake_tabs = 10`). As shipped behaviour. |
| `mem_spaces_5` | 5 spaces (5 separate data stores), 2 tabs each. Marginal cost per space. |
| `mem_agent_8` | 1 visible user tab plus 8 background agent tabs in a separate space running the agent loop (section 10.2). |
| `mem_longrun_8h` | Release-only soak: scripted browsing loop for 8 hours, sampled every 10 s. Detects leaks. |

Procedure: open tabs, wait for every tab "settled" plus 30 s, trigger memory pressure warn (macOS `memory_pressure -S -l warn`, Linux none, Windows none) on a separate "post-pressure" sample, then sample every 1 s for 60 s. Report steady-state median of the 60 s window and the peak during the opening phase.

Headline metric per OS:

| OS | Headline | Secondary | Why |
|---|---|---|---|
| macOS | Sum of `phys_footprint` over the attributed tree | Sum of RSS (labelled "overcounts shared"), per-process breakdown, `footprint` tool output for one run per scenario | `phys_footprint` is what Activity Monitor's Memory column and jetsam use: dirty plus compressed plus IOKit-attributed memory, excluding shared clean pages such as the dyld shared cache. |
| Linux | Sum of PSS (`smaps_rollup Pss + SwapPss`) | Sum of USS (`Private_Clean + Private_Dirty`), RSS, cgroup `memory.current` of the systemd scope | PSS splits shared pages fairly so the sum is meaningful; USS is what would be freed by killing everything. |
| Windows | Sum of private working set (`PrivateWorkingSetSize`) | Sum of commit (`PrivateUsage`), working set | Matches Task Manager's grouped "Memory (active private working set)"; commit shows pressure on the page file. |

Never sum RSS across processes as a headline: WebKit and Chromium helpers share large framework mappings, and RSS counts them once per process.

Derived metrics:

- `mem.per_tab_marginal` = (`mem_10` - `mem_1`) / 9 and (`mem_50` - `mem_10`) / 40.
- `mem.per_space_marginal` from `mem_spaces_5`.
- `mem.ui_process` reported separately: this is the part we fully control (Rust state, sidebar, snapshot thumbnails).

GPU memory: on macOS IOSurface and IOAccelerator memory is partly attributed to the GPU process footprint; on Windows GPU dedicated memory is read via `D3DKMTQueryStatistics` per process (weekly, informational).

### 5.5 Energy

Workloads (each 10 minutes after 60 s settle, 3 repetitions, interleaved across browsers):

| Workload | Description |
|---|---|
| `energy_idle_blank` | `idle_blank_focused`. |
| `energy_idle_10` | `idle_typical_10`. |
| `energy_browse_loop` | Scripted loop: every 30 s open the next corpus page, scroll 3 screens with smooth scrolling, switch to a previous tab. Same script for all browsers: a driver tab (`bench/pages/loop-driver.html`, served by the collector) opens and navigates the worker tabs with `window.open`, so it works without WebDriver and adds no driver overhead. |
| `energy_video` | Local 1080p video page, H.264 and VP9 variants, 10 min playback. |
| `energy_agent_bg` | User idle on a static page while 4 background agent tabs run the agent loop. |
| `battery_rundown` | Release-only on `mac-laptop`: full charge, brightness at a fixed nits value, `energy_browse_loop` until 20% battery, report hours. |

Methods:

- macOS: `sudo powermetrics --samplers tasks,cpu_power,gpu_power --show-process-coalition --show-process-energy -i 1000 -n 600 -f plist`. Coalition grouping puts WebKit XPC helpers under the host app, which is the right attribution. Report coalition "energy impact" (same model as Activity Monitor) and package CPU+GPU power in mW minus a 2-minute idle baseline taken with no browser running. Per-process `ri_energy_nj` / `ri_billed_energy` from `proc_pid_rusage` as a no-sudo cross-check.
- Linux: RAPL via `perf stat -a -e power/energy-pkg/,power/energy-cores/,power/energy-gpu/` (or `/sys/class/powercap/intel-rapl:*/energy_uj`, root required) minus idle baseline. `powertop --csv` for per-process wakeups and estimated power, informational.
- Windows: Energy Estimation Engine (E3) per-process estimates, read from a WPR trace with the power/energy profile and from `powercfg /srumutil` for the hourly rundown. On Intel, package power through RAPL MSRs read by LibreHardwareMonitor as a cross-check. Windows energy is reported but not gated (E3 is modelled, not measured).

### 5.6 Process attribution (the part most benchmarks get wrong)

The process set that "belongs" to a browser:

| Browser | Helper processes | Attribution method |
|---|---|---|
| Ours, macOS | `com.apple.WebKit.WebContent` (one per webview or per site with site isolation), `com.apple.WebKit.Networking` (shared per UI process), `com.apple.WebKit.GPU` (one per UI process), plus our MCP child if spawned | WebKit helpers are XPC services launched by launchd, so their parent PID is 1. Use (a) `responsibility_get_pid_responsible_for_pid(helper) == our_pid`, (b) the app's own `helper_pid` events (WKWebView `_webProcessIdentifier` SPI, used only in bench mode), and (c) process-set diff: snapshot all `com.apple.WebKit.*` PIDs before launch and after "settled". All three must agree; the harness fails the run on mismatch. |
| Ours, Linux | `WebKitWebProcess`, `WebKitNetworkProcess`, `WebKitGPUProcess` (newer WebKitGTK), `bwrap` sandbox wrappers, `xdg-dbus-proxy` | Descendants by PPID (`sysinfo`), cross-checked with the systemd scope cgroup membership. |
| Ours, Windows | `msedgewebview2.exe` browser, GPU, utility (network, audio, storage), renderer, crashpad processes | Descendants by PPID via Toolhelp32 (helpers are children of the WebView2 browser process, which is our child), cross-checked with `GetProcessInfos` kinds. We use a dedicated user data folder, so no other app shares our WebView2 browser process. |
| Safari | `Safari`, `com.apple.WebKit.*`, `Safari Networking`, `SafariBookmarksSyncAgent` and other Safari agents | Responsible PID equals Safari, plus process-set diff. Background agents started by launchd regardless of Safari (e.g. `SafariBookmarksSyncAgent`) are listed separately as "system-shared" and excluded from the headline, with the exclusion noted. |
| Orion | Orion plus WebKit XPC helpers | Same as Safari. |
| Chrome, Edge, Arc | Main process plus `Helper`, `Helper (Renderer)`, `Helper (GPU)`, `Helper (Plugin)`, crashpad | Descendants by PPID. Arc also runs companion processes (record any extra names). |
| Firefox | Main plus content processes (`-contentproc`), GPU, socket, RDD, utility | Descendants by PPID. |
| Playwright Chromium headless | Node driver process, `chrome-headless-shell` and its children | Descendants of the Playwright launcher, including the Node process (it is part of the agent's cost). |
| agent-browser | CLI, its daemon, and its browser processes | Descendants of the daemon plus the browser it launched, found by PPID and by the user data dir argument on the command line. |

Also recorded: WebKit's prewarmed and cached web processes. WebKit keeps a prewarmed WebContent process and a process cache for back/forward navigation; these count toward our total (they exist because of us). The report shows them as a separate line so their effect on tab sleeping is visible.

## 6. Interaction latency

### 6.1 Tab switch

Cases:

- `switch_awake_same_space`: switch between two awake tabs (corpus "typical" pages).
- `switch_awake_cross_space`: switch to an awake tab in another space (different data store).
- `switch_sleeping`: switch to a sleeping tab. Two timestamps: snapshot image shown, and live content first frame after reload.
- `switch_heavy`: switch to an awake heavy SPA tab.

Method: the harness triggers the switch through (a) synthetic keyboard shortcut via `CGEventPost` / `SendInput` / `uinput` (end-to-end, includes input handling) and (b) the `tab.activate` command (excludes OS input path). In bench mode the app logs `switch_input` when the key event or command arrives and `switch_presented` when the target webview's next frame after becoming visible is presented (`bench.frame_probe`: double `requestAnimationFrame` posted back over IPC, receive time).

N = 100 switches per case, alternating direction, 300 ms between switches, 10 warmups. Report p50, p95, p99.

Competitors: keyboard shortcut (Cmd+Option+Right / Ctrl+Tab) plus the visual method below, since we cannot instrument their internals.

### 6.2 Other UI latencies

| Metric | Definition |
|---|---|
| `ui.command_bar_open` | Shortcut to command bar first frame visible. |
| `ui.command_bar_query` | Keystroke to results updated, with 10,000 history entries and 500 tabs. |
| `ui.new_tab` | Shortcut to new tab page FCP. |
| `ui.space_switch` | Shortcut to the new space's active tab presented. |
| `ui.sidebar_scroll_500` | Sidebar with 500 tabs: frame time p95 during a 2 s fling. |
| `ui.restore_500` | Startup delta of `warm_restore_500` vs `warm`. |

### 6.3 Visual validation

Monthly and on major changes, record the screen at 120 fps (ScreenCaptureKit on macOS, `ddagrab` on Windows, PipeWire on Linux) while the harness injects input. Each test page has a distinct solid-colour marker block; a small analyser (Rust, `ffmpeg` decoded frames) finds the first frame where the marker region changes. This validates that the in-app timestamps match what a user sees, within one frame. It also produces "visually complete" times for page loads, comparable across all browsers.

## 7. Tab sleeping effectiveness

Sleeping, as designed: the webview is destroyed (its WebContent or renderer process exits or returns to the engine's cache), and we keep URL, title, favicon, scroll position and a compressed snapshot image on disk with a small thumbnail in memory.

Scenario `sleep_reclaim`:

1. Open 20 tabs from "mix-20", all settled. Measure tree memory `M_awake`.
2. Force 19 to sleep (`bench.sleep_now`), wait 10 s, trigger memory pressure warn on macOS, wait 10 s. Measure `M_asleep`.
3. Measure `M_one` = memory with only the one awake tab (fresh launch, same tab).

Metrics:

- `sleep.reclaim_ratio` = (`M_awake` - `M_asleep`) / (`M_awake` - `M_one`). 1.0 means sleeping a tab frees everything it cost.
- `sleep.residual_per_tab` = (`M_asleep` - `M_one`) / 19. What a sleeping tab still costs (UI state, thumbnail, engine caches).
- `sleep.time_to_reclaim`: time from sleep command until 90% of the eventual reclaim is visible in the memory samples (1 s sampling, 100 ms in a detailed run).
- `sleep.wake_latency`: from `switch_sleeping`, both snapshot-shown and live-content times.
- `sleep.restore_fidelity`: after wake, URL equal, scroll position within 5 px, same-document state restored where the page supports it (checked on 20 corpus pages). Pass rate.
- `sleep.process_count`: helper process count before and after (detects the WebKit process cache keeping processes alive).
- Policy correctness: in `mem_50_shipped`, the count of awake tabs never exceeds `max_awake_tabs` plus audible and pinned exemptions, and audible tabs never sleep (`never_sleep_audible`).

Also measured for comparison: Chrome Memory Saver, Edge sleeping tabs, Safari (no explicit sleeping; jetsam only), Arc auto-archive, Firefox tab unloading, using each browser's own policy at default settings over a 30 minute idle with 20 tabs (their timers are not configurable to seconds, so this is a weekly long test).

## 8. Page load

### 8.1 Local recorded corpus (gated)

Corpus construction:

- Source list: a pinned Tranco list ID, top 200 filtered to sites that render without login, plus 20 hand-picked categories we care about (docs sites, GitHub repo page, news article, e-commerce product page, SPA dashboard demo, web mail login page, video page, maps demo, social feed logged-out, heavy JS framework sites).
- Final corpus: 50 pages, split into sets `mix-10`, `mix-20`, `mix-50`, "static" (no animation), "typical", "heavy".
- Recorded once with `wpr record` through Chrome, then validated by replaying in every browser; pages that fail in any engine are replaced. Each archive is content-addressed (sha256 in `bench/corpus/manifest.toml`); re-recording is a deliberate, versioned event (`corpus-v1`, `corpus-v2`) and resets baselines.
- Replay: `wpr replay --http_port=80 --https_port=443 --inject_scripts=deterministic.js,beacon.js archive.wprgo`. `deterministic.js` (from WPR) fixes `Date`, `Math.random` and similar for determinism. Hostnames resolve to 127.0.0.1 through a local DNS override (`dnsmasq` on macOS and Linux, hosts file on Windows), so every browser connects normally over TLS, trusting the WPR root CA. Our browser and all competitors use the same path with no proxy configuration, which keeps the comparison fair.
- Network profiles: `loopback` and `cable` (20 ms RTT, 50 Mbps down, 10 Mbps up).

Procedure per browser, per page: 3 warmup loads, then 20 measured loads, each in a new tab (cache state "warm HTTP cache") and a separate 10 loads with a cleared cache ("cold cache", fresh profile per load). Page order randomized per run; browsers interleaved.

Metrics from the beacon: `ttfb`, `fcp`, `lcp` (where supported; WebKit versions without LCP fall back to visual metrics), `dcl`, `load`, `settled`, plus `visually_complete` from 6.3 in monthly runs. Also count of JS errors and failed requests (compatibility signal).

Our overhead: our injected user scripts (agent snapshot helpers, boosts, content blocker) are measured separately with `performance.measure` marks. Target: under 2 ms of main-thread time per navigation, and they must be lazily injected for agent tabs only where possible.

### 8.2 Live top sites (informational)

Weekly, 25 sites from the pinned Tranco list, logged-out, fresh profile, 10 loads per site per browser, interleaved, same network. Reported with wide CIs and never gated. Also produces a compatibility table (page renders, no fatal errors, screenshot diff against Safari within threshold), which matters because WebKitGTK and WKWebView may differ from Safari.

## 9. Engine benchmarks (reference only)

| Suite | Version | Source | Notes |
|---|---|---|---|
| Speedometer | 3.1 (pinned commit) | Served locally from a git checkout | Started automatically via its URL parameters; results read from the page. |
| JetStream | 2.2, and JetStream 3 once it ships as stable | Served locally | Long run; once per nightly. |
| MotionMark | 1.3.1 | Served locally | Window size fixed at 1280x800 (score depends on it); also run at 1600x1000 weekly. |

Runs: 5 iterations per suite per browser, interleaved, median and spread reported.

Interpretation rules:

- macOS: our score must be within the noise of Safari's (same WebKit). A gap means our configuration is wrong (examples: WKWebView considered not visible or occluded and throttled, a debug or inspectable setting, Low Power Mode, a content process sharing setting, a missing JIT entitlement). Gate: ours / Safari at least 0.97.
- Windows: compare to Edge (same Blink, WebView2 uses the same engine). Gate: ours / Edge at least 0.97.
- Linux: compare to GNOME Web (Epiphany) on the same WebKitGTK version. Gate: ours / Epiphany at least 0.97. Chrome and Firefox will likely score higher on Linux; that is an engine fact, reported honestly.
- Against our own baseline: fail on more than 3% drop.

## 10. Agent performance

All agent benchmarks drive pages from the local corpus and the local mini-arena, never live sites with real accounts.

### 10.1 Per-command latency

Commands: `navigate` (to a local page, until load), `snapshot` (accessibility-style tree with refs), `click` (by ref), `fill` (by ref, 20 chars), `type` (keystrokes, 20 chars), `select`, `screenshot` (viewport PNG and JPEG q80, 1280x800 at device scale), `screenshot_full` (full page), `eval` (trivial expression), `wait_for` (selector already present), `tabs.list`, `tab.new` (background).

Transports measured separately:

- `cli`: one `orbweave <cmd>` process per command (includes CLI start).
- `mcp_stdio`: persistent stdio session, JSON-RPC round trip measured in the client.
- `mcp_http`: streamable HTTP, persistent session, round trip.
- `internal`: server-side span from request parsed to response serialized, from bench log. Tells us what is ours versus engine.

Pages: 10 corpus pages covering DOM sizes from 300 to 20,000 nodes, plus synthetic stress pages (deep shadow DOM, 50 iframes, 5,000-row table, canvas-heavy page).

Method: 20 warmups, 200 measured calls per command per page, foreground tab and background tab variants. Report p50, p95, p99 and the internal fraction.

Competitors, same pages, same client machine:

- Playwright MCP (`@playwright/mcp`, pinned version) with headed Chromium and headless Chromium: `browser_navigate`, `browser_snapshot`, `browser_click`, `browser_type`, `browser_take_screenshot`.
- agent-browser CLI (pinned version): `open`, `snapshot`, `click`, `fill`, `screenshot`.
- Chrome DevTools MCP (pinned) as a third reference where the command maps cleanly.

A thin adapter per tool maps our command names onto theirs; commands without an equivalent are marked "n/a", not approximated.

Also measured: `first_command_cold`: from "agent starts the tool" to the first successful snapshot, which includes browser launch for Playwright and agent-browser, and connect-to-running-app for ours.

### 10.2 Parallel throughput

Agent loop (one iteration): background tab `navigate` to a mini-arena form page, `snapshot`, `fill` 5 fields, `click` submit, `wait_for` result, `snapshot`, verify result text. Deterministic, no model involved.

Run N = 1, 2, 4, 8, 16, 32 concurrent loops, each in its own background tab, 3 minutes per N after 30 s warmup. Variants: all tabs in one space (shared data store) and one space per agent (isolated stores).

Metrics:

- `par.throughput` iterations per minute.
- `par.scaling_efficiency` = throughput(N) / (N x throughput(1)).
- `par.latency_p95` per command at each N.
- `par.mem` and `par.cpu` of the tree at each N.
- `par.errors`: any failed iteration (must be zero).
- `par.user_disturbance`: while agents run, the user's visible tab runs a 60 fps animation probe page and a typing probe. Report the visible tab's frame time p95, dropped frame percentage, and input-to-paint latency p95 compared to the same probe with no agents. Also count focus steals and window activations (must be zero), and visible-window repaints caused by agent tabs (must be zero).
- `par.bg_liveness`: in background tabs, measure `setTimeout(0)` and `requestAnimationFrame` rates. Hidden WKWebViews and occluded WebView2 controllers throttle timers and may stop rendering; agents need rendering for screenshots and layout-dependent clicks. This benchmark proves our background-tab hosting strategy (offscreen window, visibility overrides) keeps them live at an acceptable rate without full foreground cost.

Competitors: Playwright with N pages in one context and N contexts in one browser; agent-browser with N sessions.

### 10.3 Snapshot size and quality

For each corpus page and mini-arena page, capture the snapshot from ours, Playwright MCP `browser_snapshot`, and agent-browser `snapshot` (default and its interactive-only or compact mode, each labelled).

Metrics:

- `snap.tokens.o200k`: tokens with `tiktoken-rs` `o200k_base`. Deterministic, gated.
- `snap.tokens.claude`: tokens via the Anthropic `count_tokens` endpoint, weekly, informational. Only public or synthetic page content is sent.
- `snap.bytes`.
- `snap.coverage`: fraction of ground-truth interactive elements present with correct role and accessible name and an actionable ref. Ground truth: Playwright `ariaSnapshot()` of the same page filtered to interactive roles, plus manual annotations for the mini-arena pages. Must stay at least 0.99 for ours; a token reduction that lowers coverage is a regression.
- `snap.ref_stability`: fraction of refs that still resolve to the same element after a no-op re-snapshot and after a small DOM mutation.
- `snap.latency` comes from 10.1.

Also tool-definition context cost: tokens of the `tools/list` response for each MCP server, and tokens of our installed skill files. These are paid on every agent session.

### 10.4 End-to-end task suite

Three tiers:

1. MiniWoB++ subset (about 50 tasks, static HTML, served locally). Fast, run nightly with a small model budget.
2. Mini-arena (in-repo, about 40 tasks): local synthetic apps covering login with the vault, multi-step checkout, settings forms, data table filtering and export, file upload, date pickers, modals, shadow DOM, iframes, infinite scroll, SPA routing, a two-tab task (copy from one app into another), and a parallel task (process 10 records concurrently in background tabs). Each task has a programmatic success checker reading the app's backend state.
3. WebArena (the self-hosted Docker environments: shopping, admin, forum, GitLab, wiki, map), a fixed 100-task subset, weekly.

Control the agent, vary the browser tool. A minimal reference agent loop in `crates/bench` (fixed model, fixed system prompt, temperature 0 where supported, fixed max steps 30, fixed tool-result truncation) runs the same tasks with three tool backends: ours (MCP), Playwright MCP, agent-browser. Separately, real agent CLIs are run headless with each backend configured as an MCP server or skill: Claude Code (`claude -p` with an MCP config), Codex (`codex exec`), to capture realistic behaviour. Model versions are pinned and recorded.

Each task is run 5 times per backend. Metrics:

- `task.success_rate` with Wilson 95% interval.
- `task.time_median` wall time to completion (successful runs only) and p90.
- `task.steps_median` tool calls.
- `task.tokens_in`, `task.tokens_out` per task, and estimated cost.
- `task.user_disturbance` events (focus steals, visible tab changes) for tasks marked "background".
- Failure taxonomy (wrong element, stale ref, timeout, navigation error, vault failure), tagged by a deterministic checker plus manual review for the weekly report.

Vault sign-in tasks also assert the secret never appears in any tool result, log line, snapshot or screenshot OCR text (security test riding on the benchmark).

### 10.5 Recording overhead

While recording a demo video of a background agent tab at 30 fps (and 60 fps), measure: tree CPU, dropped frames in the recording, output bitrate and file size per minute, and the user-visible tab's frame time p95. Compared against recording off.

## 11. Methodology summary

| Suite | Warmups | Measured N | Statistic | Order |
|---|---|---|---|---|
| Startup warm | 3 | 30 | median, p95, bootstrap CI | interleaved by browser, round-robin |
| Startup cold | 1 | 15 | median, p95 | interleaved |
| Idle CPU/wakeups | 60 s settle | 600 x 1 s samples, 3 repetitions | median of per-repetition means, p95 of samples | browsers in randomized order |
| Memory | settle plus 30 s | 60 x 1 s samples, 5 repetitions | median of steady-state medians, peak | randomized |
| Energy | 60 s settle | 10 min, 3 repetitions | median, min-max | randomized, 5 minute cooldown between |
| Tab switch | 10 | 100 per case | p50, p95, p99 | alternating direction |
| Page load corpus | 3 per page | 20 warm cache, 10 cold cache, per page | per-page median, then geometric mean across pages | page order randomized, browsers interleaved |
| Engine suites | 1 | 5 | median | interleaved |
| Agent latency | 20 | 200 per command per page | p50, p95, p99 | tools interleaved per page |
| Parallel | 30 s | 3 min per N | median throughput, p95 latency | ascending N, repeated twice (once descending) |
| Task suite | none | 5 runs per task per backend | success rate with Wilson CI, medians | backends interleaved per task |
| criterion | criterion default (3 s warmup) | criterion default sampling | criterion estimate and CI | n/a |
| iai-callgrind | n/a | 1 (deterministic) | instruction count | n/a |

Rules:

- Noise floor calibration: each machine runs a weekly A/A test (same build against itself, 5 full runs). For each metric, the noise floor is the 95th percentile of the absolute relative difference between A/A pairs. Regression thresholds are `max(threshold_in_budgets_json, 2 x noise_floor)`, so gates never fire on noise.
- Outliers are never silently dropped. Samples beyond 3 MAD are flagged in the report; a run with more than 5% flagged samples is marked "unstable" and rerun once automatically.
- Comparisons between two builds use the bootstrap CI of the ratio of medians (10,000 resamples). A regression is declared when the lower bound of the ratio CI exceeds `1 + threshold` (for "smaller is better" metrics).
- Geometric mean across pages for page load, so one heavy page does not dominate.
- Every run records versions of everything: OS build, WebKit framework version (macOS `CFBundleVersion` of `WebKit.framework`), WebKitGTK version, WebView2 runtime version, each competitor's version, tool versions, git SHA, rustc version, target triple, hardware model, CPU, RAM, display, power source, thermal state.

## 12. Result format

### 12.1 JSON (one file per suite run)

Schema id `bench-result/v1`, generated with `schemars` from the Rust types in `bench-report`, so the format is versioned and validated.

```json
{
  "schema": "bench-result/v1",
  "suite": "memory",
  "run_id": "2026-12-24T02:00:00Z-mac-ref-3f2a9c1",
  "git": {"sha": "3f2a9c1", "branch": "main", "dirty": false},
  "build": {"profile": "release", "target": "aarch64-apple-darwin", "rustc": "1.88.0", "binary_bytes": 5242880},
  "machine": {
    "id": "mac-ref", "model": "Mac16,10", "cpu": "Apple M4", "ram_gb": 16,
    "os": "macOS 27.2 (build id)", "engine": {"name": "WebKit", "version": "621.1.x"},
    "display": {"w": 1920, "h": 1080, "scale": 2}, "power": "ac", "thermal": "nominal"
  },
  "preflight": {"passed": true, "load_avg_1m": 0.08, "cpu_idle_pct": 99.1, "blocked_processes": []},
  "tools": {"hyperfine": "1.19.0", "wpr": "corpus-v1@sha256:..."},
  "browsers": [{"id": "ours", "version": "0.1.0"}, {"id": "safari", "version": "27.2"}],
  "results": [
    {
      "metric": "mem.tree.footprint_bytes",
      "scenario": "mem_10",
      "browser": "ours",
      "unit": "bytes",
      "direction": "smaller_is_better",
      "samples": [412000000, 409500000, 410200000],
      "summary": {"n": 5, "median": 410200000, "p95": 413100000, "mad": 1100000, "ci95": [409100000, 411800000]},
      "breakdown": [
        {"pid_kind": "ui", "median": 48000000},
        {"pid_kind": "webcontent", "count": 10, "median": 290000000},
        {"pid_kind": "networking", "median": 22000000},
        {"pid_kind": "gpu", "median": 50200000}
      ],
      "flags": []
    }
  ]
}
```

All values are stored in base units (bytes, nanoseconds, millijoules, counts). Raw samples are always kept so any later analysis can be redone.

A second, flattened file per run in `github-action-benchmark` custom format (`[{"name","unit","value","range"}]`) feeds trend charts.

### 12.2 Markdown report

Generated by `bench-report` per run and per comparison. Structure:

1. Header line: machine, OS, engine version, git SHA, date.
2. Gate summary table: metric, baseline, current, delta, threshold, status (`ok`, `warn`, `REGRESSION`, `improved`).
3. One table per suite: browsers as columns, median with p95 in parentheses, best value per row in bold.
4. Per-process breakdown tables for memory.
5. SVG charts (generated with `plotters`): startup distribution, memory vs tab count (1/10/50) per browser, parallel throughput vs N, token counts per page.
6. Caveats section listing anything excluded (for example "Safari system agents excluded: SafariBookmarksSyncAgent 12 MB").

Example gate table:

```
| metric | scenario | baseline | current | delta | threshold | status |
|---|---|---|---|---|---|---|
| t.content_fcp p50 | warm | 182 ms | 186 ms | +2.2% | 7% | ok |
| mem.tree.footprint | mem_10 | 398 MB | 410 MB | +3.0% | 5% | ok |
| wakeups.per_s | idle_blank_focused | 0.6 | 2.1 | +250% | 20% | REGRESSION |
```

Reports for releases are published as a page on the project site (`orbweave.pulkit.page/benchmarks`), built from the same markdown, using only synthetic and public corpus data.

## 13. CI gates

### 13.1 Cadence

| Trigger | Where | Suites | Time budget |
|---|---|---|---|
| Every PR | `gh-hosted` (3 OSes) | Binary and artifact size, `cargo bloat` diff, `iai-callgrind` hot paths, snapshot token counts and coverage on the corpus (headless capture on Linux WebKitGTK with Xvfb), tool-definition token count, CLI `--version` instruction count | 15 min |
| PR with `bench` label | self-hosted `mac-ref` (and others on request) | Startup warm, memory `mem_1`/`mem_10`, idle `idle_blank_focused`, tab switch awake, agent latency for snapshot/click/fill/screenshot | 30 min |
| Nightly on `main` | `mac-ref`, `linux-ref`, `win-ref` | Everything ours-only except task suite tiers 2-3 and energy; MiniWoB++ subset | 2 h per machine |
| Weekly | all self-hosted | Competitor comparisons, energy, live top sites, mini-arena and WebArena task suites, A/A noise calibration, visual validation monthly | 6 to 8 h |
| Release | all, plus clean VMs | Full suite, install-size per channel, cold first launch, 8 h soak, battery rundown, published report | 1 day |

### 13.2 Regression thresholds (relative to baseline)

Thresholds apply to the median unless stated. Effective threshold is `max(value below, 2 x measured noise floor)`.

| Metric | Fail | Warn |
|---|---|---|
| `binary.bytes`, `artifact.*.bytes` | more than +2% or more than +256 KiB | more than +0.5% |
| `iai` instructions (any hot path) | more than +3% | more than +1% |
| `snap.tokens.o200k` (corpus total) | more than +2% | more than +0.5% |
| `snap.coverage` | any drop below 0.99, or drop of more than 0.5 pts | any drop |
| Tool definitions tokens | more than +5% | any increase |
| Startup `t.chrome_first_paint`, `t.content_fcp` (warm) | more than +7% | more than +3% |
| Startup cold | more than +10% | more than +5% |
| `cli_roundtrip`, `mcp_initialize` | more than +10% | more than +5% |
| Idle `cpu.pct` | more than +20% or above absolute budget | more than +10% |
| Idle `wakeups.per_s` | more than +20% or above absolute budget | more than +10% |
| Memory (any scenario headline) | more than +5% | more than +2% |
| `mem.ui_process` | more than +5% or more than +3 MB | more than +2% |
| `sleep.reclaim_ratio` | drop of more than 0.05 | drop of more than 0.02 |
| `sleep.residual_per_tab` | more than +15% | more than +5% |
| Tab switch p95 | more than +10% | more than +5% |
| Page load corpus geomean (`fcp`, `load`) | more than +5% | more than +2% |
| Engine suite score vs own baseline | drop of more than 3% | drop of more than 1.5% |
| Engine suite ratio vs same-engine browser | below 0.97 | below 0.98 |
| Agent command latency p50 | more than +10% | more than +5% |
| Agent command latency p95 | more than +15% | more than +7% |
| Parallel throughput at N=8 and N=16 | drop of more than 7% | drop of more than 3% |
| `par.user_disturbance` frame p95 | more than +10% or any focus steal | more than +5% |
| `task.success_rate` (mini-arena, ours) | Wilson intervals of current and baseline do not overlap, and drop of 5 pts or more | drop of 3 pts or more |
| Energy (macOS, Linux) | more than +10% | more than +5% |

### 13.3 Absolute budgets

Independent of deltas, a metric above its budget fails the nightly. Budgets live in `bench/budgets.json` (bytes, decimal MB) and start equal to the "ceiling" column in section 14. The per-PR `size` CI job already enforces the macOS arm64 binary ceiling with `cargo xtask size macos-arm64-binary target/release/orbweave`, which fails when the release binary is above it. Tightening a budget is a normal PR; loosening one requires the `budget-change` label and a written reason in the PR's commit message.

### 13.4 Mechanics

- Per-PR: a GitHub Actions job builds release, runs the deterministic suites, compares against the latest `main` result stored on the `bench-data` branch, and posts the gate table as a single updating PR comment. Failure blocks merge via a required status check.
- Labelled PR runs on `mac-ref` compare against the nightly baseline and against a fresh `main` build run in the same job (A/B interleaved), which removes day-to-day drift.
- Nightly failures open (or update) one issue per regressed metric with the report attached, and start an automatic bisect on the self-hosted runner: `git bisect run cargo run -p bench --release -- bisect <suite> <metric> <threshold>` over the commits since the last green nightly, limited to the failing scenario with reduced N.
- Self-hosted runners only run jobs from the repository's own branches (no fork PRs) to keep the bench machines safe.

### 13.5 Baselines

- Baseline for a metric on a machine is the median of the last 5 green nightly runs on `main`, not a single run.
- When the preflight detects an OS, WebKit, WebKitGTK or WebView2 version change, or a corpus version change, the harness marks the run "environment change", does not gate it, and starts a fresh baseline from the next 5 runs. The report states the environment delta explicitly so an engine improvement is not credited to us (and an engine regression is not blamed on us).
- Intentional regressions (a feature that costs memory) land with the `bench-rebaseline` label; the merge commit message records the accepted delta.

## 14. Target numbers

These are initial targets for v1 on the reference machines, to be revised after the first month of real data. "Target" is what we aim for; "ceiling" is the initial absolute budget that fails CI. Competitor-relative targets are measured on the same machine in the same run.

### 14.1 Size

| Metric | Target | Ceiling |
|---|---|---|
| macOS arm64 stripped binary | 6 MB | 10 MB |
| macOS universal `.app` | 14 MB | 22 MB |
| macOS `.dmg` / tar.gz | 6 MB | 10 MB |
| Windows x64 `.exe` | 7 MB | 12 MB |
| Windows installer / zip | 5 MB | 9 MB |
| Linux x64 binary (excluding WebKitGTK) | 7 MB | 12 MB |
| `.deb`, AUR `-bin` tarball | 4 MB | 7 MB |
| npm package tarball (wrapper; binary fetched per platform) | 20 KB | 100 KB |
| PyPI wheel per platform | 7 MB | 12 MB |
| Docker image (compressed, includes WebKitGTK and Xvfb) | 150 MB | 250 MB |
| For context | Chromium-based browsers ship hundreds of MB; we expect at least 50x smaller download than Chrome, Edge or Arc | n/a |

### 14.2 Startup (warm, macOS `mac-ref`)

| Metric | Target | Ceiling | Relative target |
|---|---|---|---|
| `t.main` | 10 ms | 25 ms | n/a |
| `t.chrome_first_paint` | 100 ms | 200 ms | faster than Safari's first window |
| `t.content_fcp` (local new tab page) | 200 ms | 350 ms | at most Safari, at most 0.6x Chrome |
| Cold `t.content_fcp` | 450 ms | 800 ms | at most Safari cold |
| `warm_restore_500` minus `warm` | 30 ms | 80 ms | n/a |
| `cli_version` | 3 ms | 8 ms | n/a |
| `cli_roundtrip` | 10 ms | 25 ms | n/a |
| `mcp_initialize` to `tools/list` | 30 ms | 80 ms | 5x faster than Playwright MCP |

Windows: WebView2 environment creation is a known fixed cost; targets are `t.chrome_first_paint` 200 ms (ceiling 400) and `t.content_fcp` 450 ms (ceiling 800) warm, at most Edge's. Linux: `t.content_fcp` 300 ms (ceiling 600) warm, at most Epiphany's.

### 14.3 Idle

| Scenario | Metric | Target | Ceiling |
|---|---|---|---|
| `idle_blank_focused` | UI process CPU | 0.05% | 0.2% |
| `idle_blank_focused` | UI process wakeups/s | 0.5 | 2 |
| `idle_blank_focused` | tree CPU | 0.2% | 0.5% |
| `idle_blank_focused` | tree wakeups/s | 3 | 10 |
| `idle_blank_occluded` / minimized | tree wakeups/s | 1 | 5 |
| `idle_typical_10` | tree CPU | at most Safari's | 1.2x Safari |
| `idle_agent_server` | delta vs `idle_blank_focused` | 0 wakeups/s added | 0.5 added |
| `idle_sleeping_50` | tree CPU | within 10% of `idle_static_10` | 1.3x |

### 14.4 Memory (headline per OS: macOS footprint, Linux PSS, Windows private working set)

| Scenario | macOS target / ceiling | Linux target / ceiling | Windows target / ceiling | Relative target |
|---|---|---|---|---|
| `mem_1` (blank) | 110 / 160 MB | 120 / 180 MB | 150 / 220 MB | at most 0.8x Safari, at most 0.4x Chrome |
| UI process alone, `mem_1` | 35 / 55 MB | 35 / 55 MB | 30 / 50 MB | n/a |
| `mem_10` | at most Safari | at most Epiphany | at most Edge | at most 0.6x Chrome |
| `mem_50_shipped` | at most 1.5x our `mem_10` | same | same | at most 0.5x Chrome default, at most Safari |
| `mem.per_space_marginal` | 8 / 20 MB | 10 / 25 MB | 15 / 35 MB | n/a |
| `mem_agent_8` | at most 0.7x Playwright headed with 8 pages | same | same | n/a |
| `mem_longrun_8h` growth | under 5% after the first hour | same | same | n/a |

### 14.5 Energy

| Workload | Target |
|---|---|
| `energy_idle_blank` | at most Safari's energy impact; at most 0.5x Chrome's |
| `energy_browse_loop` | at most 1.05x Safari; at most 0.75x Chrome |
| `energy_video` | at most 1.05x Safari (hardware decode must be active; verify in powermetrics media engine usage) |
| `energy_agent_bg` (4 agents) | at most 0.6x Playwright headed Chromium doing the same loop |
| `battery_rundown` | at least 0.95x Safari's hours |

### 14.6 Interaction

| Metric | Target p50 / p95 | Ceiling p95 |
|---|---|---|
| `switch_awake_same_space` | 8 / 16 ms | 33 ms |
| `switch_awake_cross_space` | 10 / 20 ms | 40 ms |
| `switch_sleeping` snapshot shown | 10 / 16 ms | 33 ms |
| `switch_sleeping` live content (local page) | 150 / 300 ms | 500 ms |
| `ui.command_bar_open` | 16 / 33 ms | 50 ms |
| `ui.command_bar_query` (10k history) | 4 / 8 ms | 16 ms |
| `ui.sidebar_scroll_500` frame time | 8 / 16 ms | 20 ms |

### 14.7 Tab sleeping

| Metric | Target | Ceiling |
|---|---|---|
| `sleep.reclaim_ratio` | at least 0.90 | at least 0.80 (floor) |
| `sleep.residual_per_tab` | 0.5 MB | 1.5 MB |
| `sleep.time_to_reclaim` | 3 s | 10 s |
| `sleep.restore_fidelity` | 100% URL, at least 95% scroll | 90% scroll (floor) |

### 14.8 Page load and engine

| Metric | Target |
|---|---|
| Corpus FCP and load geomean vs same-engine browser (Safari, Edge, Epiphany) | within 3% (ceiling 5%) |
| Our injected scripts main-thread cost per navigation | under 2 ms (ceiling 5 ms) |
| Speedometer 3.1, JetStream, MotionMark vs same-engine browser | at least 0.98x (floor 0.97x) |

### 14.9 Agent

| Metric | Target p50 / p95 (internal, `mcp_stdio` round trip) | Relative target |
|---|---|---|
| `snapshot` (median corpus page, about 1,500 nodes) | 25 / 60 ms | at most 0.5x Playwright MCP `browser_snapshot` |
| `snapshot` (20,000 node stress page) | 150 / 300 ms | at most 0.7x Playwright MCP |
| `click` (no navigation) | 8 / 20 ms | at most 0.5x Playwright MCP |
| `fill` (20 chars) | 10 / 25 ms | at most 0.5x Playwright MCP |
| `screenshot` viewport JPEG | 40 / 80 ms | at most agent-browser |
| `screenshot` viewport PNG | 70 / 120 ms | n/a |
| CLI transport overhead over `mcp_stdio` | 5 ms | n/a |
| `first_command_cold` (app already running) | 100 ms | at most 0.2x Playwright MCP (which launches a browser) |
| `par.scaling_efficiency` at N=8 on 8+ cores | at least 0.75 | better than Playwright N-contexts |
| `par.scaling_efficiency` at N=16 | at least 0.6 | n/a |
| `par.user_disturbance` visible tab frame p95 with 8 agents | at most 1.1x no-agent baseline, zero focus steals | n/a |
| `par.bg_liveness` rAF rate in agent tabs | at least 30 Hz when the agent needs rendering | n/a |
| `snap.tokens.o200k` | at most 0.6x Playwright MCP, at most agent-browser at equal coverage | n/a |
| `snap.coverage` | at least 0.99 | n/a |
| Tool definitions tokens | at most 0.5x Playwright MCP `tools/list` | n/a |
| Mini-arena `task.success_rate` (reference agent) | at least Playwright MCP's, at least 85% absolute | n/a |
| Mini-arena `task.time_median` | at most 0.8x Playwright MCP | n/a |
| Mini-arena tokens per task | at most 0.7x Playwright MCP | n/a |

## 15. Internal hot paths (criterion and iai-callgrind)

Benches live next to the code (`crates/<crate>/benches/`). Each has a criterion version (local and nightly, wall clock) and an `iai-callgrind` version (per-PR gate, instruction counts).

| Bench | Input | Target |
|---|---|---|
| `model::state` serialize and deserialize | `State` with 5 spaces, 500 tabs, 20 folders, 1,000 archived tabs | deserialize under 2 ms, serialize under 2 ms |
| `model::state` tree ops | `open_tab`, `close_tab`, `insert`, `take`, `locate`, `find_tab` on 500 tabs | each under 5 µs |
| Command bar fuzzy search | 10,000 history entries, 500 tabs, 200 bookmarks, 1 to 12 character queries | under 2 ms per keystroke |
| Session save (atomic write path, excluding fsync) | 500 tabs | under 3 ms |
| Sleep and archive policy sweep | 500 tabs with mixed timestamps | under 200 µs |
| MCP JSON-RPC decode, dispatch, encode | typical `snapshot` response of 30 KB | under 100 µs excluding engine time |
| Snapshot post-processing in Rust (ref assignment, pruning, text rendering) | raw trees from 10 corpus pages | under 3 ms for the median page |
| Snapshot script in page (JS) | 10 corpus pages, measured with `performance.now()` in each engine | under 15 ms for the median page |
| Screenshot encode | 2560x1600 RGBA to JPEG q80 and to PNG (fast compression) | JPEG under 25 ms, PNG under 60 ms |
| Thumbnail encode for sleeping tabs | 2560x1600 to 320x200 WebP or JPEG | under 5 ms |
| Vault lookup and fill payload build | 1,000 entries | under 1 ms (excluding OS keychain prompt) |
| URL parsing and boosts matching | 10,000 URLs against 100 boosts | under 1 µs per URL |

Rule: any new hot path added to the agent command path or the startup path must ship with a criterion and an iai bench in the same PR.

## 16. Competitor matrix

| Browser | macOS | Windows | Linux | How launched | Metrics collected |
|---|---|---|---|---|---|
| Ours | yes | yes | yes | direct exec with bench flags, and `open -a` | all |
| Safari | yes | n/a | n/a | `open -a Safari`, `safaridriver` for engine suites | startup, idle, memory, energy, page load, engine, tab switch (visual) |
| Chrome | yes | yes | yes | direct exec with fresh `--user-data-dir`, `chromedriver` | same as Safari |
| Edge | yes | yes | yes | direct exec, `msedgedriver` | same, primary same-engine reference on Windows |
| Firefox | yes | yes | yes | `-profile <tmp> -no-remote`, `geckodriver` | same |
| Arc | if installed | if installed | n/a | `open -a Arc`, AppleScript for tabs | startup, idle, memory, energy, page load via beacon |
| Orion | if installed | n/a | n/a | `open -a Orion` | startup, idle, memory, energy, page load via beacon, engine (WebKit reference) |
| GNOME Web (Epiphany) | n/a | n/a | yes | direct exec, fresh profile | same-engine reference on Linux |
| Playwright Chromium headless | yes | yes | yes | `@playwright/mcp --headless` and Playwright library | memory, CPU, agent suites |
| Playwright Chromium headed | yes | yes | yes | `@playwright/mcp` | memory, CPU, agent suites, energy |
| agent-browser CLI | yes | yes | yes | pinned version via npm | memory, CPU, agent suites |
| Chrome DevTools MCP | yes | yes | yes | pinned version | agent latency reference |

The harness skips competitors that are not installed and records them as "absent", so the same suite runs on any developer machine. Developers can run `cargo run -p bench --release -- quick` locally for a 5 minute ours-only smoke run, without sudo.

## 17. Build order

1. Week 1: `bench-probe` process attribution and memory on all three OSes, with the three-way macOS attribution check. Size suite and per-PR size gate. Bench milestone log in the app.
2. Week 2: startup with hyperfine, idle CPU and wakeups, `bench-report` JSON and markdown, `bench-data` branch and trend action. First nightly on `mac-ref`.
3. Week 3: corpus recording with WPR, collector and beacon, page load suite, competitor launchers. `iai-callgrind` and criterion benches for the model crate.
4. Week 4: agent latency (ours, Playwright MCP, agent-browser), snapshot tokens and coverage gate, parallel throughput with user-disturbance probe.
5. Week 5: tab sleeping suite, tab switch, energy on macOS and Linux, A/A calibration and noise-aware thresholds, automatic bisect.
6. Week 6 onward: mini-arena tasks and reference agent, MiniWoB++ nightly, WebArena weekly, visual validation, release report on the site.

## 18. Risks and open questions

- WKWebView background throttling: hidden or occluded webviews may suspend rendering and throttle timers. Agent screenshots and layout-based actions in background tabs depend on our hosting strategy. `par.bg_liveness` must exist before we promise "agents work in the background without disturbing you".
- Private APIs in bench mode (`_webProcessIdentifier`, `responsibility_get_pid_responsible_for_pid`) can change between macOS releases; the process-set diff is the fallback and the three-way check flags breakage immediately.
- WebKit's process cache and prewarmed process may keep memory after tab sleep. If `sleep.reclaim_ratio` stays low, we may need to tune or disable caching for sleeping tabs; the benchmark will tell us.
- Linux numbers depend heavily on WebKitGTK version, GPU driver and compositor; we test one pinned distro and report others as community data.
- Windows WebView2 is Evergreen and auto-updates; the environment-change detection in 13.5 is essential there.
- Speedometer and similar suites can look worse in an embedded webview because of per-app settings; any gap versus the same-engine browser is treated as a bug to investigate, not accepted.
- Model nondeterminism in task suites: even at temperature 0, outputs vary. We gate only on non-overlapping Wilson intervals with a minimum 5 point drop, and report rather than gate the real agent CLIs.
- Fairness disputes: competitor configurations (Memory Saver on or off, Arc's boosts, Safari's privacy features) are documented in the report, and default settings are always the primary comparison.
