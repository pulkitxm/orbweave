pub mod apply;
pub mod commands;
pub mod disk;
pub mod download;
pub mod keys;
pub mod manifest;
pub mod policy;
pub mod schedule;
pub mod service;
pub mod source;
pub mod state;
pub mod time;
pub mod version;

use manifest::{Channel, Target};
use time::Timestamp;

pub const BASE_URL: &str = "https://orbweave.pulkit.page/api/v1/update/";
pub const BASE_OVERRIDE_ENV: &str = "ORBWEAVE_UPDATE_BASE";
pub const OUTDATED_AFTER_DAYS: i64 = 56;

pub fn base_url() -> String {
    std::env::var(BASE_OVERRIDE_ENV).ok().filter(|b| b.starts_with("https://")).unwrap_or_else(|| BASE_URL.to_string())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Running {
    pub version: String,
    pub build: u64,
    pub channel: Channel,
    pub target: Target,
    pub install_source: Option<String>,
    pub built_at: Option<Timestamp>,
}

impl Running {
    pub fn from_build_env(
        version: &str,
        build: Option<&str>,
        channel: Option<&str>,
        install_source: Option<&str>,
        built_at: Option<&str>,
    ) -> Running {
        let build_number = build.and_then(|b| b.trim().parse::<u64>().ok());
        let install_source = match (build_number, install_source.filter(|s| !s.is_empty())) {
            (_, Some(source)) => Some(source.to_string()),
            (None, None) => Some("source".to_string()),
            (Some(_), None) => None,
        };
        Running {
            version: version.to_string(),
            build: build_number.unwrap_or(0),
            channel: channel.and_then(Channel::parse).unwrap_or(Channel::Stable),
            target: Target::current(),
            install_source,
            built_at: built_at.and_then(|t| t.trim().parse::<i64>().ok().map(Timestamp).or_else(|| Timestamp::parse(t.trim()))),
        }
    }

    pub fn current() -> Running {
        Running::from_build_env(
            env!("CARGO_PKG_VERSION"),
            option_env!("ORBWEAVE_BUILD"),
            option_env!("ORBWEAVE_CHANNEL"),
            option_env!("ORBWEAVE_INSTALL_SOURCE"),
            option_env!("ORBWEAVE_BUILD_TIME"),
        )
    }

    pub fn user_agent(&self, channel: Channel) -> String {
        format!("orbweave/{} ({}; {}; {})", self.version, self.target.os().as_str(), self.target.arch(), channel.as_str())
    }

    pub fn outdated(&self, now: Timestamp) -> bool {
        self.built_at.is_some_and(|built| now.secs() - built.secs() > OUTDATED_AFTER_DAYS * time::DAY)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unset_build_env_means_a_source_build_on_stable() {
        let running = Running::from_build_env("0.1.0", None, None, None, None);
        assert_eq!(running.build, 0);
        assert_eq!(running.channel, Channel::Stable);
        assert_eq!(running.install_source.as_deref(), Some("source"));
    }

    #[test]
    fn package_builds_without_a_build_number_keep_their_install_source() {
        let nix = Running::from_build_env("0.1.0", None, None, Some("nix"), None);
        assert_eq!(nix.build, 0);
        assert_eq!(nix.install_source.as_deref(), Some("nix"));
        let empty = Running::from_build_env("0.1.0", None, None, Some(""), None);
        assert_eq!(empty.install_source.as_deref(), Some("source"));
    }

    #[test]
    fn release_builds_read_their_numbers() {
        let running = Running::from_build_env("0.4.2-beta.1", Some("42"), Some("beta"), Some("snap"), Some("2026-12-24T10:00:00Z"));
        assert_eq!(running.build, 42);
        assert_eq!(running.channel, Channel::Beta);
        assert_eq!(running.install_source.as_deref(), Some("snap"));
        assert!(running.outdated(Timestamp::parse("2027-03-01T00:00:00Z").unwrap()));
        assert!(!running.outdated(Timestamp::parse("2027-01-01T00:00:00Z").unwrap()));
        let direct = Running::from_build_env("0.4.2", Some("42"), Some("stable"), None, Some("1798106400"));
        assert_eq!(direct.install_source, None);
        assert_eq!(direct.built_at, Some(Timestamp(1_798_106_400)));
    }

    #[test]
    fn user_agent_names_only_version_os_arch_and_channel() {
        let running = Running::from_build_env("0.4.2", Some("42"), None, None, None);
        let ua = running.user_agent(Channel::Nightly);
        assert!(ua.starts_with("orbweave/0.4.2 ("));
        assert!(ua.ends_with("; nightly)"));
        assert_eq!(ua.matches(';').count(), 2);
    }

    #[test]
    fn base_url_is_the_site_api() {
        assert!(BASE_URL.starts_with("https://orbweave.pulkit.page/api/v1/update/"));
        assert_eq!(download::manifest_url(BASE_URL, Channel::Beta), "https://orbweave.pulkit.page/api/v1/update/manifest/beta.json");
    }
}
