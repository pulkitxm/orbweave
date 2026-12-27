use std::collections::BTreeMap;

use crate::settings_page::{origin_host, secure_page};
use crate::space_policy::site_key;
use crate::state::Space;

pub type Answers = BTreeMap<String, bool>;

pub const KEPT_KINDS: &[&str] = &[
    "camera",
    "microphone",
    "geolocation",
    "notifications",
    "clipboard-read",
    "pointer_lock",
    "device_info",
    "media_key_system",
    "sensors",
    "local-fonts",
    "midi-sysex",
    "window-management",
    "autoplay",
];

pub fn kinds_of(asked: &str) -> Vec<&str> {
    match asked {
        "camera_and_microphone" => vec!["camera", "microphone"],
        other => vec![other],
    }
}

pub fn can_keep(asked: &str) -> bool {
    kinds_of(asked).iter().all(|kind| KEPT_KINDS.contains(kind))
}

pub fn secure_origin(url: &str) -> Option<String> {
    let (scheme, rest) = url.trim().split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host).to_ascii_lowercase();
    let default_port = if scheme == "https" { ":443" } else { ":80" };
    let origin = format!("{scheme}://{}", host.strip_suffix(default_port).unwrap_or(&host));
    (!origin_host(&origin).is_empty() && secure_page(&origin)).then_some(origin)
}

pub fn origin_named(site: &str) -> Option<String> {
    let site = site.trim();
    if site.contains("://") { secure_origin(site) } else { secure_origin(&format!("https://{site}")) }
}

pub fn answer_for(answers: &Answers, asked: &str) -> Option<bool> {
    let kinds = kinds_of(asked);
    let found: Vec<Option<bool>> = kinds.iter().map(|kind| answers.get(*kind).copied()).collect();
    if found.contains(&Some(false)) {
        return Some(false);
    }
    found.iter().all(|answer| *answer == Some(true)).then_some(true)
}

impl Space {
    pub fn keeps_answers(&self, origin: &str, asked: &str) -> bool {
        !self.ephemeral && can_keep(asked) && secure_origin(origin).is_some()
    }

    pub fn site_permission(&self, origin: &str, asked: &str) -> Option<bool> {
        if !self.keeps_answers(origin, asked) {
            return None;
        }
        self.site_permissions.get(&secure_origin(origin)?).and_then(|answers| answer_for(answers, asked))
    }

    pub fn remember_permission(&mut self, origin: &str, asked: &str, allow: bool) -> bool {
        if !self.keeps_answers(origin, asked) {
            return false;
        }
        let Some(origin) = secure_origin(origin) else {
            return false;
        };
        let answers = self.site_permissions.entry(origin).or_default();
        answers.extend(kinds_of(asked).into_iter().map(|kind| (kind.to_owned(), allow)));
        true
    }

    pub fn kept_answers(&self) -> BTreeMap<String, Answers> {
        let usable = |(origin, _): &(&String, &Answers)| !self.ephemeral && secure_origin(origin).as_ref() == Some(*origin);
        self.site_permissions
            .iter()
            .filter(usable)
            .map(|(origin, answers)| {
                let known = answers.iter().filter(|(kind, _)| KEPT_KINDS.contains(&kind.as_str()));
                (origin.clone(), known.map(|(kind, allow)| (kind.clone(), *allow)).collect::<Answers>())
            })
            .filter(|(_, answers)| !answers.is_empty())
            .collect()
    }

    pub fn permissions_of(&self, origin: &str) -> Answers {
        secure_origin(origin).and_then(|origin| self.kept_answers().remove(&origin)).unwrap_or_default()
    }

    pub fn forget_answers(&mut self, origin: &str, asked: Option<&str>) -> usize {
        let Some(origin) = secure_origin(origin) else {
            return 0;
        };
        let Some(answers) = self.site_permissions.get_mut(&origin) else {
            return 0;
        };
        let before = answers.len();
        answers.retain(|kind, _| asked.is_some_and(|asked| !kinds_of(asked).contains(&kind.as_str())));
        let removed = before - answers.len();
        if answers.is_empty() {
            self.site_permissions.remove(&origin);
        }
        removed
    }

