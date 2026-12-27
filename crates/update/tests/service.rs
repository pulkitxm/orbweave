mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use common::{FakeNetwork, FakeTransport, FixedRandom, Served, SharedClock, artifact_bytes, temp_dir, test_keys, vector};
use orbweave_update::Running;
use orbweave_update::apply::preflight::Preflight;
use orbweave_update::apply::{self, Counted, EarlyGuard, Ledger};
#[cfg(debug_assertions)]
use orbweave_update::disk::leave_room;
use orbweave_update::manifest::{Channel, Kind, Target};
use orbweave_update::policy::CheckKind;
use orbweave_update::service::{Call, Config, Core, HandOver, Host, Status, Updater};
use orbweave_update::source::Install;
use orbweave_update::state::{BlockedReason, ErrorInfo, Phase, Store};
use orbweave_update::time::Timestamp;

const BASE: &str = "https://orbweave.pulkit.page/api/v1/update/";
const ARTIFACT: &str = "https://github.com/pulkitxm/orbweave/releases/download/v0.4.2/orbweave-0.4.2-linux-x64.bin";

struct World {
    dir: PathBuf,
    installed: PathBuf,
    transport: Arc<FakeTransport>,
    clock: Arc<Mutex<i64>>,
    starts: Preflight,
    hand_over: HandOver,
}

impl World {
    fn new(name: &str) -> World {
        let dir = temp_dir(name);
        let installed = dir.join("bin").join("orbweave");
        std::fs::create_dir_all(installed.parent().unwrap()).unwrap();
        std::fs::write(&installed, b"build 41").unwrap();
        let world = World {
            dir,
            installed,
            transport: Arc::new(FakeTransport::default()),
            clock: Arc::new(Mutex::new(Timestamp::parse("2026-12-24T12:00:00Z").unwrap().ms())),
            starts: |_, _, _| Ok(()),
            hand_over: |_, _| Ok(None),
        };
        world.manifest(Channel::Stable, "valid.json", "\"s1\"");
        world.transport.serve(ARTIFACT, Served::ok(artifact_bytes(42, "linux-x64", "bin")));
        world
    }

    fn manifest(&self, channel: Channel, file: &str, etag: &str) {
        let url = format!("{BASE}manifest/{}.json", channel.as_str());
        self.transport.serve(&url, Served::ok(vector(file)).with("ETag", etag));
    }

    fn store(&self) -> Store {
        Store::new(self.dir.join("state"))
    }

    fn ledger(&self) -> Ledger {
        Ledger::new(&self.installed)
    }

    fn install(&self, self_update: bool) -> Install {
        Install {
            source: if self_update { "direct".into() } else { "apt".into() },
            self_update,
            command: if self_update { None } else { Some("sudo apt install --only-upgrade orbweave".into()) },
            reason: if self_update { None } else { Some(BlockedReason::Managed) },
            layout: Some(Kind::Bin),
            installed_path: Some(self.installed.clone()),
            receipt_channel: None,
        }
    }

    fn core_with(&self, install: Install, bucket: u64, metered: Option<bool>) -> Core {
        let running = Running {
            version: "0.4.1".into(),
            build: 41,
            channel: Channel::Stable,
            target: Target::LinuxX64,
            install_source: Some(install.source.clone()),
            built_at: Timestamp::parse("2026-12-01T00:00:00Z"),
        };
        let config = Config {
            store: self.store(),
            base_url: BASE.into(),
            keys: test_keys(),
            running,
            install,
            os_version: None,
            starts: self.starts,
            hand_over: self.hand_over,
            relaunch_args: Vec::new(),
        };
        Core::new(
            config,
            self.transport.clone(),
            Box::new(SharedClock(self.clock.clone())),
            Box::new(FixedRandom(bucket)),
            Box::new(FakeNetwork(metered)),
        )
    }

    fn core(&self) -> Core {
        self.core_with(self.install(true), 10, Some(false))
    }

    fn advance(&self, ms: i64) {
        *self.clock.lock().unwrap() += ms;
    }

