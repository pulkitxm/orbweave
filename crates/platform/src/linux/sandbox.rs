use std::path::Path;
use std::process::{Command, Stdio};

const DISABLE_VARIABLE: &str = "WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS";
const CONTAINER_MARKERS: [&str; 2] = ["/.dockerenv", "/run/.containerenv"];
const FLATPAK_MARKER: &str = "/.flatpak-info";

pub(crate) fn in_container(container_variable: Option<&str>, exists: impl Fn(&Path) -> bool) -> bool {
    !exists(Path::new(FLATPAK_MARKER))
        && (container_variable.is_some_and(|value| !value.is_empty()) || CONTAINER_MARKERS.iter().any(|marker| exists(Path::new(marker))))
}

fn namespaces_work() -> bool {
    Command::new("bwrap")
        .args(["--ro-bind", "/", "/", "--unshare-user", "--unshare-pid", "--unshare-net", "--die-with-parent", "true"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

pub(crate) fn prepare() {
    if std::env::var_os(DISABLE_VARIABLE).is_some() {
        return;
    }
    let container = std::env::var("container").ok();
    if !in_container(container.as_deref(), Path::exists) || namespaces_work() {
        return;
    }
    eprintln!(
        "orbweave-platform: user namespaces are blocked in this container, so the web content sandbox is off and the container is the boundary"
    );
    unsafe { std::env::set_var(DISABLE_VARIABLE, "1") };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn containers_are_found_by_variable_or_marker_file() {
        assert!(in_container(Some("oci"), |_| false));
        assert!(in_container(Some("podman"), |_| false));
        assert!(!in_container(Some(""), |_| false));
        assert!(!in_container(None, |_| false));
        assert!(in_container(None, |path| path == Path::new("/.dockerenv")));
        assert!(in_container(None, |path| path == Path::new("/run/.containerenv")));
        assert!(!in_container(None, |path| path == Path::new("/etc/hostname")));
    }

    #[test]
    fn flatpak_keeps_the_sandbox_webkit_sets_up_there() {
        assert!(!in_container(Some("flatpak"), |path| path == Path::new(FLATPAK_MARKER)));
    }
}
