use std::path::{Path, PathBuf};

use orbweave_sys::fsx::Access;
use serde::Serialize;

use crate::manifest::{Channel, Kind, Os};
use crate::state::BlockedReason;

pub const DOWNLOAD_PAGE: &str = "https://orbweave.pulkit.page/download/";

pub trait Probe {
    fn os(&self) -> Os;
    fn exe(&self) -> PathBuf;
    fn env(&self, key: &str) -> Option<String>;
    fn exists(&self, path: &Path) -> bool;
    fn read(&self, path: &Path) -> Option<String>;
    fn list(&self, dir: &Path) -> Vec<String>;
    fn access(&self, dir: &Path) -> Access;
    fn build_source(&self) -> Option<String>;
    fn home(&self) -> PathBuf;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Install {
    pub source: String,
    pub self_update: bool,
    pub command: Option<String>,
    pub reason: Option<BlockedReason>,
    #[serde(skip)]
    pub layout: Option<Kind>,
    #[serde(skip)]
    pub installed_path: Option<PathBuf>,
    #[serde(skip)]
    pub receipt_channel: Option<Channel>,
}

pub fn command_for(source: &str, probe: &dyn Probe) -> Option<String> {
    let command = match source {
        "docker" => "docker pull ghcr.io/pulkitxm/orbweave:latest".to_string(),
        "flatpak" => format!("flatpak update {}", probe.env("FLATPAK_ID").unwrap_or_else(|| "page.pulkit.Orbweave".into())),
        "snap" => "sudo snap refresh orbweave".into(),
        "nix" => "nix profile upgrade orbweave".into(),
        "brew" => "brew upgrade orbweave".into(),
        "brew-cask" => "brew upgrade --cask orbweave".into(),
        "mise" => "mise upgrade orbweave".into(),
        "npm" => "npm install -g @pulkitxm/orbweave@latest".into(),
        "pypi" => "uv tool upgrade orbweave".into(),
        "cargo" => "cargo install orbweave --locked".into(),
        "scoop" => "scoop update orbweave".into(),
        "choco" => "choco upgrade orbweave -y".into(),
        "winget" => "winget upgrade --id Pulkitxm.Orbweave".into(),
        "apt" => "sudo apt install --only-upgrade orbweave".into(),
        "aur" => "yay -Syu orbweave-bin".into(),
        "source" => "git pull && cargo build --release".into(),
        "direct" => return None,
        _ => DOWNLOAD_PAGE.into(),
    };
    Some(command)
}

fn norm(path: &Path, os: Os) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    if os == Os::Windows { text.to_ascii_lowercase() } else { text }
}

fn under(exe: &str, dir: &Path, os: Os) -> bool {
    let mut prefix = norm(dir, os);
    if !prefix.ends_with('/') {
        prefix.push('/');
    }
    exe.starts_with(&prefix)
}

fn managed(source: &str, probe: &dyn Probe) -> Install {
    Install {
        source: source.to_string(),
        self_update: false,
        command: command_for(source, probe),
        reason: Some(BlockedReason::Managed),
        layout: None,
        installed_path: None,
        receipt_channel: None,
    }
}

pub fn app_bundle(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let bundle = contents.parent()?;
    let is_app = bundle.extension().is_some_and(|e| e == "app");
    (macos.file_name()? == "MacOS" && contents.file_name()? == "Contents" && is_app).then(|| bundle.to_path_buf())
}

fn brew_prefixes(probe: &dyn Probe) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(prefix) = probe.env("HOMEBREW_PREFIX") {
        out.push(PathBuf::from(prefix));
    }
    out.push(PathBuf::from("/opt/homebrew"));
    out.push(PathBuf::from("/usr/local"));
    out
}

#[derive(serde::Deserialize)]
struct Receipt {
    schema: u32,
    source: String,
    layout: String,
    #[serde(default)]
    channel: Option<String>,
}

