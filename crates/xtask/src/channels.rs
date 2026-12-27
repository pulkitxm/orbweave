use serde_json::Value;
use std::io::Write;
use std::path::Path;
use std::process::Command;

const JOBS_ENV: &str = "RELEASE_JOBS";
const IMAGE: &str = "pulkitxm/orbweave";
const KEYS_FILE: &str = "crates/update/src/keys.rs";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Live,
    Missing(String),
    Unknown(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    Stable,
    Prereleases,
    All,
}

pub struct Place {
    pub name: &'static str,
    pub job: &'static str,
    pub reach: Reach,
    pub always: bool,
    look: fn(&Path, &str) -> Verdict,
}

const fn place(name: &'static str, job: &'static str, reach: Reach, always: bool, look: fn(&Path, &str) -> Verdict) -> Place {
    Place { name, job, reach, always, look }
}

pub const PLACES: [Place; 14] = [
    place("Update manifest", "update-manifest", Reach::All, true, update_manifest),
    place("Second signing key", "update-manifest", Reach::All, false, signed_by_both),
    place("Update service", "update-manifest", Reach::All, false, update_service),
    place("Docker", "docker-manifest", Reach::All, true, docker),
    place("crates.io", "crates", Reach::Prereleases, false, crates),
    place("Homebrew", "homebrew", Reach::Stable, false, homebrew),
    place("Scoop", "scoop", Reach::Stable, false, scoop),
    place("winget", "winget", Reach::Stable, false, winget),
    place("Chocolatey", "chocolatey", Reach::Stable, false, chocolatey),
    place("AUR", "aur", Reach::Stable, false, aur),
    place("Snap", "snap-publish", Reach::All, false, snap),
    place("npm", "npm", Reach::All, false, npm),
    place("PyPI", "pypi", Reach::All, false, pypi),
    place("Ubuntu PPA", "ppa-upload", Reach::Stable, false, ppa),
];

pub fn channel_of(version: &str) -> &str {
    version.split_once('-').map_or("stable", |(_, pre)| pre.split('.').next().unwrap_or(pre))
}

pub fn carries(reach: Reach, version: &str) -> bool {
    match reach {
        Reach::All => true,
        Reach::Prereleases => channel_of(version) != "nightly",
        Reach::Stable => channel_of(version) == "stable",
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub rows: Vec<String>,
    pub warnings: Vec<String>,
    pub problems: Vec<String>,
}

pub fn report(version: &str, found: &[(&Place, Verdict)], jobs: Option<&Value>) -> Report {
    let mut report = Report::default();
    for (place, verdict) in found {
        let job = jobs.map(|jobs| jobs.pointer(&format!("/{}/result", place.job)).and_then(Value::as_str).unwrap_or("missing"));
        if let Some(result) = job.filter(|result| *result != "success") {
            report.problems.push(format!("{}: the job {} ended as {result}", place.name, place.job));
        }
        let state = match verdict {
            Verdict::Live => format!("has {version}"),
            Verdict::Missing(why) => {
                let line = format!("{} does not have {version}: {why}", place.name);
                if place.always {
                    report.problems.push(line)
                } else {
                    report.warnings.push(line)
                }
                format!("not there: {why}")
            }
            Verdict::Unknown(why) => {
                report.warnings.push(format!("{} could not be checked: {why}", place.name));
                format!("not checked: {why}")
            }
        };
        report.rows.push(format!("| {} | {} | {state} |", place.name, job.unwrap_or("-")));
    }
    report
}

pub fn run(root: &Path, version: &str) -> Vec<String> {
    let jobs = match std::env::var(JOBS_ENV).ok().map(|text| serde_json::from_str::<Value>(&text)).transpose() {
        Ok(jobs) => jobs,
        Err(e) => return vec![format!("{JOBS_ENV}: {e}")],
    };
    let found: Vec<(&Place, Verdict)> =
        PLACES.iter().filter(|place| carries(place.reach, version)).map(|place| (place, (place.look)(root, version))).collect();
    let report = report(version, &found, jobs.as_ref());
    let table = format!("### Channels of {version}\n\n| Channel | Job | State |\n|---|---|---|\n{}\n", report.rows.join("\n"));
    println!("{table}");
    if let Some(summary) = std::env::var_os("GITHUB_STEP_SUMMARY") {
        let written = std::fs::OpenOptions::new().append(true).create(true).open(summary).and_then(|mut f| f.write_all(table.as_bytes()));
        if let Err(e) = written {
            return vec![format!("GITHUB_STEP_SUMMARY: {e}")];
        }
    }
    let mark = if std::env::var_os("GITHUB_ACTIONS").is_some() { "::warning::" } else { "warning: " };
    for warning in &report.warnings {
        println!("{mark}{warning}");
    }
    report.problems
}

pub struct Answer {
    status: u16,
    body: String,
}

impl Answer {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }
}

