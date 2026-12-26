use crate::default_browser::{APP_ID, APP_NAME, APP_SUMMARY};

const COMPANY: &str = "Pulkit";
const CLIENT: &str = r"Clients\StartMenuInternet\Orbweave";
const CLIENTS: &str = r"Clients\StartMenuInternet";
const REGISTERED: &str = "RegisteredApplications";
const URL_CLASS: &str = "OrbweaveURL";
const PAGE_CLASS: &str = "OrbweaveHTML";
const IMAGE_CLASS: &str = "OrbweaveImage";
const PDF_CLASS: &str = "OrbweavePDF";

const CLASSES: [(&str, &str); 4] = [
    (URL_CLASS, "Orbweave Link"),
    (PAGE_CLASS, "Orbweave Web Page"),
    (IMAGE_CLASS, "Orbweave Image"),
    (PDF_CLASS, "Orbweave PDF Document"),
];

pub(crate) const SCHEMES: [&str; 2] = ["http", "https"];

pub(crate) const EXTENSIONS: [(&str, &str); 6] = [
    (".html", PAGE_CLASS),
    (".htm", PAGE_CLASS),
    (".xhtml", PAGE_CLASS),
    (".svg", IMAGE_CLASS),
    (".webp", IMAGE_CLASS),
    (".pdf", PDF_CLASS),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub key: String,
    pub name: &'static str,
    pub value: String,
}

fn entry(key: impl Into<String>, name: &'static str, value: impl Into<String>) -> Entry {
    Entry { key: key.into(), name, value: value.into() }
}

fn open_with(extension: &str) -> String {
    format!(r"Classes\{extension}\OpenWithProgids")
}

pub(crate) fn icon(exe: &str) -> String {
    format!("{exe},0")
}

pub(crate) fn entries(exe: &str) -> Vec<Entry> {
    let icon = icon(exe);
    let command = format!("\"{exe}\" \"%1\"");
    let capabilities = format!(r"{CLIENT}\Capabilities");
    let mut all = Vec::new();
    for (class, title) in CLASSES {
        let class = format!(r"Classes\{class}");
        let application = format!(r"{class}\Application");
        all.extend([
            entry(&class, "", title),
            entry(&class, "AppUserModelId", APP_ID),
            entry(&application, "AppUserModelId", APP_ID),
            entry(&application, "ApplicationName", APP_NAME),
            entry(&application, "ApplicationDescription", APP_SUMMARY),
            entry(&application, "ApplicationCompany", COMPANY),
            entry(&application, "ApplicationIcon", &icon),
            entry(format!(r"{class}\DefaultIcon"), "", &icon),
            entry(format!(r"{class}\shell\open\command"), "", &command),
        ]);
    }
    all.push(entry(format!(r"Classes\{URL_CLASS}"), "URL Protocol", ""));
    all.extend(EXTENSIONS.map(|(extension, class)| entry(open_with(extension), class, "")));
    all.push(entry(format!(r"Classes\AppUserModelId\{APP_ID}"), "DisplayName", APP_NAME));
    all.extend([
        entry(CLIENT, "", APP_NAME),
        entry(format!(r"{CLIENT}\DefaultIcon"), "", &icon),
        entry(format!(r"{CLIENT}\shell\open\command"), "", format!("\"{exe}\"")),
        entry(&capabilities, "ApplicationName", APP_NAME),
        entry(&capabilities, "ApplicationDescription", APP_SUMMARY),
        entry(&capabilities, "ApplicationIcon", &icon),
        entry(format!(r"{capabilities}\StartMenu"), "StartMenuInternet", APP_NAME),
    ]);
    all.extend(SCHEMES.map(|scheme| entry(format!(r"{capabilities}\URLAssociations"), scheme, URL_CLASS)));
    all.extend(EXTENSIONS.map(|(extension, class)| entry(format!(r"{capabilities}\FileAssociations"), extension, class)));
    all.push(entry(REGISTERED, APP_NAME, format!(r"Software\{capabilities}")));
    all
}

pub(crate) fn own_trees() -> Vec<String> {
    let classes = CLASSES.iter().map(|(class, _)| format!(r"Classes\{class}"));
    classes.chain([format!(r"Classes\AppUserModelId\{APP_ID}"), CLIENT.to_string()]).collect()
}

pub(crate) fn shared_values() -> Vec<(String, &'static str)> {
    let lists = EXTENSIONS.map(|(extension, class)| (open_with(extension), class));
    lists.into_iter().chain([(REGISTERED.to_string(), APP_NAME)]).collect()
}

pub(crate) fn keys_to_prune() -> Vec<String> {
    let lists = EXTENSIONS.iter().flat_map(|(extension, _)| [open_with(extension), format!(r"Classes\{extension}")]);
    lists.chain([r"Classes\AppUserModelId".to_string(), CLIENTS.to_string()]).collect()
}

