# Benchmarks

`crates/bench` measures orbweave next to the other browsers on the same machine: startup, opening a tab, page loads, CPU and memory. It runs on macOS and Linux. It reports only what it measured on the machine it ran on.

## Run it

```sh
cargo build --release -p orbweave
cargo run --release -p orbweave-bench -- preflight
cargo run --release -p orbweave-bench -- all --cold 5
```

`all` with the default counts takes a long time. Run one suite at a time by naming it, or make a quick check with small counts:

```sh
cargo run --release -p orbweave-bench -- load --runs 1 --pages 2 --browsers orbweave,firefox
```

`cargo run --release -p orbweave-bench -- --help` lists every suite and option. The ones that change what is measured:

| Option | Meaning |
|---|---|
| `--runs N` | Repetitions per scenario and browser. |
| `--cold N` | Cold starts per browser. Drops the file cache of the whole machine before each one, so it needs root or passwordless `sudo`. Off by default. |
| `--tabs LIST` | Open tabs in the memory suite, such as `1,10,30`. The sleep and crowd suites use the largest. In busy and soak, sleeping tabs next to the open ones. |
| `--agents LIST` | Agents at work at once in the busy suite, `1,5,10,20` by default. The soak uses the largest. |
| `--think MS` | Pause of an agent between two commands (busy and soak). |
| `--pages N` | How many corpus pages the load and idle suites use, up to 10. |
| `--own-sites` | Open every tab from its own site, `N.localhost` (memory and sleep suites). WebKit keeps ended page processes per site, which tabs on one host hide. |
| `--browsers LIST` | Only these browsers. |
| `--browser-path B=PATH` | Use browser `B` at `PATH`, for one that is not in `PATH` or `/Applications`. |
| `--strict` | Stop unless the preflight passes. |

On Linux the harness needs a desktop session. `dbus-run-session -- xvfb-run -a -s "-screen 0 1920x1080x24"` in front of the command is enough to try it, but Xvfb draws in software, so do not publish those numbers.

For numbers worth keeping: use a real machine on mains power, close everything else, use a release build, keep the default counts or raise them, and pass `--strict`.

## Browsers

The harness looks for orbweave, Chromium, Google Chrome, Firefox, Brave and Epiphany (Linux only). A browser that is missing is skipped, and named with the reason in the output and in the results. So is a run that failed.

Every launch gets a new temporary profile that is deleted afterwards. On Linux the home and XDG directories point into that profile too, so a browser cannot reach a real one. Safari is never started, because it cannot run without the real profile. Snap packages are skipped, because their confinement does not accept a temporary profile.

Browsers take turns in a random order that `--seed` repeats. On Linux they open normal windows on the current display. orbweave runs from a copy in the temporary folder, because macOS asks for permission before an app may read an external disk. On macOS nothing appears on screen: orbweave runs in hidden mode, with its interface and offscreen windows, and the others run headless, which leaves out their own interface and so favors them. Headless Chromium accepts one address when it starts, so the harness opens its other tabs through the debugging port.

## Results

Each run writes `<suite>.json` and a table in `<suite>.md` to `target/bench-results/<time>-<machine>/`, or below `--out DIR`. `bench report DIR` prints the tables again.

The JSON holds every raw sample, the machine (model, CPU, cores, memory, OS, kernel, display), the version of each browser and of WebKit, the commit, the settings, the preflight, and the load of the machine at each sample. The summary of a metric has:

| Field | Meaning |
|---|---|
| `n` | Number of samples. |
| `median`, `min`, `max`, `mean` | Of the samples. |
| `mad` | Median absolute deviation, the spread around the median. Needs 2 samples. |
| `ci95` | 95% interval of the median, from 2000 bootstrap resamples. Needs 2 samples. |
| `p95` | 95th percentile. Needs 20 samples. |

A value that could not be measured is `null` or absent, never zero or a guess, and `not_measured` says why.

## What each number means

### startup