fn get(url: &str, headers: &[&str]) -> Result<Answer, String> {
    let mut curl = Command::new("curl");
    curl.args(["-sS", "-L", "--retry", "3", "--max-time", "60", "-A", "orbweave-release", "-w", "\n%{http_code}"]);
    for header in headers {
        curl.args(["-H", header]);
    }
    let out = curl.arg(url).output().map_err(|e| format!("curl: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let (body, status) = text.rsplit_once('\n').unwrap_or(("", &text));
    Ok(Answer { status: status.parse().unwrap_or(0), body: body.to_owned() })
}

fn look(url: &str, headers: &[&str], judge: impl Fn(&Answer) -> Verdict) -> Verdict {
    match get(url, headers) {
        Ok(answer) => verdict_of(&answer, judge),
        Err(why) => Verdict::Unknown(why),
    }
}

fn verdict_of(answer: &Answer, judge: impl Fn(&Answer) -> Verdict) -> Verdict {
    match answer.status {
        200 => judge(answer),
        404 => Verdict::Missing("nothing is published there".into()),
        status => Verdict::Unknown(format!("it answered {status}")),
    }
}

fn same(version: &str, seen: Option<&str>) -> Verdict {
    match seen {
        Some(seen) if seen == version => Verdict::Live,
        Some(seen) => Verdict::Missing(format!("it has {seen}")),
        None => Verdict::Missing("it names no version".into()),
    }
}

fn published_manifest(root: &Path, channel: &str) -> Result<Vec<u8>, Verdict> {
    let git = |args: &[&str]| Command::new("git").args(args).current_dir(root).output();
    match git(&["fetch", "--quiet", "--no-tags", "--depth=1", "origin", "update-manifests"]) {
        Ok(out) if out.status.success() => {}
        Ok(out) => return Err(Verdict::Unknown(String::from_utf8_lossy(&out.stderr).trim().to_owned())),
        Err(e) => return Err(Verdict::Unknown(format!("git: {e}"))),
    }
    match git(&["show", &format!("FETCH_HEAD:manifest/{channel}.json")]) {
        Ok(out) if out.status.success() => Ok(out.stdout),
        _ => Err(Verdict::Missing(format!("there is no {channel} manifest"))),
    }
}

fn update_manifest(root: &Path, version: &str) -> Verdict {
    match published_manifest(root, channel_of(version)) {
        Ok(envelope) => same(version, manifest_version(&envelope).as_deref()),
        Err(verdict) => verdict,
    }
}

fn update_service(_root: &Path, version: &str) -> Verdict {
    let url = format!("https://orbweave.pulkit.page/api/v1/update/manifest/{}.json", channel_of(version));
    look(&url, &[], |answer| same(version, manifest_version(answer.body.as_bytes()).as_deref()))
}

pub fn manifest_version(envelope: &[u8]) -> Option<String> {
    let envelope: Value = serde_json::from_slice(envelope).ok()?;
    let payload = orbweave_sys::base64::decode(envelope.get("payload")?.as_str()?).ok()?;
    serde_json::from_slice::<Value>(&payload).ok()?.get("version")?.as_str().map(str::to_owned)
}

pub fn unsigned_keys(envelope: &[u8], keys: &str) -> Vec<String> {
    let envelope: Value = serde_json::from_slice(envelope).unwrap_or(Value::Null);
    let signed: Vec<&str> = envelope
        .get("signatures")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|signature| signature.get("key_id").and_then(Value::as_str))
        .collect();
    let ids = keys.lines().filter_map(|line| line.trim().strip_prefix('"')?.strip_suffix("\","));
    ids.filter(|id| !signed.contains(id)).map(str::to_owned).collect()
}

fn signed_by_both(root: &Path, version: &str) -> Verdict {
    let envelope = match published_manifest(root, channel_of(version)) {
        Ok(envelope) => envelope,
        Err(verdict) => return verdict,
    };
    let keys = match std::fs::read_to_string(root.join(KEYS_FILE)) {
        Ok(keys) => keys,
        Err(e) => return Verdict::Unknown(format!("{KEYS_FILE}: {e}")),
    };
    second_key_verdict(&unsigned_keys(&envelope, &keys))
}

pub fn second_key_verdict(missing: &[String]) -> Verdict {
    if missing.is_empty() {
        return Verdict::Live;
    }
    Verdict::Missing(format!(
        "the update manifest is not signed with the key {}; set UPDATE_SIGNING_KEY and UPDATE_SIGNING_KEY_NEXT in the environment update-signing",
        missing.join(" and ")
    ))
}

pub fn docker_tags(version: &str) -> Vec<(String, Vec<String>)> {
    let channel = channel_of(version);
    ["latest", "full", "vnc"]
        .iter()
        .map(|variant| {
            let suffix = if *variant == "latest" { String::new() } else { format!("-{variant}") };
            let mut moving = vec![format!("{channel}{suffix}")];
            if channel == "stable" {
                moving.push((*variant).to_owned());
            }
            (format!("{version}{suffix}"), moving)
        })
        .collect()
}

pub fn docker_verdict(version: &str, fetch: &dyn Fn(&str) -> Result<Answer, String>) -> Verdict {
    let mut missing = Vec::new();
    for (fixed, moving) in docker_tags(version) {
        let mut wanted = None;
        for tag in std::iter::once(&fixed).chain(&moving) {
            let answer = match fetch(tag) {
                Ok(answer) => answer,
                Err(why) => return Verdict::Unknown(why),
            };
            match answer.status {
                200 if tag == &fixed => wanted = Some(answer.body),
                200 if wanted.as_ref().is_none_or(|wanted| *wanted == answer.body) => {}
                200 => missing.push(format!("the tag {tag} is another image than {fixed}")),
                404 => missing.push(format!("there is no tag {tag}")),
                status => return Verdict::Unknown(format!("it answered {status} for the tag {tag}")),
            }
        }
    }
    if missing.is_empty() { Verdict::Live } else { Verdict::Missing(missing.join(", ")) }
}

fn docker(_root: &Path, version: &str) -> Verdict {
    let token = match get(&format!("https://ghcr.io/token?scope=repository:{IMAGE}:pull"), &[]) {
        Ok(answer) => answer.json().get("token").and_then(Value::as_str).unwrap_or_default().to_owned(),
        Err(why) => return Verdict::Unknown(why),
    };
    let headers = [&format!("Authorization: Bearer {token}"), "Accept: application/vnd.oci.image.index.v1+json"];
    docker_verdict(version, &|tag| get(&format!("https://ghcr.io/v2/{IMAGE}/manifests/{tag}"), &headers))
}

fn crates(_root: &Path, version: &str) -> Verdict {
    look(&format!("https://crates.io/api/v1/crates/orbweave/{version}"), &[], |_| Verdict::Live)
}

fn homebrew(_root: &Path, version: &str) -> Verdict {
    look("https://raw.githubusercontent.com/pulkitxm/homebrew-tap/main/Casks/orbweave.rb", &[], |answer| {
        same(version, cask_version(&answer.body))
    })
}

pub fn cask_version(cask: &str) -> Option<&str> {
    cask.lines().find_map(|line| line.trim().strip_prefix("version \"")?.strip_suffix('"'))
}

fn scoop(_root: &Path, version: &str) -> Verdict {
    look("https://raw.githubusercontent.com/pulkitxm/scoop-bucket/main/bucket/orbweave.json", &[], |answer| {
        same(version, answer.json().get("version").and_then(Value::as_str))
    })
}

fn winget(_root: &Path, version: &str) -> Verdict {
    let folder = "https://raw.githubusercontent.com/microsoft/winget-pkgs/master/manifests/p/Pulkitxm/Orbweave";
    look(&format!("{folder}/{version}/Pulkitxm.Orbweave.yaml"), &[], |_| Verdict::Live)
}

fn chocolatey(_root: &Path, version: &str) -> Verdict {
    let url = format!("https://community.chocolatey.org/api/v2/Packages(Id='orbweave',Version='{version}')");
    look(&url, &[], |_| Verdict::Live)
}

fn aur(_root: &Path, version: &str) -> Verdict {
    look("https://aur.archlinux.org/rpc/v5/info/orbweave-bin", &[], |answer| {
        let answer = answer.json();
        match answer.pointer("/results/0/Version").and_then(Value::as_str) {
            Some(seen) => same(version, seen.rsplit_once('-').map(|(version, _)| version)),
            None => Verdict::Missing("nothing is published there".into()),
        }
    })
}

fn snap(_root: &Path, version: &str) -> Verdict {
    let url = "https://api.snapcraft.io/v2/snaps/info/orbweave?fields=version";
    look(url, &["Snap-Device-Series: 16"], |answer| snap_verdict(&answer.json(), version))
}

pub fn snap_verdict(info: &Value, version: &str) -> Verdict {
    let risk = match channel_of(version) {
        "nightly" => "edge",
        channel => channel,
    };
    let entries = info.get("channel-map").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut missing = Vec::new();
    for arch in ["amd64", "arm64"] {
        let seen = entries
            .iter()
            .find(|entry| {
                entry.pointer("/channel/risk").and_then(Value::as_str) == Some(risk)
                    && entry.pointer("/channel/architecture").and_then(Value::as_str) == Some(arch)
            })
            .and_then(|entry| entry.get("version"))
            .and_then(Value::as_str);
        if seen != Some(version) {
            missing.push(format!("{risk} on {arch} has {}", seen.unwrap_or("nothing")));
        }
    }
    if missing.is_empty() { Verdict::Live } else { Verdict::Missing(missing.join(", ")) }
}

fn npm(_root: &Path, version: &str) -> Verdict {
    look("https://registry.npmjs.org/@pulkitxm%2forbweave", &["Accept: application/vnd.npm.install-v1+json"], |answer| {
        npm_verdict(&answer.json(), version)
    })
}

pub fn npm_verdict(package: &Value, version: &str) -> Verdict {
    let tag = match channel_of(version) {
        "stable" => "latest",
        channel => channel,
    };
    if package.get("versions").and_then(|versions| versions.get(version)).is_none() {
        return Verdict::Missing("nothing is published there".into());
    }
    match package.get("dist-tags").and_then(|tags| tags.get(tag)).and_then(Value::as_str) {
        Some(seen) if seen == version => Verdict::Live,
        seen => Verdict::Missing(format!("the version is there, but the tag {tag} has {}", seen.unwrap_or("nothing"))),
    }
}

fn pypi(_root: &Path, version: &str) -> Verdict {
    look(&format!("https://pypi.org/pypi/orbweave/{}/json", python_version(version)), &[], |_| Verdict::Live)
}

pub fn python_version(version: &str) -> String {
    version.replace("-beta.", "b").replace("-nightly.", ".dev")
}

fn ppa(_root: &Path, version: &str) -> Verdict {
    let archive = "https://api.launchpad.net/1.0/~pulkitxm/+archive/ubuntu/orbweave";
    let url = format!("{archive}?ws.op=getPublishedSources&source_name=orbweave&exact_match=true");
    look(&url, &[], |answer| ppa_verdict(&answer.json(), version))
}

pub fn ppa_verdict(sources: &Value, version: &str) -> Verdict {
    let entries = sources.get("entries").and_then(Value::as_array).cloned().unwrap_or_default();
    let seen = entries.iter().filter_map(|entry| entry.get("source_package_version").and_then(Value::as_str));
    if seen.into_iter().any(|seen| seen.starts_with(&format!("{version}-"))) {
        Verdict::Live
    } else {
        Verdict::Missing("Launchpad has not accepted it".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn named(name: &str) -> &'static Place {
        static ALL: [Place; PLACES.len()] = PLACES;
        ALL.iter().find(|place| place.name == name).expect("a known channel")
    }

    #[test]
    fn a_skipped_channel_job_is_a_problem_even_when_the_run_is_green() {
        let jobs = json!({ "update-manifest": { "result": "skipped" }, "npm": { "result": "success" } });
        let missing = Verdict::Missing("there is no nightly manifest".into());
        let found = [(named("Update manifest"), missing), (named("npm"), Verdict::Missing("nothing is published there".into()))];
        let report = report("0.1.4-nightly.20270101", &found, Some(&jobs));
        assert_eq!(
            report.problems,
            [
                "Update manifest: the job update-manifest ended as skipped",
                "Update manifest does not have 0.1.4-nightly.20270101: there is no nightly manifest"
            ]
        );
        assert_eq!(report.warnings, ["npm does not have 0.1.4-nightly.20270101: nothing is published there"]);
        assert_eq!(report.rows[0], "| Update manifest | skipped | not there: there is no nightly manifest |");
    }

    #[test]
    fn a_complete_release_has_nothing_to_say() {
        let jobs: Value = PLACES.iter().map(|place| (place.job.to_owned(), json!({ "result": "success" }))).collect();
        let found: Vec<(&Place, Verdict)> = PLACES.iter().map(|place| (named(place.name), Verdict::Live)).collect();
        let complete = report("0.1.4", &found, Some(&jobs));
        assert!(complete.problems.is_empty() && complete.warnings.is_empty());
        assert_eq!(complete.rows.len(), PLACES.len());
        assert!(report("0.1.4", &found, None).problems.is_empty());
        assert_eq!(report("0.1.4", &found, Some(&json!({}))).problems.len(), PLACES.len());
    }

    #[test]
    fn an_unreachable_channel_is_only_a_warning() {
        let report = report("0.1.4", &[(named("Docker"), Verdict::Unknown("it answered 502".into()))], None);
        assert!(report.problems.is_empty());
        assert_eq!(report.warnings, ["Docker could not be checked: it answered 502"]);
    }

    #[test]
    fn prereleases_go_to_fewer_channels() {
        let names = |version: &str| PLACES.iter().filter(|p| carries(p.reach, version)).map(|p| p.name).collect::<Vec<_>>();
        assert_eq!(names("0.1.4").len(), PLACES.len());
        assert_eq!(
            names("0.1.4-beta.1"),
            ["Update manifest", "Second signing key", "Update service", "Docker", "crates.io", "Snap", "npm", "PyPI"]
        );
        assert_eq!(
            names("0.1.4-nightly.20270101"),
            ["Update manifest", "Second signing key", "Update service", "Docker", "Snap", "npm", "PyPI"]
        );
    }

    #[test]
    fn each_answer_is_read_in_its_own_shape() {
        assert_eq!(cask_version("cask \"orbweave\" do\n  version \"0.1.3\"\n"), Some("0.1.3"));
        assert_eq!(same("0.1.4", Some("0.1.3")), Verdict::Missing("it has 0.1.3".into()));
        assert_eq!(python_version("0.1.4-beta.2"), "0.1.4b2");
        assert_eq!(python_version("0.1.4-nightly.20270101"), "0.1.4.dev20270101");
        let payload = orbweave_sys::base64::encode(br#"{"version":"0.1.4"}"#);
        assert_eq!(manifest_version(json!({ "payload": payload }).to_string().as_bytes()).as_deref(), Some("0.1.4"));
        assert_eq!(manifest_version(b"{}"), None);
        let sources = json!({ "entries": [{ "source_package_version": "0.1.4-1~ubuntu24.04" }] });
        assert_eq!(ppa_verdict(&sources, "0.1.4"), Verdict::Live);
        assert!(matches!(ppa_verdict(&sources, "0.1"), Verdict::Missing(_)));
        let absent = Answer { status: 404, body: String::new() };
        assert!(matches!(verdict_of(&absent, |_| Verdict::Live), Verdict::Missing(_)));
        let broken = Answer { status: 503, body: String::new() };
        assert!(matches!(verdict_of(&broken, |_| Verdict::Live), Verdict::Unknown(_)));
    }

    #[test]
    fn a_snap_needs_both_architectures() {
        let entry = |arch: &str, version: &str| json!({ "channel": { "architecture": arch, "risk": "stable" }, "version": version });
        let both = json!({ "channel-map": [entry("amd64", "0.1.4"), entry("arm64", "0.1.4")] });
        assert_eq!(snap_verdict(&both, "0.1.4"), Verdict::Live);
        let one = json!({ "channel-map": [entry("amd64", "0.1.4"), entry("arm64", "0.1.3")] });
        assert_eq!(snap_verdict(&one, "0.1.4"), Verdict::Missing("stable on arm64 has 0.1.3".into()));
        assert!(
            matches!(snap_verdict(&both, "0.1.4-nightly.20270101"), Verdict::Missing(why) if why.contains("edge on amd64 has nothing"))
        );
    }

    #[test]
    fn a_docker_tag_that_did_not_move_is_named() {
        let answer = |tag: &str, old: &[&str], gone: &[&str]| {
            let image = if tag.ends_with("vnc") {
                "vnc"
            } else if tag.ends_with("full") {
                "full"
            } else {
                "latest"
            };
            let body = if old.contains(&tag) { "the image before".to_owned() } else { image.to_owned() };
            Ok(Answer { status: if gone.contains(&tag) { 404 } else { 200 }, body })
        };
        assert_eq!(docker_verdict("0.1.4", &|tag| answer(tag, &[], &[])), Verdict::Live);
        assert_eq!(
            docker_verdict("0.1.4", &|tag| answer(tag, &["latest"], &["full"])),
            Verdict::Missing("the tag latest is another image than 0.1.4, there is no tag full".into())
        );
        assert_eq!(docker_verdict("0.1.4", &|tag| answer(tag, &[], &["0.1.4-vnc"])), Verdict::Missing("there is no tag 0.1.4-vnc".into()));
        assert_eq!(docker_verdict("0.1.4-nightly.20270101", &|tag| answer(tag, &["latest", "full", "vnc"], &[])), Verdict::Live);
        let busy = |_: &str| Ok(Answer { status: 429, body: String::new() });
        assert_eq!(docker_verdict("0.1.4", &busy), Verdict::Unknown("it answered 429 for the tag 0.1.4".into()));
        assert!(matches!(docker_verdict("0.1.4", &|_| Err("no route".into())), Verdict::Unknown(_)));
    }

    #[test]
    fn npm_needs_the_version_and_its_tag() {
        let package =
            |tag: &str, seen: &str| json!({ "dist-tags": { tag: seen }, "versions": { "0.1.3": {}, "0.1.4": {}, "0.1.5-beta.1": {} } });
        assert_eq!(npm_verdict(&package("latest", "0.1.4"), "0.1.4"), Verdict::Live);
        assert_eq!(
            npm_verdict(&package("latest", "0.1.3"), "0.1.4"),
            Verdict::Missing("the version is there, but the tag latest has 0.1.3".into())
        );
        assert_eq!(npm_verdict(&package("beta", "0.1.5-beta.1"), "0.1.5-beta.1"), Verdict::Live);
        assert_eq!(npm_verdict(&package("latest", "0.1.4"), "0.1.6"), Verdict::Missing("nothing is published there".into()));
    }

    #[test]
    fn a_manifest_without_the_second_signature_is_a_clear_warning() {
        let keys = std::fs::read_to_string(crate::workspace_root().join(KEYS_FILE)).expect("the embedded keys");
        let signed = |ids: &[&str]| {
            let signatures: Vec<Value> = ids.iter().map(|id| json!({ "key_id": id })).collect();
            json!({ "signatures": signatures }).to_string().into_bytes()
        };
        assert_eq!(unsigned_keys(&signed(&["2026a", "2027a"]), &keys), Vec::<String>::new());
        assert_eq!(unsigned_keys(&signed(&["2026a"]), &keys), ["2027a"]);
        assert_eq!(unsigned_keys(b"{}", &keys), ["2026a", "2027a"]);
        assert_eq!(second_key_verdict(&[]), Verdict::Live);
        let verdict = second_key_verdict(&unsigned_keys(&signed(&["2026a"]), &keys));
        let report = report("0.1.4", &[(named("Second signing key"), verdict)], None);
        assert!(report.problems.is_empty());
        assert!(report.warnings[0].contains("not signed with the key 2027a; set UPDATE_SIGNING_KEY"), "{}", report.warnings[0]);
    }

    #[test]
    fn the_release_workflow_runs_every_channel_job() {
        let workflow = std::fs::read_to_string(crate::workspace_root().join(".github/workflows/release.yml")).expect("release.yml");
        for place in &PLACES {
            assert!(workflow.lines().any(|line| line.trim_end() == format!("  {}:", place.job)), "{}", place.job);
        }
    }
}