pub(crate) fn is_own_class(class: &str) -> bool {
    CLASSES.iter().any(|(own, _)| own.eq_ignore_ascii_case(class))
}

pub(crate) fn lasting_exe(exe: &str, exists: impl Fn(&str) -> bool) -> String {
    let exe = exe.strip_prefix(r"\\?\").filter(|rest| !rest.starts_with("UNC\\")).unwrap_or(exe);
    let lower = exe.to_ascii_lowercase();
    let scoop = r"\apps\orbweave\";
    let choco = r"\lib\orbweave\tools\";
    let lasting = if let Some(at) = lower.find(scoop) {
        let (head, tail) = exe.split_at(at + scoop.len());
        tail.split_once('\\').map(|(_, file)| format!(r"{head}current\{file}"))
    } else {
        lower.find(choco).map(|at| format!(r"{}\bin\orbweave.exe", &exe[..at]))
    };
    lasting.filter(|path| exists(path)).unwrap_or_else(|| exe.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXE: &str = r"C:\Users\Ada Test\AppData\Local\Programs\Orbweave\orbweave.exe";

    fn value(key: &str, name: &str) -> Option<String> {
        entries(EXE).into_iter().find(|entry| entry.key == key && entry.name == name).map(|entry| entry.value)
    }

    #[test]
    fn windows_finds_the_capabilities_of_every_kind() {
        assert_eq!(
            value("RegisteredApplications", "Orbweave").as_deref(),
            Some(r"Software\Clients\StartMenuInternet\Orbweave\Capabilities")
        );
        let capabilities = r"Clients\StartMenuInternet\Orbweave\Capabilities";
        for scheme in SCHEMES {
            assert_eq!(value(&format!(r"{capabilities}\URLAssociations"), scheme).as_deref(), Some("OrbweaveURL"));
        }
        for extension in [".html", ".htm", ".xhtml", ".svg", ".webp", ".pdf"] {
            let class = value(&format!(r"{capabilities}\FileAssociations"), extension).expect("a class");
            assert!(is_own_class(&class));
            assert_eq!(
                value(&format!(r"Classes\{extension}\OpenWithProgids"), CLASSES.iter().find(|c| c.0 == class).unwrap().0).as_deref(),
                Some("")
            );
        }
    }

    #[test]
    fn every_class_has_a_name_an_icon_and_a_quoted_command() {
        for (class, title) in CLASSES {
            let key = format!(r"Classes\{class}");
            assert_eq!(value(&key, "").as_deref(), Some(title));
            assert_eq!(value(&format!(r"{key}\DefaultIcon"), ""), Some(format!("{EXE},0")));
            assert_eq!(value(&format!(r"{key}\shell\open\command"), ""), Some(format!("\"{EXE}\" \"%1\"")));
        }
        assert_eq!(value(r"Classes\OrbweaveURL", "URL Protocol").as_deref(), Some(""));
        assert_eq!(value(r"Classes\OrbweaveHTML", "URL Protocol"), None);
    }

    #[test]
    fn removal_covers_every_entry() {
        let (trees, values) = (own_trees(), shared_values());
        for entry in entries(EXE) {
            let in_tree = trees.iter().any(|tree| entry.key == *tree || entry.key.starts_with(&format!(r"{tree}\")));
            let listed = values.iter().any(|(key, name)| *key == entry.key && *name == entry.name);
            assert!(in_tree != listed, "{entry:?}");
        }
        assert!(!keys_to_prune().iter().any(|key| key == REGISTERED));
    }

    #[test]
    fn uninstallers_remove_the_entries() {
        let scoop = include_str!("../../../../packaging/scoop/orbweave.json");
        let choco = include_str!("../../../../packaging/chocolatey/tools/chocolateyuninstall.ps1");
        let installer = include_str!("../../../../packaging/windows/orbweave.wxs");
        for script in [scoop, choco, installer] {
            assert!(script.contains("default browser remove"));
        }
        assert!(installer.contains(&format!("Key=\"System.AppUserModel.ID\" Value=\"{APP_ID}\"")));
    }

    #[test]
    fn package_managers_get_the_path_that_survives_an_update() {
        let scoop = r"C:\Users\ada\scoop\apps\orbweave\0.1.3\orbweave.exe";
        assert_eq!(lasting_exe(scoop, |_| true), r"C:\Users\ada\scoop\apps\orbweave\current\orbweave.exe");
        assert_eq!(lasting_exe(scoop, |_| false), scoop);
        let choco = r"C:\ProgramData\chocolatey\lib\orbweave\tools\orbweave-0.1.3-windows-x64\orbweave.exe";
        assert_eq!(lasting_exe(choco, |_| true), r"C:\ProgramData\chocolatey\bin\orbweave.exe");
        assert_eq!(lasting_exe(&format!(r"\\?\{EXE}"), |_| true), EXE);
        assert_eq!(lasting_exe(r"\\?\UNC\host\share\orbweave.exe", |_| true), r"\\?\UNC\host\share\orbweave.exe");
    }
}