    pub fn forget_permissions(&mut self, site: Option<&str>) -> usize {
        let count = |all: &BTreeMap<String, Answers>| all.values().map(BTreeMap::len).sum::<usize>();
        let before = count(&self.site_permissions);
        self.site_permissions.retain(|origin, _| site.is_some_and(|site| site_key(origin) != site_key(site)));
        before - count(&self.site_permissions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn space() -> Space {
        Space::new("Work", "")
    }

    #[test]
    fn only_secure_origins_have_a_name_to_keep_an_answer_under() {
        for (url, origin) in [
            ("https://Meet.test/room?x=1", Some("https://meet.test")),
            ("https://meet.test:443", Some("https://meet.test")),
            ("https://meet.test:8443/", Some("https://meet.test:8443")),
            ("https://ada@meet.test/", Some("https://meet.test")),
            ("http://127.0.0.1:8080/a", Some("http://127.0.0.1:8080")),
            ("http://localhost/", Some("http://localhost")),
            ("http://meet.test/", None),
            ("https://", None),
            ("file:///tmp/a.html", None),
            ("about:blank", None),
            ("null", None),
            ("", None),
        ] {
            assert_eq!(secure_origin(url).as_deref(), origin, "{url}");
        }
        assert_eq!(origin_named("meet.test").as_deref(), Some("https://meet.test"));
        assert_eq!(origin_named("http://meet.test"), None);
    }

    #[test]
    fn an_answer_belongs_to_the_exact_origin() {
        let mut space = space();
        assert!(space.remember_permission("https://meet.test", "camera", true));
        assert_eq!(space.site_permission("https://meet.test/room", "camera"), Some(true));
        for other in ["https://meet.test:8443", "http://meet.test", "https://www.meet.test", "https://a.meet.test", "https://other.test"] {
            assert_eq!(space.site_permission(other, "camera"), None, "{other}");
        }
        assert_eq!(space.site_permission("https://meet.test", "microphone"), None);
    }

    #[test]
    fn insecure_sites_private_spaces_and_the_screen_keep_nothing() {
        let mut space = space();
        assert!(!space.remember_permission("http://meet.test", "camera", true));
        for kind in ["screen", "storage_access", "file-system", "other", "unknown"] {
            assert!(!space.remember_permission("https://meet.test", kind, true), "{kind}");
        }
        assert!(space.site_permissions.is_empty());
        space.remember_permission("https://meet.test", "camera", true);
        space.ephemeral = true;
        assert!(!space.remember_permission("https://meet.test", "microphone", true));
        assert_eq!(space.site_permission("https://meet.test", "camera"), None);
        assert!(space.kept_answers().is_empty());
    }

    #[test]
    fn a_question_about_two_devices_needs_an_answer_for_both() {
        let mut space = space();
        let both = |space: &Space| space.site_permission("https://meet.test", "camera_and_microphone");
        space.remember_permission("https://meet.test", "camera", true);
        assert_eq!(both(&space), None);
        space.remember_permission("https://meet.test", "microphone", false);
        assert_eq!(both(&space), Some(false));
        space.remember_permission("https://meet.test", "camera_and_microphone", true);
        assert_eq!(both(&space), Some(true));
        assert_eq!(space.site_permission("https://meet.test", "microphone"), Some(true));
    }

    #[test]
    fn answers_are_forgotten_one_by_one_by_origin_or_by_site() {
        let mut space = space();
        for origin in ["https://meet.test", "https://meet.test:8443", "https://other.test"] {
            space.remember_permission(origin, "camera_and_microphone", true);
        }
        assert_eq!(space.forget_answers("https://meet.test", Some("camera")), 1);
        assert_eq!(space.permissions_of("https://meet.test"), Answers::from([("microphone".into(), true)]));
        assert_eq!(space.forget_answers("https://meet.test/x", None), 1);
        assert!(!space.site_permissions.contains_key("https://meet.test"));
        assert_eq!(space.forget_permissions(Some("https://meet.test/room")), 2);
        assert_eq!(space.forget_permissions(None), 2);
        assert_eq!(space.forget_answers("https://other.test", None), 0);
    }

    #[test]
    fn answers_saved_for_sites_that_cannot_keep_one_are_not_shown() {
        let mut space = space();
        space.site_permissions.insert("http://meet.test".into(), Answers::from([("camera".into(), true)]));
        space.site_permissions.insert("https://meet.test".into(), Answers::from([("screen".into(), true)]));
        assert!(space.kept_answers().is_empty());
        assert_eq!(space.site_permission("http://meet.test", "camera"), None);
    }
}