A launch with one small page from the local server. `warm` runs follow discarded launches, so the browser is in the file cache. `cold` runs drop that cache first. Both use a new profile.

| Metric | From spawning the browser until |
|---|---|
| `start.loaded_frame_ns` | two animation frames after the load event of the page. |
| `start.first_paint_ns` | the harness hears that the page painted. |
| `start.content_paint_ns` | first-contentful-paint, as the page reports it. |
| `start.window_created_ns` and similar | a step in the bench log. orbweave only. |

`start.cli_version_ns` is the whole of `orbweave --version`.

### tabs

The browser command is started a second time with a URL, as when another app opens a link, and the running browser shows it in a new tab. The time includes that second process. Epiphany is not measured, because a second launch with its own profile is a second browser. On macOS only orbweave is measured, because a second launch cannot reach a running Firefox or a headless Chromium browser.

| Metric | From spawning the second command until |
|---|---|
| `tab.open_to_request_ns` | the page is requested from the local server. |
| `tab.open_to_load_ns` | the harness hears that the page loaded. |

### load

One tab visits the corpus pages in order.

| Metric | Meaning |
|---|---|
| `load.load_event_ns` | Navigation start to the end of the load event, from the page. |
| `load.content_paint_ns` | Navigation start to first-contentful-paint, from the page. |
| `load.request_to_load_ns` | Page request to load message, on the clock of the harness. The same clock for every browser. |
| `load.load_event_total_ns` | Sum of the load events of one run. |

Browsers round their own page timings, some to a full millisecond.

### idle

| Metric | Meaning |
|---|---|
| `idle.tree.cpu_pct` | CPU time of all processes of the browser while nobody touches it, as a percentage of one core. |
| `idle.main.cpu_pct` | The same for the main process. |
| `cpu.tree.start_and_load_ns` | CPU time used from launch until the idle window starts, by the processes still alive then. |
| `idle.tree.wakeups_per_s` | Times per second the processes woke up. macOS reports the wakeups themselves; Linux counts the voluntary context switches of every thread. |

Linux counts CPU time in steps of 10 ms per process, so keep the window long.

### memory

| Metric | Meaning |
|---|---|
| `mem.tree.memory_bytes` | Memory of all processes of the browser, with the given number of tabs. The number to compare. |
| `mem.main.memory_bytes` | The same for the main process. |
| `mem.network.memory_bytes`, `mem.web.memory_bytes`, `mem.gpu.memory_bytes`, `mem.sandbox.memory_bytes` | The same for each kind of process. |
| `mem.web.each_bytes` | Average of one page process. |
| `mem.tree.rss_bytes` | Resident size summed over the processes. Counts shared memory several times, so never compare with it. |

On Linux memory is PSS from `/proc/<pid>/smaps_rollup`, which splits shared pages between the processes that use them, including other apps. On macOS it is the physical footprint that Activity Monitor shows. The two are not comparable. If one process of a browser cannot be read, there is no number for that run.

orbweave runs with tab sleep off here. The others keep their default settings.

### sleep

orbweave only, because the sleep timers of the others cannot be set or observed from outside.

| Metric | Meaning |
|---|---|
| `sleep.awake_bytes`, `sleep.asleep_bytes` | Memory with every tab awake, and with every hidden tab asleep. |
| `sleep.awake.*`, `sleep.asleep.*` | The same split by kind of process, with every tab awake and with every hidden tab asleep. |
| `sleep.one_tab_bytes` | Memory of a separate launch with the visible tab alone. |
| `sleep.reclaim_ratio` | Share of the cost of the hidden tabs that came back. 1 means all of it. |
| `sleep.left_per_tab_bytes` | What a sleeping tab still costs. |
| `sleep.time_to_reclaim_ns` | First tab asleep to 90% of the drop, sampled about twice a second. |

### crowd

orbweave only. A profile with 300 tabs, all but one asleep, and 50000 visits in the history, against a profile with one tab.

