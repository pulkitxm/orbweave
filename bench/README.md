# Benchmarks

The harness is the `orbweave-bench` crate in `crates/bench`. It follows `docs/research/benchmarking-plan.md` and runs on macOS for now.

```sh
cargo build --release -p orbweave
cargo run -p orbweave-bench --release -- preflight
cargo run -p orbweave-bench --release -- size
cargo run -p orbweave-bench --release -- startup --runs 10 --warmup 2
cargo run -p orbweave-bench --release -- idle --runs 3 --duration 60
cargo run -p orbweave-bench --release -- memory --runs 3 --tabs 1,10,30
cargo run -p orbweave-bench --release -- sleep --runs 3 --tabs 20 --sleep-after 30
cargo run -p orbweave-bench --release -- agent --runs 30
cargo run -p orbweave-bench --release -- report bench/results/<date>-<machine>
```

Every suite writes `bench/results/<date>-<machine>/<suite>.json` in the `bench-result/v1` format: machine (model, chip, cores, RAM, OS), preflight, raw samples, the load and CPU idle at each sample, and a summary with median, p95, MAD and a bootstrap 95% interval for the median.

- `corpus/` holds the synthetic pages served on 127.0.0.1 by the harness. They load nothing from other hosts and post a beacon to the harness on load and first paint.
- orbweave runs in hidden test mode with bench mode on (`ORBWEAVE_BENCH_LOG`) and a fresh data directory per launch. Chrome runs through `open -g -n` with a fresh temporary `--user-data-dir` and `--no-first-run --no-default-browser-check --disable-sync`. Safari is never launched.
- The preflight only warns on a shared machine. `--strict` refuses to run unless the load, CPU idle, power, thermal and other-browser checks pass, as a reference machine requires.