fn receipt(probe: &dyn Probe, exe: &Path) -> Option<(Kind, Option<Channel>)> {
    let text = probe.read(&exe.parent()?.join("install.json"))?;
    let receipt: Receipt = serde_json::from_str(&text).ok()?;
    if receipt.schema != 1 || receipt.source != "direct" {
        return None;
    }
    let layout = match receipt.layout.as_str() {
        "msi" => Kind::Msi,
        "exe" => Kind::Exe,
        "bin" => Kind::Bin,
        _ => return None,
    };
    Some((layout, receipt.channel.as_deref().and_then(Channel::parse)))
}

fn packaged_by_dpkg_or_pacman(probe: &dyn Probe, exe: &Path) -> Option<&'static str> {
    let path = exe.to_string_lossy().into_owned();
    if probe.read(Path::new("/var/lib/dpkg/info/orbweave.list")).is_some_and(|list| list.lines().any(|l| l.trim() == path)) {
        return Some("apt");
    }
    let relative = path.trim_start_matches('/');
    let pacman = Path::new("/var/lib/pacman/local");
    for entry in probe.list(pacman) {
        if entry.starts_with("orbweave-bin-")
            && probe.read(&pacman.join(&entry).join("files")).is_some_and(|files| files.lines().any(|l| l.trim() == relative))
        {
            return Some("aur");
        }
    }
    None
}

fn self_updating(source: &str, layout: Kind, installed: PathBuf, receipt_channel: Option<Channel>, probe: &dyn Probe) -> Install {
    let parent = installed.parent().map(Path::to_path_buf).unwrap_or_else(|| installed.clone());
    let reason = if norm(&installed, probe.os()).contains("/AppTranslocation/") {
        Some(BlockedReason::Translocated)
    } else {
        match probe.access(&parent) {
            Access::Writable => None,
            Access::ReadOnly => Some(BlockedReason::ReadOnly),
            Access::Denied | Access::Missing => Some(BlockedReason::NotWritable),
        }
    };
    let command = match (source, reason) {
        ("brew-cask", _) => command_for(source, probe),
        (_, Some(_)) => Some(DOWNLOAD_PAGE.to_string()),
        (_, None) => None,
    };
    Install {
        source: source.to_string(),
        self_update: reason.is_none(),
        command,
        reason,
        layout: Some(layout),
        installed_path: Some(installed),
        receipt_channel,
    }
}