    fn download(&self, core: &mut Core) -> Status {
        let job = core.begin_download().unwrap();
        let result = job.run(&*self.transport, &mut |_, _| {}, &AtomicBool::new(false));
        core.finish_download(result)
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn read(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap()
}

#[test]
fn check_download_stage_apply_and_roll_back() {
    let world = World::new("flow");
    let mut core = world.core();
    let status = core.status();
    assert_eq!(status.state, Phase::Idle);
    assert_eq!(status.current.build, 41);
    assert!(status.next_check_at.is_some());

    let status = core.check(CheckKind::Manual);
    assert_eq!(status.state, Phase::Available, "{:?}", status.error);
    let offer = status.available.clone().unwrap();
    assert_eq!((offer.build, offer.version.as_str()), (42, "0.4.2"));
    assert_eq!(status.blocked_reason, None);
    assert!(core.wants_download());
    assert_eq!(core.persisted.memory(Channel::Stable).highest_build, 42);
    assert_eq!(core.persisted.failures, 0);

    let status = world.download(&mut core);
    assert_eq!(status.state, Phase::Ready, "{:?}", status.error);
    assert!(status.ready_since.is_some());
    let staged = core.persisted.staged.clone().unwrap();
    assert_eq!(staged.path, world.installed.with_file_name(".orbweave.new"));

    let applied = core.apply(false, false, true).unwrap();
    assert!(applied.applying && applied.relaunched);
    assert_eq!(applied.to_version, "0.4.2");
    assert_eq!(read(&world.installed), artifact_bytes(42, "linux-x64", "bin"));
    assert_eq!(read(&world.installed.with_file_name(".orbweave.previous")), b"build 41");
    assert!(apply::read_transaction(&world.ledger()).is_some());
    assert_eq!(core.persisted.staged, None);

    let rolled = core.rollback(false).unwrap();
    assert_eq!(rolled.to_version, "0.4.1");
    assert_eq!(read(&world.installed), b"build 41");
    assert_eq!(core.persisted.blocked_builds, vec![42]);
    assert!(apply::read_transaction(&world.ledger()).is_none());
    let mut restored = world.core();
    restored.note_rolled_back();
    assert_eq!(
        restored.status().error.unwrap().message,
        "orbweave went back from version 0.4.2 to 0.4.1, as you asked. It will not install 0.4.2 again."
    );
}

#[test]
fn a_channel_with_nothing_published_is_up_to_date() {
    let world = World::new("no-release");
    let url = format!("{BASE}manifest/stable.json");
    let body = br#"{"error":{"code":"no_release","message":"No release has been published on the stable channel yet.","param":"channel"}}"#;
    world.transport.serve(&url, Served { status: 503, body: body.to_vec(), headers: vec![("Retry-After".into(), "3600".into())] });
    let mut core = world.core();
    let status = core.check(CheckKind::Manual);
    assert_eq!(status.state, Phase::UpToDate, "{:?}", status.error);
    assert_eq!(status.error, None);
    assert_eq!(status.available, None);
    assert_eq!(core.persisted.failures, 0);
    world
        .transport
        .serve(&url, Served { status: 503, body: br#"{"error":{"code":"manifest_unavailable"}}"#.to_vec(), headers: Vec::new() });
    let status = core.check(CheckKind::Manual);
    assert_eq!(status.state, Phase::Error);
    assert_eq!(status.error.map(|error| error.code), Some("http_status".to_string()));
}

#[test]
fn a_not_modified_answer_reuses_the_stored_envelope() {
    let world = World::new("etag");
    let mut core = world.core();
    core.check(CheckKind::Manual);
    let status = core.check(CheckKind::Manual);
    assert_eq!(status.state, Phase::Available);
    assert_eq!(world.transport.last_request().unwrap().if_none_match.as_deref(), Some("\"s1\""));
    assert!(world.store().load_envelope(Channel::Stable).is_some());
}

#[test]
fn a_rejected_manifest_never_updates_stored_values() {
    let world = World::new("replay");
    let mut core = world.core();
    core.check(CheckKind::Manual);
    let before = core.persisted.memory(Channel::Stable);
    for (file, code) in
        [("older-issue.json", "replayed_manifest"), ("older-build.json", "rollback_rejected"), ("beta.json", "channel_mismatch")]
    {
        world.manifest(Channel::Stable, file, file);
        let status = core.check(CheckKind::Manual);
        assert_eq!(status.state, Phase::Error, "{file}");
        assert_eq!(status.error.as_ref().unwrap().code, code, "{file}");
        assert_eq!(core.persisted.memory(Channel::Stable), before, "{file}");
    }
    world.manifest(Channel::Stable, "newer.json", "\"s2\"");
    let status = core.check(CheckKind::Manual);
    assert_eq!(status.available.unwrap().build, 44);
    assert_eq!(core.persisted.memory(Channel::Stable).highest_build, 44);
}

#[test]
fn bad_signatures_back_off() {
    let world = World::new("sig");
    let mut core = world.core();
    world.manifest(Channel::Stable, "tampered.json", "\"t\"");
    let status = core.check(CheckKind::Background);
    assert_eq!(status.state, Phase::Error);
    let error = status.error.unwrap();
    assert_eq!(error.code, "bad_signature");
    assert!(error.retry_at.is_some());
    assert_eq!(core.persisted.failures, 1);
    let now = core.now_ms();
    let next = core.next_check_ms().unwrap();
    assert!(next - now >= 13 * 60 * 1000 && next - now <= 17 * 60 * 1000, "{}", next - now);
    world.manifest(Channel::Stable, "expired.json", "\"e\"");
    assert_eq!(core.check(CheckKind::Manual).error.unwrap().code, "expired_manifest");
    assert_eq!(core.persisted.failures, 2);
    world.manifest(Channel::Stable, "valid.json", "\"s1\"");
    core.check(CheckKind::Manual);
    assert_eq!(core.persisted.failures, 0);
}

#[test]
fn retry_after_pushes_the_next_check_out() {
    let world = World::new("retry");
    let mut core = world.core();
    let url = format!("{BASE}manifest/stable.json");
    world.transport.serve(&url, Served { status: 429, body: Vec::new(), headers: vec![("Retry-After".into(), "7200".into())] });
    let status = core.check(CheckKind::Background);
    assert_eq!(status.error.unwrap().code, "rate_limited");
    assert!(core.next_check_ms().unwrap() >= core.now_ms() + 7_200_000);
}

#[test]
fn rollout_halts_and_buckets() {
    let world = World::new("rollout");
    world.manifest(Channel::Stable, "halted.json", "\"h\"");
    let mut core = world.core();
    assert_eq!(core.check(CheckKind::Manual).state, Phase::UpToDate);

    let world = World::new("bucket");
    world.manifest(Channel::Stable, "partial.json", "\"p\"");
    let mut core = world.core_with(world.install(true), 99, Some(false));
    assert_eq!(core.persisted.bucket, Some(99));
    assert_eq!(core.check(CheckKind::Background).state, Phase::UpToDate);
    assert_eq!(core.check(CheckKind::Manual).state, Phase::Available);

    let world = World::new("critical");
    world.manifest(Channel::Stable, "critical.json", "\"c\"");
    let mut core = world.core_with(world.install(true), 99, Some(false));
    let status = core.check(CheckKind::Background);
    assert!(status.available.unwrap().critical);
}

#[test]
fn metered_and_managed_installs_are_blocked() {
    let world = World::new("metered");
    let mut core = world.core_with(world.install(true), 10, Some(true));
    let status = core.check(CheckKind::Background);
    assert_eq!(status.state, Phase::Available);
    assert_eq!(status.blocked_reason, Some(BlockedReason::Metered));
    assert!(!core.wants_download());
    assert_eq!(core.check(CheckKind::Manual).blocked_reason, None);

    let world = World::new("managed");
    let mut core = world.core_with(world.install(false), 10, Some(false));
    let status = core.check(CheckKind::Manual);
    assert_eq!(status.blocked_reason, Some(BlockedReason::Managed));
    assert_eq!(status.install.command.as_deref(), Some("sudo apt install --only-upgrade orbweave"));
    assert_eq!(core.begin_download().unwrap_err().code, "managed");
    assert_eq!(core.apply(true, false, false).unwrap_err().code, "managed");
}

#[test]
fn unsupported_os_and_missing_artifacts() {
    let world = World::new("minos");
    world.manifest(Channel::Stable, "no-artifacts.json", "\"n\"");
    let mut core = world.core();
    let status = core.check(CheckKind::Manual);
    assert_eq!(status.state, Phase::Error);
    assert_eq!(status.error.unwrap().code, "no_artifact");
}

#[test]
fn busy_agents_block_apply_unless_forced() {
    let world = World::new("busy");
    let mut core = world.core();
    assert_eq!(core.apply(false, false, true).unwrap_err().code, "apply_failed");
    core.check(CheckKind::Manual);
    world.download(&mut core);
    assert_eq!(core.apply(false, true, false).unwrap_err().code, "busy");
    assert_eq!(core.status().state, Phase::Ready);
    assert!(core.apply(true, true, false).unwrap().applying);
}

#[test]
fn settings_change_the_channel_and_schedule() {
    let world = World::new("settings");
    let mut core = world.core();
    core.check(CheckKind::Manual);
    let settings = core.set_settings(Some(Channel::Beta), None);
    assert_eq!(settings.channel, Channel::Beta);
    assert!(core.due());
    assert_eq!(core.status().available, None);
    world.manifest(Channel::Beta, "beta.json", "\"b\"");
    let status = core.check(CheckKind::Manual);
    assert_eq!(status.channel, Channel::Beta);
    assert_eq!(status.available.unwrap().version, "0.4.2-beta.1");
    let settings = core.set_settings(None, Some(false));
    assert!(!settings.automatic);
    assert_eq!(core.next_check_ms(), None);
    assert_eq!(core.status().blocked_reason, Some(BlockedReason::AutomaticOff));
    assert!(!core.wants_download());
    let reloaded = world.core();
    assert_eq!(reloaded.settings(), settings);
}

#[test]
fn the_background_check_runs_when_due() {
    let world = World::new("tick");
    let mut core = world.core();
    assert!(!core.due());
    assert!(!core.background_check());
    world.advance(121_000);
    assert!(core.due());
    assert!(core.background_check());
    assert_eq!(core.status().state, Phase::Available);
    let next = core.next_check_ms().unwrap() - core.now_ms();
    assert!((16_200_000..=19_800_000).contains(&next), "{next}");
}

#[test]
fn a_stale_staged_build_is_dropped_at_start() {
    let world = World::new("stale");
    let mut core = world.core();
    core.check(CheckKind::Manual);
    world.download(&mut core);
    drop(core);
    let core = world.core();
    assert_eq!(core.status().state, Phase::Ready);
    std::fs::remove_file(world.installed.with_file_name(".orbweave.new")).unwrap();
    let core = world.core();
    assert_eq!(core.status().state, Phase::Idle);
    assert_eq!(core.persisted.staged, None);
}

#[derive(Default)]
struct RecordingHost {
    busy: bool,
    seen: Mutex<Vec<Status>>,
}

impl Host for RecordingHost {
    fn agents_busy(&self, caller: Option<&str>) -> bool {
        self.busy && caller != Some("me")
    }

    fn emit(&self, status: &Status) {
        self.seen.lock().unwrap().push(status.clone());
    }
}

#[test]
fn the_updater_thread_answers_commands() {
    let world = World::new("thread");
    let host = Arc::new(RecordingHost { busy: true, ..Default::default() });
    let updater = Updater::start(world.core(), host.clone());
    let status = updater.call(Call::Status).unwrap();
    assert_eq!(status["state"], "idle");
    assert_eq!(status["install"]["source"], "direct");
    let checked = updater.call(Call::Check).unwrap();
    assert_eq!(checked["available"]["build"], 42);
    let ready = updater.call(Call::Download { wait: true }).unwrap();
    assert_eq!(ready["state"], "ready", "{ready}");
    let again = updater.call(Call::Download { wait: true }).unwrap();
    assert_eq!(again["state"], "ready", "{again}");
    let refused = updater.call(Call::Apply { force: false, relaunch: false, caller: Some("other".into()) }).unwrap_err();
    assert!(refused.contains("agent tasks"), "{refused}");
    let settings = updater.call(Call::SettingsSet { channel: None, automatic: Some(false) }).unwrap();
    assert_eq!(settings, serde_json::json!({"channel": "stable", "automatic": false}));
    assert_eq!(updater.call(Call::SettingsGet).unwrap()["automatic"], false);
    let applied = updater.call(Call::Apply { force: false, relaunch: false, caller: Some("me".into()) }).unwrap();
    assert_eq!(applied["applying"], true);
    updater.shutdown();
    let seen = host.seen.lock().unwrap();
    assert!(seen.iter().any(|s| s.state == Phase::Downloading));
    assert!(seen.iter().any(|s| s.state == Phase::Ready));
}

#[test]
fn a_download_request_after_the_automatic_download_finished_reports_ready() {
    let world = World::new("download-after-ready");
    let host = Arc::new(RecordingHost::default());
    let updater = Updater::start(world.core(), host);
    updater.call(Call::Check).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while updater.call(Call::Status).unwrap()["state"] != "ready" {
        assert!(std::time::Instant::now() < deadline, "the automatic download never finished");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let again = updater.call(Call::Download { wait: true }).unwrap();
    assert_eq!(again["state"], "ready", "{again}");
    let quick = updater.call(Call::Download { wait: false }).unwrap();
    assert_eq!(quick["state"], "ready", "{quick}");
    updater.shutdown();
}

#[test]
fn a_release_above_the_os_minimum_is_offered_but_not_downloaded() {
    let world = World::new("os");
    world.manifest(Channel::Stable, "min-os.json", "\"o\"");
    let mut core = world.core();
    core.config.os_version = Some("6.8".into());
    let status = core.check(CheckKind::Manual);
    assert_eq!(status.state, Phase::Available, "{:?}", status.error);
    assert_eq!(status.blocked_reason, Some(BlockedReason::UnsupportedOs));
    assert!(!core.wants_download());
    assert_eq!(core.begin_download().unwrap_err().code, "no_artifact");
}

#[test]
fn a_required_build_is_flagged() {
    let world = World::new("required");
    world.manifest(Channel::Stable, "required.json", "\"r\"");
    let mut core = world.core_with(world.install(true), 99, Some(false));
    let offer = core.check(CheckKind::Background).available.unwrap();
    assert!(offer.required && !offer.critical);
}

#[test]
fn a_staged_build_changed_after_verification_is_never_applied() {
    let world = World::new("tamper");
    let mut core = world.core();
    core.check(CheckKind::Manual);
    assert_eq!(world.download(&mut core).state, Phase::Ready);
    let previous = world.installed.with_file_name(".orbweave.previous");
    std::fs::write(&previous, b"rollback copy").unwrap();
    std::fs::write(world.installed.with_file_name(".orbweave.new"), b"swapped in later").unwrap();
    let error = core.apply(false, false, true).unwrap_err();
    assert_eq!(error.code, "hash_mismatch");
    assert_eq!(read(&world.installed), b"build 41");
    assert_eq!(read(&previous), b"rollback copy");
    assert!(apply::read_transaction(&world.ledger()).is_none());
    assert_eq!(core.persisted.staged, None);
    assert_eq!(core.status().state, Phase::Error);
    assert_eq!(world.store().load().staged, None);
}

#[test]
fn a_ready_build_whose_slot_vanished_is_dropped_when_the_next_download_fails() {
    let world = World::new("vanished");
    let mut core = world.core();
    core.check(CheckKind::Manual);
    world.download(&mut core);
    std::fs::remove_file(world.installed.with_file_name(".orbweave.new")).unwrap();
    world.manifest(Channel::Stable, "newer.json", "\"s2\"");
    world.transport.serve(
        "https://github.com/pulkitxm/orbweave/releases/download/v0.4.4/orbweave-0.4.4-linux-x64.bin",
        Served::ok(b"not the signed bytes".to_vec()),
    );
    assert_eq!(core.check(CheckKind::Manual).available.unwrap().build, 44);
    let status = world.download(&mut core);
    assert_eq!(status.error.unwrap().code, "size_mismatch");
    assert_eq!(status.ready_since, None);
    assert_eq!(core.persisted.staged, None);
    assert_eq!(core.apply(true, false, false).unwrap_err().code, "apply_failed");
}

fn ready(world: &World) -> Core {
    let mut core = world.core();
    core.check(CheckKind::Manual);
    assert_eq!(world.download(&mut core).state, Phase::Ready);
    core
}

fn refuses(_: Kind, _: &Path, _: &[String]) -> Result<(), ErrorInfo> {
    Err(ErrorInfo::new("wont_start", "missing library"))
}

#[test]
fn a_build_that_cannot_run_here_is_never_installed_and_never_tried_again() {
    let mut world = World::new("cannot-run");
    world.starts = refuses;
    let mut core = world.core();
    core.check(CheckKind::Manual);
    let status = world.download(&mut core);
    assert_eq!(status.state, Phase::Error);
    assert_eq!(status.error.unwrap().code, "wont_start");
    assert!(!world.installed.with_file_name(".orbweave.new").exists());
    assert_eq!(read(&world.installed), b"build 41");
    assert_eq!(core.check(CheckKind::Background).state, Phase::UpToDate);
    assert_eq!(world.core().check(CheckKind::Manual).state, Phase::UpToDate);
    world.manifest(Channel::Stable, "newer.json", "\"s2\"");
    assert_eq!(core.check(CheckKind::Manual).available.unwrap().build, 44);
}

#[test]
fn a_build_that_stopped_working_since_the_download_is_not_swapped_in() {
    let world = World::new("stopped");
    let mut core = ready(&world);
    core.config.starts = refuses;
    assert_eq!(core.apply(false, false, true).unwrap_err().code, "wont_start");
    assert_eq!(read(&world.installed), b"build 41");
    assert!(apply::read_transaction(&world.ledger()).is_none());
    assert_eq!(core.persisted.blocked_builds, vec![42]);
}

#[test]
fn a_new_build_that_cannot_be_started_is_undone_before_the_old_one_quits() {
    let world = World::new("undone");
    let mut core = ready(&world);
    core.config.hand_over = |_, _| Err(ErrorInfo::new("apply_failed", "the old build does not start"));
    let error = core.apply(false, false, true).unwrap_err();
    assert_eq!(error.code, "apply_failed");
    assert_eq!(read(&world.installed), b"build 41");
    assert!(apply::read_transaction(&world.ledger()).is_none());
    assert_eq!(core.persisted.blocked_builds, vec![42]);
    assert_ne!(core.status().state, Phase::Ready);
}

#[test]
fn a_ready_build_waits_for_the_next_start_of_the_old_one() {
    let world = World::new("next-start");
    let mut core = ready(&world);
    core.set_settings(None, Some(false));
    let mut next = world.core();
    assert_eq!(next.apply_at_start(false).unwrap(), None);
    assert_eq!(read(&world.installed), b"build 41");
    next.set_settings(None, Some(true));
    let mut next = world.core();
    assert!(next.apply_at_start(false).unwrap().unwrap().relaunched);
    assert_eq!(read(&world.installed), artifact_bytes(42, "linux-x64", "bin"));
    assert_eq!(next.apply_at_start(false).unwrap(), None);
    assert!(matches!(apply::early_guard(&world.ledger(), 42), EarlyGuard::Watch(_)));
}

#[test]
fn closing_without_a_relaunch_installs_nothing_until_the_next_start() {
    let world = World::new("no-relaunch");
    let mut core = ready(&world);
    core.set_settings(None, Some(false));
    let applied = core.apply(false, false, false).unwrap();
    assert!(applied.applying && !applied.relaunched);
    assert_eq!(read(&world.installed), b"build 41");
    assert!(apply::read_transaction(&world.ledger()).is_none());
    assert!(world.core().apply_at_start(false).unwrap().unwrap().relaunched);
    assert_eq!(read(&world.installed), artifact_bytes(42, "linux-x64", "bin"));
}

#[test]
fn the_old_build_is_handed_the_words_and_the_process_to_wait_for() {
    let world = World::new("handed");
    let mut core = ready(&world);
    core.config.relaunch_args = vec!["--instance".into(), "work".into()];
    core.config.hand_over = |transaction, watch| {
        assert_eq!(read(&transaction.previous_path), b"build 41");
        assert_eq!(watch.installed, transaction.installed_path);
        assert_eq!(watch.after_pid, Some(std::process::id()));
        assert_eq!(watch.words, ["--instance", "work"]);
        assert!(!watch.attached);
        Ok(None)
    };
    core.apply(false, false, true).unwrap();
}

#[cfg(debug_assertions)]
fn beside_the_browser(world: &World) -> Vec<String> {
    let entries = std::fs::read_dir(world.installed.parent().unwrap()).unwrap();
    let mut names: Vec<String> = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

#[cfg(debug_assertions)]
#[test]
fn a_disk_that_fills_up_while_staging_keeps_the_browser_and_the_download() {
    let world = World::new("full-staging");
    let mut core = world.core();
    core.check(CheckKind::Manual);
    for room in 0.. {
        let job = core.begin_download().unwrap();
        let path = job.run(&*world.transport, &mut |_, _| {}, &AtomicBool::new(false)).unwrap();
        leave_room(Some(room));
        let status = core.finish_download(Ok(path.clone()));
        leave_room(None);
        assert_eq!(read(&world.installed), b"build 41");
        if status.state == Phase::Ready {
            assert_eq!(room, artifact_bytes(42, "linux-x64", "bin").len());
            break;
        }
        assert_eq!(status.error.unwrap().code, "disk_full", "room for {room} bytes");
        assert_eq!(beside_the_browser(&world), [".orbweave.lock", "orbweave"]);
        assert!(path.exists());
    }
    assert_eq!(world.transport.count(), 2);
    assert!(core.apply(false, false, true).unwrap().applying);
}

#[cfg(debug_assertions)]
#[test]
fn a_disk_that_fills_up_during_the_swap_leaves_a_whole_browser_and_the_update_ready() {
    let world = World::new("full-swap");
    let mut core = ready(&world);
    let mut failures = 0;
    for room in (0..).step_by(3) {
        leave_room(Some(room));
        let applied = core.apply(false, false, true);
        leave_room(None);
        let Err(error) = applied else { break };
        failures += 1;
        assert_eq!(error.code, "disk_full", "room for {room} bytes");
        assert_eq!(read(&world.installed), b"build 41");
        assert_eq!(beside_the_browser(&world), [".orbweave.lock", ".orbweave.new", "orbweave"], "room for {room} bytes");
    }
    assert!(failures > 100, "{failures}");
    assert_eq!(read(&world.installed), artifact_bytes(42, "linux-x64", "bin"));
    assert_eq!(read(&world.installed.with_file_name(".orbweave.previous")), b"build 41");
    assert!(matches!(apply::count_start(&world.ledger()), Counted::Start(_)));
}

#[cfg(debug_assertions)]
#[test]
fn going_back_to_the_old_version_needs_no_free_space() {
    let world = World::new("full-rollback");
    let mut core = ready(&world);
    core.apply(false, false, true).unwrap();
    for _ in 0..2 {
        assert!(matches!(apply::count_start(&world.ledger()), Counted::Start(_)));
    }
    leave_room(Some(0));
    assert!(matches!(apply::count_start(&world.ledger()), Counted::RolledBack(failed) if failed.to_build == 42));
    assert_eq!(read(&world.installed), b"build 41");
    assert_eq!(apply::early_guard(&world.ledger(), 41), EarlyGuard::Continue);
    assert_eq!(apply::failed_builds(&world.ledger(), 41), [42]);
    leave_room(None);
    assert_eq!(apply::early_guard(&world.ledger(), 41), EarlyGuard::Continue);
    assert_eq!(apply::failed_builds(&world.ledger(), 41), [42]);
    assert!(apply::read_transaction(&world.ledger()).is_none());
}

#[test]
fn two_browsers_that_share_one_copy_keep_the_right_previous_build() {
    let world = World::new("shared");
    let mut first = ready(&world);
    let mut second = world.core_with(world.install(true), 10, Some(false));
    second.config.store = Store::new(world.dir.join("other"));
    second.persisted.staged = first.persisted.staged.clone();
    second.machine = orbweave_update::state::Machine::new(first.persisted.staged.clone());
    assert!(first.apply(false, false, true).unwrap().applying);
    assert!(second.apply(false, false, true).unwrap().applying);
    assert_eq!(read(&world.installed), artifact_bytes(42, "linux-x64", "bin"));
    assert_eq!(read(&world.installed.with_file_name(".orbweave.previous")), b"build 41");
    assert!(matches!(apply::count_start(&world.ledger()), Counted::Start(_)));
}

#[test]
fn an_update_waits_for_the_other_browser_that_is_changing_the_copy() {
    let world = World::new("locked");
    let mut core = ready(&world);
    let held = world.ledger().lock(std::time::Duration::ZERO).unwrap();
    let release = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(200));
        drop(held);
    });
    assert!(core.apply(false, false, true).unwrap().applying);
    release.join().unwrap();
}

#[test]
fn a_build_that_failed_in_one_browser_is_not_offered_to_another() {
    let world = World::new("failed-elsewhere");
    let mut other = world.core();
    let mut core = ready(&world);
    core.apply(false, false, true).unwrap();
    for _ in 0..2 {
        assert!(matches!(apply::count_start(&world.ledger()), Counted::Start(_)));
    }
    assert!(matches!(apply::count_start(&world.ledger()), Counted::RolledBack(failed) if failed.to_build == 42));
    assert_eq!(read(&world.installed), b"build 41");
    assert_eq!(other.check(CheckKind::Manual).state, Phase::UpToDate);
    let mut restored = world.core();
    assert_eq!(restored.persisted.blocked_builds, vec![42]);
    restored.note_rolled_back();
    let error = restored.status().error.unwrap();
    assert_eq!(error.code, "rolled_back");
    assert_eq!(
        error.message,
        "Version 0.4.2 did not work on this computer, so orbweave went back to 0.4.1. It will not install 0.4.2 again."
    );
}

#[test]
fn a_failed_download_is_retried_later_and_less_often() {
    let world = World::new("retry-download");
    let mut core = world.core();
    let mut waits = Vec::new();
    for _ in 0..3 {
        core.check(CheckKind::Background);
        world.transport.cut_after(3);
        assert_eq!(world.download(&mut core).error.unwrap().code, "network");
        waits.push(core.next_check_ms().unwrap() - core.now_ms());
    }
    assert!(waits[0] < waits[1] && waits[1] < waits[2], "{waits:?}");
    core.check(CheckKind::Background);
    assert_eq!(world.download(&mut core).state, Phase::Ready);
    assert_eq!(core.persisted.download_failures, 0);
}

#[test]
fn a_wrong_clock_is_named_and_heals_when_it_is_corrected() {
    let world = World::new("clock");
    let year = 365 * 86_400_000;
    let mut core = world.core();
    world.advance(year);
    let error = core.check(CheckKind::Background).error.unwrap();
    assert_eq!(error.code, "expired_manifest");
    assert!(error.message.contains("date and time"));
    world.advance(-year);
    assert!(core.due());
    assert_eq!(core.check(CheckKind::Background).state, Phase::Available);
    world.advance(-year);
    assert!(core.due());
    assert_eq!(core.check(CheckKind::Manual).state, Phase::Available);
}

#[cfg(unix)]
#[test]
fn a_folder_that_became_read_only_leaves_the_old_build_alone() {
    use std::os::unix::fs::PermissionsExt;
    let world = World::new("read-only");
    let mut core = ready(&world);
    let folder = world.installed.parent().unwrap();
    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o555)).unwrap();
    let writable_anyway = std::fs::write(folder.join("probe"), b"").is_ok();
    let result = core.apply(false, false, true);
    std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o755)).unwrap();
    if !writable_anyway {
        assert_eq!(result.unwrap_err().code, "apply_failed");
        assert_eq!(read(&world.installed), b"build 41");
        assert!(core.status().error.is_some());
        core.apply(false, false, true).unwrap();
    }
    assert_eq!(read(&world.installed), artifact_bytes(42, "linux-x64", "bin"));
}