| Metric | Meaning |
|---|---|
| `crowd.chrome_ready_ns` | From spawning the browser until its interface is ready. |
| `crowd.open_tab_cpu_ns` | CPU time of all processes per opened tab, half a second after each load included. |
| `crowd.wakeups_per_s` | Wakeups of all processes over ten seconds at rest, counted as in the idle suite. |

### busy

orbweave only. Agents open a tab, take a snapshot, fill and send a form, click, read, go to another page and close the tab, over and over, a third each through the command line, MCP and HTTP. Next to them a person types in one of two tabs and switches between them. The keys are real ones, sent to the display, so this part needs Linux with X11 (Xvfb will do). Without it the agents work alone. The agents and the harness share the processors with the browser, so compare builds on one machine only.

| Metric | Meaning |
|---|---|
| `command.<name>_ns` | One kind of command, from the call until its answer, as the agent sees it. |
| `command.done_per_s`, `command.errors` | Commands of all agents together, and how many failed. |
| `command.least_to_most_served_ratio` | Commands of the slowest agent for each one of the fastest. 1 is fair. |
| `person.key_to_paint_ns` | From the key event until the frame that shows the letter. |
| `person.switch_to_paint_ns` | From `Ctrl+Tab` until the first frame of the other tab. |
| `person.lost` | Keys and switches that never showed. |
| `loop.longest_hold_ns` | Longest stretch in which the main loop did not look for new events. |
| `loop.over_16_ms_per_s`, `loop.held_pct` | Stretches longer than 16 ms per second, and the share of the time in stretches longer than 2 ms. |
| `busy.start.*`, `busy.peak.*`, `busy.after.*` | Memory, processes, and threads and open files of the main process, before the work, at the highest point and after every agent has left. |

With `--tabs N` the profile also holds N sleeping tabs in a second Space, which shows what grows with the number of tabs.

### rest

orbweave only. CPU time and wakeups of all processes and of the main process with 1, 20 and 100 awake tabs that do nothing, counted as in the idle suite.

### soak

orbweave only, and not part of `all`. The busy work again and again (`--runs` sets how often, 60 by default), with memory, processes, threads and open files after each round. For more than an hour with 20 agents: `soak --agents 20 --duration 25 --settle 10 --runs 105`.

### agent and size

`agent` times orbweave commands as an agent sends them: one CLI process per command, one MCP session, and five flows at once against one after another. `agent.internal.*` is the time inside the browser alone. `size` is the size of the orbweave binary, plus the app bundles on macOS.

## Which processes count

A process belongs to a browser if it descends from the one the harness started. On Linux it also counts if it carries the marker variable that the harness sets, which finds helpers that detach, such as crash handlers. On macOS it also counts if the system holds the browser responsible for it, which finds the WebKit helpers. Services shared by the desktop, such as the portal and D-Bus daemons, are not counted.

## Corpus

`bench/corpus` holds ten generated pages and a small start page, about 400 KB in all, served from `127.0.0.1` by the harness. They load nothing from other hosts. `beacon.js` reports the load and the paints of each page to the harness.

## Bench mode in the browser

`--bench-log <path>` or `ORBWEAVE_BENCH_LOG=<path>` makes the browser append JSON Lines to a file, each with an event `ev` and a time `t_ns` on the monotonic clock of the system: `process_start`, `main_entered`, `bench_config`, `event_loop_ready`, `window_created`, `chrome_ready`, `tab_created`, `nav_committed`, `nav_finished`, `nav_failed`, `tab_slept`, `tab_woken`, `loop_held` with `held_ns` when the main loop was busy for more than 2 ms in one piece (Linux), and `command_received` and `command_replied` with a `seq` for each command.

In bench mode the updater and the backup schedules stay off. `ORBWEAVE_BENCH_TAB_SLEEP_AFTER_S=<seconds>` replaces the tab sleep timeout. `--bench-exit-after <event>` or `ORBWEAVE_BENCH_EXIT_AFTER` exits right after that event. The code is in `crates/orbweave/src/bench.rs`.