pub fn detect(probe: &dyn Probe) -> Install {
    let os = probe.os();
    let exe_path = probe.exe();
    let exe = norm(&exe_path, os);
    let home = probe.home();
    let built_as = probe.build_source().filter(|s| !s.is_empty() && s != "direct");
    if let Some(source) = built_as.as_deref().filter(|s| *s != "source") {
        return managed(source, probe);
    }
    if os == Os::Linux
        && (probe.exists(Path::new("/.dockerenv")) || probe.exists(Path::new("/run/.containerenv")) || probe.env("container").is_some())
    {
        return managed("docker", probe);
    }
    if probe.exists(Path::new("/.flatpak-info")) || probe.env("FLATPAK_ID").is_some() {
        return managed("flatpak", probe);
    }
    if probe.env("SNAP_NAME").is_some() {
        return managed("snap", probe);
    }
    if exe.starts_with("/nix/store/") {
        return managed("nix", probe);
    }
    if exe.contains("/Cellar/orbweave/") {
        return managed("brew", probe);
    }
    if exe.contains("/Caskroom/orbweave/") {
        return managed("brew-cask", probe);
    }
    if os == Os::Macos
        && let Some(bundle) = app_bundle(&exe_path)
        && bundle.parent() == Some(Path::new("/Applications"))
        && brew_prefixes(probe).iter().any(|p| probe.exists(&p.join("Caskroom").join("orbweave")))
    {
        return self_updating("brew-cask", Kind::AppZip, bundle, None, probe);
    }
    let mise = probe.env("MISE_DATA_DIR").map(PathBuf::from).unwrap_or_else(|| home.join(".local").join("share").join("mise"));
    if under(&exe, &mise.join("installs").join("orbweave"), os) {
        return managed("mise", probe);
    }
    if exe.contains("/node_modules/") || exe.contains("/orbweave/npm/") {
        return managed("npm", probe);
    }
    let dir = exe_path.parent().map(Path::to_path_buf).unwrap_or_default();
    let above = dir.parent().map(Path::to_path_buf).unwrap_or_default();
    if probe.exists(&above.join("pyvenv.cfg")) || exe.contains("/uv/tools/") || exe.contains("/orbweave/pypi/") {
        return managed("pypi", probe);
    }
    if dir.file_name().is_some_and(|n| n == "bin") && probe.exists(&above.join(".crates2.json")) {
        return managed("cargo", probe);
    }
    if os == Os::Windows {
        let scoop = probe.env("SCOOP").map(PathBuf::from).unwrap_or_else(|| home.join("scoop"));
        if under(&exe, &scoop.join("apps").join("orbweave"), os) {
            return managed("scoop", probe);
        }
        if let Some(choco) = probe.env("ChocolateyInstall")
            && probe.exists(&PathBuf::from(choco).join("lib").join("orbweave"))
        {
            return managed("choco", probe);
        }
        if let Some(local) = probe.env("LOCALAPPDATA")
            && under(&exe, &PathBuf::from(local).join("Microsoft").join("WinGet").join("Packages"), os)
        {
            return managed("winget", probe);
        }
    }
    if os == Os::Linux
        && let Some(source) = packaged_by_dpkg_or_pacman(probe, &exe_path)
    {
        return managed(source, probe);
    }
    if os == Os::Macos
        && let Some(bundle) = app_bundle(&exe_path)
    {
        return self_updating("direct", Kind::AppZip, bundle, None, probe);
    }
    if os != Os::Macos
        && let Some((layout, channel)) = receipt(probe, &exe_path)
    {
        return self_updating("direct", layout, exe_path, channel, probe);
    }
    managed(if built_as.is_some() { "source" } else { "unknown" }, probe)
}

pub struct SystemProbe {
    pub build_source: Option<String>,
}

impl Probe for SystemProbe {
    fn os(&self) -> Os {
        Os::current()
    }

    fn exe(&self) -> PathBuf {
        let exe = orbweave_sys::paths::current_exe().unwrap_or_default();
        std::fs::canonicalize(&exe).unwrap_or(exe)
    }

    fn env(&self, key: &str) -> Option<String> {
        std::env::var(key).ok().filter(|v| !v.is_empty())
    }

    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn read(&self, path: &Path) -> Option<String> {
        std::fs::read_to_string(path).ok()
    }

    fn list(&self, dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .map(|entries| entries.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect())
            .unwrap_or_default()
    }

    fn access(&self, dir: &Path) -> Access {
        orbweave_sys::fsx::probe_dir(dir)
    }

    fn build_source(&self) -> Option<String> {
        self.build_source.clone()
    }

    fn home(&self) -> PathBuf {
        orbweave_sys::paths::home_dir()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};

    struct Fake {
        os: Os,
        exe: &'static str,
        env: HashMap<&'static str, &'static str>,
        files: HashSet<PathBuf>,
        contents: HashMap<PathBuf, String>,
        dirs: HashMap<PathBuf, Vec<String>>,
        access: Access,
        build_source: Option<&'static str>,
        home: &'static str,
    }

    impl Fake {
        fn new(os: Os, exe: &'static str) -> Self {
            Fake {
                os,
                exe,
                env: HashMap::new(),
                files: HashSet::new(),
                contents: HashMap::new(),
                dirs: HashMap::new(),
                access: Access::Writable,
                build_source: None,
                home: if os == Os::Windows {
                    "C:\\Users\\me"
                } else if os == Os::Macos {
                    "/Users/me"
                } else {
                    "/home/me"
                },
            }
        }

        fn env(mut self, key: &'static str, value: &'static str) -> Self {
            self.env.insert(key, value);
            self
        }

        fn file(mut self, path: &str) -> Self {
            self.files.insert(PathBuf::from(path));
            self
        }

