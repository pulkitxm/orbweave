pub fn same_site_name(policy: Option<&str>) -> Option<String> {
    let policy = policy?;
    let name = if policy.eq_ignore_ascii_case("lax") {
        "Lax"
    } else if policy.eq_ignore_ascii_case("strict") {
        "Strict"
    } else if policy.eq_ignore_ascii_case("none") {
        "None"
    } else {
        return None;
    };
    Some(name.to_string())
}

pub fn same_site_property(same_site: Option<&str>) -> Option<&'static str> {
    let same_site = same_site?;
    if same_site.eq_ignore_ascii_case("lax") {
        Some("lax")
    } else if same_site.eq_ignore_ascii_case("strict") {
        Some("strict")
    } else if same_site.eq_ignore_ascii_case("none") {
        Some("none")
    } else {
        None
    }
}

pub fn cookie_path(path: &str) -> &str {
    if path.is_empty() { "/" } else { path }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_site_names_are_canonical() {
        assert_eq!(same_site_name(Some("lax")).as_deref(), Some("Lax"));
        assert_eq!(same_site_name(Some("STRICT")).as_deref(), Some("Strict"));
        assert_eq!(same_site_name(Some("none")).as_deref(), Some("None"));
        assert_eq!(same_site_name(Some("weird")), None);
        assert_eq!(same_site_name(None), None);
    }

    #[test]
    fn same_site_properties_are_lowercase() {
        assert_eq!(same_site_property(Some("Lax")), Some("lax"));
        assert_eq!(same_site_property(Some("Strict")), Some("strict"));
        assert_eq!(same_site_property(Some("None")), Some("none"));
        assert_eq!(same_site_property(Some("")), None);
        assert_eq!(same_site_property(None), None);
    }

    #[test]
    fn empty_paths_become_root() {
        assert_eq!(cookie_path(""), "/");
        assert_eq!(cookie_path("/a"), "/a");
    }
}
