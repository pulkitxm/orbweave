use std::cmp::Ordering;

use serde::{Deserialize, Serialize};

use crate::manifest::{Artifact, Channel, Kind, Os, Payload, Target, compare_dotted, dotted};
use crate::time::{DAY, Timestamp};
use crate::version::Version;

pub const EXPIRY_GRACE_SECS: i64 = DAY;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelMemory {
    #[serde(default)]
    pub etag: Option<String>,
    #[serde(default)]
    pub issued_at: Option<Timestamp>,
    #[serde(default)]
    pub highest_build: u64,
    #[serde(default)]
    pub envelope_sha256: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckKind {
    Background,
    Manual,
}

#[derive(Debug, Clone)]
pub struct Local<'a> {
    pub channel: Channel,
    pub memory: &'a ChannelMemory,
    pub now: Timestamp,
    pub running_build: u64,
    pub running_version: &'a str,
    pub blocked_builds: &'a [u64],
    pub target: Target,
    pub kind: Kind,
    pub os_version: Option<&'a str>,
    pub bucket: u8,
    pub check: CheckKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rejection {
    ChannelMismatch,
    ReplayedManifest,
    RollbackRejected,
    ExpiredManifest,
}

impl Rejection {
    pub fn code(self) -> &'static str {
        match self {
            Rejection::ChannelMismatch => "channel_mismatch",
            Rejection::ReplayedManifest => "replayed_manifest",
            Rejection::RollbackRejected => "rollback_rejected",
            Rejection::ExpiredManifest => "expired_manifest",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Rejection::ChannelMismatch => "the manifest is for a different channel",
            Rejection::ReplayedManifest => "the manifest is older than one already seen",
            Rejection::RollbackRejected => "the manifest offers a lower build than one already seen",
            Rejection::ExpiredManifest => "the manifest expired more than a day ago",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Rejected(Rejection),
    UpToDate { halted: bool },
    NoArtifact,
    UnsupportedOs { minimum: String },
    Available { artifact: Artifact, required: bool, critical: bool },
}

pub fn screen(payload: &Payload, local: &Local<'_>) -> Result<(), Rejection> {
    if payload.channel != local.channel {
        return Err(Rejection::ChannelMismatch);
    }
    if local.memory.issued_at.is_some_and(|seen| payload.issued_at < seen) {
        return Err(Rejection::ReplayedManifest);
    }
    if payload.build < local.memory.highest_build {
        return Err(Rejection::RollbackRejected);
    }
    if local.now.secs() > payload.expires_at.secs() + EXPIRY_GRACE_SECS {
        return Err(Rejection::ExpiredManifest);
    }
    Ok(())
}

pub fn remember(memory: &ChannelMemory, payload: &Payload, etag: Option<&str>, envelope_sha256: Option<&str>) -> ChannelMemory {
    ChannelMemory {
        etag: etag.map(str::to_string).or_else(|| memory.etag.clone()),
        issued_at: Some(memory.issued_at.map_or(payload.issued_at, |seen| seen.max(payload.issued_at))),
        highest_build: memory.highest_build.max(payload.build),
        envelope_sha256: envelope_sha256.map(str::to_string).or_else(|| memory.envelope_sha256.clone()),
    }
}

pub fn os_satisfies(minimum: &str, running: Option<&str>) -> bool {
    let (Some(minimum), Some(running)) = (dotted(minimum), running.and_then(dotted)) else { return true };
    compare_dotted(&running, &minimum) != Ordering::Less
}

fn offers_nothing_newer(payload: &Payload, local: &Local<'_>) -> bool {
    if local.running_build > 0 {
        return payload.build <= local.running_build;
    }
    match (payload.semver(), Version::parse(local.running_version)) {
        (Some(offered), Some(running)) => offered <= running,
        _ => false,
    }
}

pub fn eligible(payload: &Payload, local: &Local<'_>) -> Decision {
    if offers_nothing_newer(payload, local) || local.blocked_builds.contains(&payload.build) {
        return Decision::UpToDate { halted: false };
    }
    let Some(artifact) = payload.artifact(local.target, local.kind) else {
        return Decision::NoArtifact;
    };
    let os: Os = local.target.os();
    if let Some(minimum) = payload.min_os.for_os(os)
        && !os_satisfies(minimum, local.os_version)
    {
        return Decision::UnsupportedOs { minimum: minimum.to_string() };
    }
    if payload.rollout_percent == 0 {
        return Decision::UpToDate { halted: true };
    }
    let required = local.running_build < payload.minimum_supported_build;
    if local.check == CheckKind::Background && !payload.critical && !required && local.bucket >= payload.rollout_percent {
        return Decision::UpToDate { halted: false };
    }
    Decision::Available { artifact: artifact.clone(), required, critical: payload.critical }
}

pub fn decide(payload: &Payload, local: &Local<'_>) -> Decision {
    match screen(payload, local) {
        Err(rejection) => Decision::Rejected(rejection),
        Ok(()) => eligible(payload, local),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::tests::{base, payload_from};
    use serde_json::json;

    fn payload(change: impl FnOnce(&mut serde_json::Value)) -> Payload {
        let mut value = base();
        change(&mut value);
        payload_from(&value).unwrap()
    }

    fn now() -> Timestamp {
        Timestamp::parse("2026-12-24T12:00:00Z").unwrap()
    }

    struct Case {
        memory: ChannelMemory,
        running: u64,
        version: &'static str,
        blocked: Vec<u64>,
        os: Option<&'static str>,
        bucket: u8,
        check: CheckKind,
        now: Timestamp,
        target: Target,
        kind: Kind,
    }

    impl Default for Case {
        fn default() -> Self {
            Case {
                memory: ChannelMemory::default(),
                running: 41,
                version: "0.4.1",
                blocked: Vec::new(),
                os: Some("26.1"),
                bucket: 10,
                check: CheckKind::Background,
                now: now(),
                target: Target::MacosUniversal,
                kind: Kind::AppZip,
            }
        }
    }

    impl Case {
        fn decide(&self, payload: &Payload) -> Decision {
            let local = Local {
                channel: Channel::Stable,
                memory: &self.memory,
                now: self.now,
                running_build: self.running,
                running_version: self.version,
                blocked_builds: &self.blocked,
                target: self.target,
                kind: self.kind,
                os_version: self.os,
                bucket: self.bucket,
                check: self.check,
            };
            decide(payload, &local)
        }
    }

    fn available(decision: &Decision) -> bool {
        matches!(decision, Decision::Available { .. })
    }

    #[test]
    fn step_one_channel_mismatch() {
        let beta = payload(|v| v["channel"] = json!("beta"));
        assert_eq!(Case::default().decide(&beta), Decision::Rejected(Rejection::ChannelMismatch));
    }

    #[test]
    fn step_two_replayed_manifest() {
        let memory = ChannelMemory { issued_at: Timestamp::parse("2026-12-24T11:00:00Z"), ..Default::default() };
        assert_eq!(Case { memory, ..Default::default() }.decide(&payload(|_| {})), Decision::Rejected(Rejection::ReplayedManifest));
        let same = ChannelMemory { issued_at: Timestamp::parse("2026-12-24T10:00:00Z"), ..Default::default() };
        assert!(available(&Case { memory: same, ..Default::default() }.decide(&payload(|_| {}))));
    }

    #[test]
    fn step_three_lower_build_than_seen() {
        let memory = ChannelMemory { highest_build: 43, ..Default::default() };
        assert_eq!(Case { memory, ..Default::default() }.decide(&payload(|_| {})), Decision::Rejected(Rejection::RollbackRejected));
        let equal = ChannelMemory { highest_build: 42, ..Default::default() };
        assert!(available(&Case { memory: equal, ..Default::default() }.decide(&payload(|_| {}))));
    }

    #[test]
    fn step_four_expiry_has_a_day_of_grace() {
        let p = payload(|_| {});
        let edge = p.expires_at.plus(EXPIRY_GRACE_SECS);
        assert!(available(&Case { now: edge, ..Default::default() }.decide(&p)));
        assert_eq!(Case { now: edge.plus(1), ..Default::default() }.decide(&p), Decision::Rejected(Rejection::ExpiredManifest));
    }

    #[test]
    fn checks_run_in_order() {
        let p = payload(|v| {
            v["channel"] = json!("beta");
            v["expires_at"] = json!("2026-12-24T11:00:00Z");
        });
        let memory = ChannelMemory { highest_build: 99, issued_at: Timestamp::parse("2027-01-01T00:00:00Z"), ..Default::default() };
        assert_eq!(
            Case { memory, now: now().plus(10 * DAY), ..Default::default() }.decide(&p),
            Decision::Rejected(Rejection::ChannelMismatch)
        );
    }

    #[test]
    fn step_five_remembers_only_after_screening() {
        let memory = ChannelMemory {
            etag: Some("\"old\"".into()),
            issued_at: Timestamp::parse("2026-12-01T00:00:00Z"),
            highest_build: 40,
            envelope_sha256: None,
        };
        let p = payload(|_| {});
        let next = remember(&memory, &p, Some("\"new\""), Some("abc"));
        assert_eq!(next.highest_build, 42);
        assert_eq!(next.issued_at, Some(p.issued_at));
        assert_eq!(next.etag.as_deref(), Some("\"new\""));
        assert_eq!(next.envelope_sha256.as_deref(), Some("abc"));
        let kept = remember(&next, &p, None, None);
        assert_eq!(kept.etag.as_deref(), Some("\"new\""));
    }

    #[test]
    fn step_six_not_newer_or_blocked_is_up_to_date() {
        let p = payload(|_| {});
        assert_eq!(Case { running: 42, ..Default::default() }.decide(&p), Decision::UpToDate { halted: false });
        assert_eq!(Case { running: 50, ..Default::default() }.decide(&p), Decision::UpToDate { halted: false });
        assert_eq!(Case { blocked: vec![42], ..Default::default() }.decide(&p), Decision::UpToDate { halted: false });
    }

    #[test]
    fn step_seven_missing_artifact() {
        let p = payload(|_| {});
        assert_eq!(Case { target: Target::WindowsX64, kind: Kind::Msi, ..Default::default() }.decide(&p), Decision::NoArtifact);
        assert_eq!(Case { kind: Kind::Bin, ..Default::default() }.decide(&p), Decision::NoArtifact);
        assert!(available(&Case { target: Target::LinuxX64, kind: Kind::Bin, ..Default::default() }.decide(&p)));
    }

    #[test]
    fn step_eight_minimum_os() {
        let p = payload(|v| v["min_os"]["macos"] = json!("26.2"));
        assert_eq!(Case { os: Some("26.1.3"), ..Default::default() }.decide(&p), Decision::UnsupportedOs { minimum: "26.2".into() });
        assert!(available(&Case { os: Some("26.2"), ..Default::default() }.decide(&p)));
        assert!(available(&Case { os: Some("27.0"), ..Default::default() }.decide(&p)));
        assert!(available(&Case { os: None, ..Default::default() }.decide(&p)));
    }

    #[test]
    fn step_nine_zero_percent_halts_everyone() {
        let p = payload(|v| {
            v["rollout_percent"] = json!(0);
            v["critical"] = json!(true);
        });
        for check in [CheckKind::Background, CheckKind::Manual] {
            assert_eq!(Case { check, bucket: 0, ..Default::default() }.decide(&p), Decision::UpToDate { halted: true });
        }
    }

    #[test]
    fn step_ten_rollout_bucket_applies_to_background_checks_only() {
        let p = payload(|v| v["rollout_percent"] = json!(25));
        assert!(available(&Case { bucket: 24, ..Default::default() }.decide(&p)));
        assert_eq!(Case { bucket: 25, ..Default::default() }.decide(&p), Decision::UpToDate { halted: false });
        assert_eq!(Case { bucket: 99, ..Default::default() }.decide(&p), Decision::UpToDate { halted: false });
        assert!(available(&Case { bucket: 99, check: CheckKind::Manual, ..Default::default() }.decide(&p)));
        let full = payload(|v| v["rollout_percent"] = json!(100));
        assert!(available(&Case { bucket: 99, ..Default::default() }.decide(&full)));
    }

    #[test]
    fn critical_and_required_skip_the_bucket() {
        let critical = payload(|v| {
            v["rollout_percent"] = json!(1);
            v["critical"] = json!(true);
        });
        match (Case { bucket: 99, ..Default::default() }).decide(&critical) {
            Decision::Available { critical: true, required: false, .. } => {}
            other => panic!("{other:?}"),
        }
        let required = payload(|v| {
            v["rollout_percent"] = json!(1);
            v["minimum_supported_build"] = json!(42);
        });
        match (Case { bucket: 99, running: 41, ..Default::default() }).decide(&required) {
            Decision::Available { required: true, critical: false, .. } => {}
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_build_without_a_number_is_compared_by_version() {
        let running = |version| Case { running: 0, version, check: CheckKind::Manual, ..Default::default() }.decide(&payload(|_| {}));
        assert_eq!(running("0.4.2"), Decision::UpToDate { halted: false });
        assert_eq!(running("0.5.0-beta.1"), Decision::UpToDate { halted: false });
        assert!(available(&running("0.4.1")));
        assert!(available(&running("0.4.2-beta.3")));
    }

    #[test]
    fn step_eleven_available_carries_the_artifact() {
        match Case::default().decide(&payload(|_| {})) {
            Decision::Available { artifact, required, critical } => {
                assert_eq!(artifact.target, Target::MacosUniversal);
                assert!(!required && !critical);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn os_comparisons_treat_unknown_as_satisfied() {
        assert!(os_satisfies("10.0.22000", Some("10.0.26100")));
        assert!(!os_satisfies("10.0.22000", Some("10.0.19045")));
        assert!(os_satisfies("bad", Some("1")));
        assert!(os_satisfies("1.0", Some("weird")));
    }
}