        fn content(mut self, path: &str, text: &str) -> Self {
            self.contents.insert(PathBuf::from(path), text.to_string());
            self.files.insert(PathBuf::from(path));
            self
        }

        fn dir(mut self, path: &str, entries: &[&str]) -> Self {
            self.dirs.insert(PathBuf::from(path), entries.iter().map(|s| s.to_string()).collect());
            self
        }

        fn access(mut self, access: Access) -> Self {
            self.access = access;
            self
        }

        fn built_as(mut self, source: &'static str) -> Self {
            self.build_source = Some(source);
            self
        }
    }

    impl Probe for Fake {
        fn os(&self) -> Os {
            self.os
        }
        fn exe(&self) -> PathBuf {
            PathBuf::from(self.exe)
        }
        fn env(&self, key: &str) -> Option<String> {
            self.env.get(key).map(|v| v.to_string())
        }
        fn exists(&self, path: &Path) -> bool {
            self.files.contains(path)
        }
        fn read(&self, path: &Path) -> Option<String> {
            self.contents.get(path).cloned()
        }
        fn list(&self, dir: &Path) -> Vec<String> {
            self.dirs.get(dir).cloned().unwrap_or_default()
        }
        fn access(&self, _dir: &Path) -> Access {
            self.access
        }
        fn build_source(&self) -> Option<String> {
            self.build_source.map(str::to_string)
        }
        fn home(&self) -> PathBuf {
            PathBuf::from(self.home)
        }
    }

    fn check(probe: Fake, source: &str, self_update: bool, command: Option<&str>) -> Install {
        let install = detect(&probe);
        assert_eq!(install.source, source, "{install:?}");
        assert_eq!(install.self_update, self_update, "{install:?}");
        assert_eq!(install.command.as_deref(), command, "{install:?}");
        install
    }

    const LINUX_BIN: &str = "/home/me/.local/share/orbweave/bin/orbweave";

    #[test]
    fn row_1_build_time_source() {
        check(Fake::new(Os::Linux, LINUX_BIN).built_as("snap"), "snap", false, Some("sudo snap refresh orbweave"));
        check(Fake::new(Os::Linux, LINUX_BIN).built_as("source"), "source", false, Some("git pull && cargo build --release"));
        check(Fake::new(Os::Linux, LINUX_BIN).built_as("custom"), "custom", false, Some(DOWNLOAD_PAGE));
        let direct = Fake::new(Os::Linux, LINUX_BIN)
            .built_as("direct")
            .content("/home/me/.local/share/orbweave/bin/install.json", r#"{"schema":1,"source":"direct","layout":"bin"}"#);
        check(direct, "direct", true, None);
    }

    #[test]
    fn source_builds_installed_by_a_package_manager_name_that_manager() {
        let cargo = Fake::new(Os::Linux, "/home/me/.cargo/bin/orbweave").file("/home/me/.cargo/.crates2.json").built_as("source");
        check(cargo, "cargo", false, Some("cargo install orbweave --locked"));
        let nix = Fake::new(Os::Macos, "/nix/store/abc-orbweave-0.4.2/bin/orbweave").built_as("source");
        check(nix, "nix", false, Some("nix profile upgrade orbweave"));
        let apt =
            Fake::new(Os::Linux, "/usr/bin/orbweave").content("/var/lib/dpkg/info/orbweave.list", "/usr/bin/orbweave\n").built_as("source");
        check(apt, "apt", false, Some("sudo apt install --only-upgrade orbweave"));
        check(
            Fake::new(Os::Linux, "/srv/orbweave/target/release/orbweave").built_as("source"),
            "source",
            false,
            Some("git pull && cargo build --release"),
        );
    }

    #[test]
    fn row_2_containers() {
        let docker = Some("docker pull ghcr.io/pulkitxm/orbweave:latest");
        check(Fake::new(Os::Linux, "/usr/local/bin/orbweave").file("/.dockerenv"), "docker", false, docker);
        check(Fake::new(Os::Linux, "/usr/local/bin/orbweave").file("/run/.containerenv"), "docker", false, docker);
        check(Fake::new(Os::Linux, "/usr/local/bin/orbweave").env("container", "podman"), "docker", false, docker);
    }

    #[test]
    fn row_3_flatpak() {
        check(
            Fake::new(Os::Linux, "/app/bin/orbweave").file("/.flatpak-info"),
            "flatpak",
            false,
            Some("flatpak update page.pulkit.Orbweave"),
        );
        check(
            Fake::new(Os::Linux, "/app/bin/orbweave").env("FLATPAK_ID", "page.pulkit.Test"),
            "flatpak",
            false,
            Some("flatpak update page.pulkit.Test"),
        );
    }

    #[test]
    fn row_4_snap() {
        check(
            Fake::new(Os::Linux, "/snap/orbweave/12/bin/orbweave").env("SNAP_NAME", "orbweave"),
            "snap",
            false,
            Some("sudo snap refresh orbweave"),
        );
    }

    #[test]
    fn row_5_nix() {
        check(Fake::new(Os::Linux, "/nix/store/abc-orbweave-0.4.2/bin/orbweave"), "nix", false, Some("nix profile upgrade orbweave"));
    }

    #[test]
    fn row_6_brew_formula() {
        check(Fake::new(Os::Macos, "/opt/homebrew/Cellar/orbweave/0.4.2/bin/orbweave"), "brew", false, Some("brew upgrade orbweave"));
        check(
            Fake::new(Os::Linux, "/home/linuxbrew/.linuxbrew/Cellar/orbweave/0.4.2/bin/orbweave"),
            "brew",
            false,
            Some("brew upgrade orbweave"),
        );
    }

    #[test]
    fn row_7_brew_cask_self_updates() {
        let probe = Fake::new(Os::Macos, "/Applications/Orbweave.app/Contents/MacOS/orbweave").file("/opt/homebrew/Caskroom/orbweave");
        let install = check(probe, "brew-cask", true, Some("brew upgrade --cask orbweave"));
        assert_eq!(install.layout, Some(Kind::AppZip));
        assert_eq!(install.installed_path, Some(PathBuf::from("/Applications/Orbweave.app")));
        let custom = Fake::new(Os::Macos, "/Applications/Orbweave.app/Contents/MacOS/orbweave")
            .env("HOMEBREW_PREFIX", "/brew")
            .file("/brew/Caskroom/orbweave");
        check(custom, "brew-cask", true, Some("brew upgrade --cask orbweave"));
    }

    #[test]
    fn a_linux_cask_binary_updates_through_brew() {
        check(
            Fake::new(Os::Linux, "/home/linuxbrew/.linuxbrew/Caskroom/orbweave/0.4.2/orbweave-0.4.2-linux-x64/bin/orbweave"),
            "brew-cask",
            false,
            Some("brew upgrade --cask orbweave"),
        );
    }

    #[test]
    fn row_8_mise() {
        check(
            Fake::new(Os::Linux, "/home/me/.local/share/mise/installs/orbweave/0.4.2/bin/orbweave"),
            "mise",
            false,
            Some("mise upgrade orbweave"),
        );
        check(
            Fake::new(Os::Macos, "/data/mise/installs/orbweave/0.4.2/orbweave").env("MISE_DATA_DIR", "/data/mise"),
            "mise",
            false,
            Some("mise upgrade orbweave"),
        );
    }

    #[test]
    fn row_9_npm() {
        let npm = Some("npm install -g @pulkitxm/orbweave@latest");
        check(Fake::new(Os::Linux, "/usr/lib/node_modules/@pulkitxm/orbweave/bin/orbweave"), "npm", false, npm);
        check(
            Fake::new(Os::Windows, "C:\\Users\\me\\AppData\\Roaming\\npm\\node_modules\\@pulkitxm\\orbweave\\orbweave.exe"),
            "npm",
            false,
            npm,
        );
        check(Fake::new(Os::Macos, "/Users/me/Library/Caches/orbweave/npm/0.4.2/orbweave"), "npm", false, npm);
        check(Fake::new(Os::Windows, "C:\\Users\\me\\AppData\\Local\\orbweave\\npm\\0.4.2\\orbweave.exe"), "npm", false, npm);
    }

    #[test]
    fn row_10_pypi() {
        check(
            Fake::new(Os::Linux, "/home/me/venv/bin/orbweave").file("/home/me/venv/pyvenv.cfg"),
            "pypi",
            false,
            Some("uv tool upgrade orbweave"),
        );
        check(
            Fake::new(Os::Macos, "/Users/me/.local/share/uv/tools/orbweave/bin/orbweave"),
            "pypi",
            false,
            Some("uv tool upgrade orbweave"),
        );
        check(Fake::new(Os::Linux, "/home/me/.cache/orbweave/pypi/orbweave-0.4.2"), "pypi", false, Some("uv tool upgrade orbweave"));
    }

    #[test]
    fn row_11_cargo() {
        check(
            Fake::new(Os::Linux, "/home/me/.cargo/bin/orbweave").file("/home/me/.cargo/.crates2.json"),
            "cargo",
            false,
            Some("cargo install orbweave --locked"),
        );
        check(Fake::new(Os::Linux, "/home/me/.cargo/bin/orbweave"), "unknown", false, Some(DOWNLOAD_PAGE));
    }

    #[test]
    fn row_12_scoop() {
        check(
            Fake::new(Os::Windows, "C:\\Users\\me\\scoop\\apps\\orbweave\\current\\orbweave.exe"),
            "scoop",
            false,
            Some("scoop update orbweave"),
        );
        check(
            Fake::new(Os::Windows, "D:\\Scoop\\apps\\orbweave\\0.4.2\\orbweave.exe").env("SCOOP", "D:\\Scoop"),
            "scoop",
            false,
            Some("scoop update orbweave"),
        );
    }

    #[test]
    fn row_13_chocolatey() {
        let root = "C:\\ProgramData\\chocolatey";
        let marker = PathBuf::from(root).join("lib").join("orbweave");
        let probe = Fake::new(Os::Windows, "C:\\ProgramData\\chocolatey\\lib\\orbweave\\tools\\orbweave.exe")
            .env("ChocolateyInstall", root)
            .file(&marker.to_string_lossy());
        check(probe, "choco", false, Some("choco upgrade orbweave -y"));
    }

    #[test]
    fn row_14_winget() {
        let probe = Fake::new(Os::Windows, "C:\\Users\\me\\AppData\\Local\\Microsoft\\WinGet\\Packages\\Pulkitxm.Orbweave_x\\orbweave.exe")
            .env("LOCALAPPDATA", "C:\\Users\\me\\AppData\\Local");
        check(probe, "winget", false, Some("winget upgrade --id Pulkitxm.Orbweave"));
    }

    #[test]
    fn row_15_dpkg_and_pacman() {
        let apt = Fake::new(Os::Linux, "/usr/bin/orbweave")
            .content("/var/lib/dpkg/info/orbweave.list", "/.\n/usr\n/usr/bin\n/usr/bin/orbweave\n");
        check(apt, "apt", false, Some("sudo apt install --only-upgrade orbweave"));
        let aur = Fake::new(Os::Linux, "/usr/bin/orbweave")
            .dir("/var/lib/pacman/local", &["glibc-2.40-1", "orbweave-bin-0.4.2-1"])
            .content("/var/lib/pacman/local/orbweave-bin-0.4.2-1/files", "%FILES%\nusr/\nusr/bin/\nusr/bin/orbweave\n");
        check(aur, "aur", false, Some("yay -Syu orbweave-bin"));
        let unrelated = Fake::new(Os::Linux, "/usr/bin/orbweave").content("/var/lib/dpkg/info/orbweave.list", "/usr/bin/other\n");
        check(unrelated, "unknown", false, Some(DOWNLOAD_PAGE));
    }

    #[test]
    fn row_16_macos_bundle_is_direct() {
        let install = check(Fake::new(Os::Macos, "/Applications/Orbweave.app/Contents/MacOS/orbweave"), "direct", true, None);
        assert_eq!(install.layout, Some(Kind::AppZip));
        assert_eq!(install.reason, None);
        let user = check(Fake::new(Os::Macos, "/Users/me/Applications/Orbweave.app/Contents/MacOS/orbweave"), "direct", true, None);
        assert_eq!(user.installed_path, Some(PathBuf::from("/Users/me/Applications/Orbweave.app")));
    }

    #[test]
    fn row_17_receipts_on_windows_and_linux() {
        let exe = "C:\\Users\\me\\AppData\\Local\\Programs\\Orbweave\\orbweave.exe";
        let receipt = PathBuf::from(exe).parent().unwrap().join("install.json");
        let probe = Fake::new(Os::Windows, exe)
            .content(&receipt.to_string_lossy(), r#"{"schema":1,"source":"direct","layout":"msi","channel":"beta"}"#);
        let install = check(probe, "direct", true, None);
        assert_eq!(install.layout, Some(Kind::Msi));
        assert_eq!(install.receipt_channel, Some(Channel::Beta));
        let linux = Fake::new(Os::Linux, LINUX_BIN)
            .content("/home/me/.local/share/orbweave/bin/install.json", r#"{"schema":1,"source":"direct","layout":"bin"}"#);
        let install = check(linux, "direct", true, None);
        assert_eq!(install.layout, Some(Kind::Bin));
        assert_eq!(install.installed_path, Some(PathBuf::from(LINUX_BIN)));
        let wrong = Fake::new(Os::Linux, LINUX_BIN)
            .content("/home/me/.local/share/orbweave/bin/install.json", r#"{"schema":2,"source":"direct","layout":"bin"}"#);
        check(wrong, "unknown", false, Some(DOWNLOAD_PAGE));
    }

    #[test]
    fn row_18_anything_else_is_unknown() {
        let install = check(Fake::new(Os::Linux, "/opt/somewhere/orbweave"), "unknown", false, Some(DOWNLOAD_PAGE));
        assert_eq!(install.reason, Some(BlockedReason::Managed));
        check(Fake::new(Os::Macos, "/Users/me/bin/orbweave"), "unknown", false, Some(DOWNLOAD_PAGE));
    }

    #[test]
    fn the_first_match_wins() {
        let probe = Fake::new(Os::Linux, "/nix/store/x/node_modules/orbweave").env("SNAP_NAME", "orbweave");
        check(probe, "snap", false, Some("sudo snap refresh orbweave"));
    }

    #[test]
    fn unwritable_translocated_and_read_only_installs_check_only() {
        let denied = Fake::new(Os::Macos, "/Applications/Orbweave.app/Contents/MacOS/orbweave").access(Access::Denied);
        let install = check(denied, "direct", false, Some(DOWNLOAD_PAGE));
        assert_eq!(install.reason, Some(BlockedReason::NotWritable));
        let dmg = Fake::new(Os::Macos, "/Volumes/Orbweave/Orbweave.app/Contents/MacOS/orbweave").access(Access::ReadOnly);
        assert_eq!(detect(&dmg).reason, Some(BlockedReason::ReadOnly));
        let moved = Fake::new(Os::Macos, "/private/var/folders/x/AppTranslocation/ABC/d/Orbweave.app/Contents/MacOS/orbweave");
        let install = detect(&moved);
        assert_eq!(install.reason, Some(BlockedReason::Translocated));
        assert!(!install.self_update);
    }

    #[test]
    fn status_serialization_hides_internal_fields() {
        let install = detect(&Fake::new(Os::Macos, "/Applications/Orbweave.app/Contents/MacOS/orbweave"));
        let value = serde_json::to_value(&install).unwrap();
        assert_eq!(value, serde_json::json!({"source": "direct", "self_update": true, "command": null, "reason": null}));
    }
}
