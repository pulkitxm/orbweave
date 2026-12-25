use serde_json::{Value, json};

use crate::slices::env::NativeEmulation;

const INTERNET_ZONE: u32 = 3;
pub const ZONE_IDENTIFIER: &str = "[ZoneTransfer]\r\nZoneId=3\r\n";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Emulation {
    dark: Option<bool>,
    reduced_motion: Option<bool>,
    print: bool,
    user_agent: String,
    device_scale: Option<f64>,
    scripts_off: bool,
}

impl Emulation {
    pub fn merge(&mut self, change: &NativeEmulation) -> Vec<&'static str> {
        let mut unsupported = Vec::new();
        if change.reset_appearance {
            self.dark = None;
            self.reduced_motion = None;
            self.device_scale = None;
        }
        self.dark = change.dark.or(self.dark);
        self.reduced_motion = change.reduced_motion.or(self.reduced_motion);
        self.print = change.print.unwrap_or(self.print);
        if let Some(agent) = &change.user_agent {
            if agent.contains(char::is_control) {
                unsupported.push("userAgent");
            } else {
                self.user_agent.clone_from(agent);
            }
        }
        if let Some(scale) = change.device_scale {
            self.device_scale = (scale.is_finite() && scale > 0.0).then_some(scale);
        }
        if let Some(enabled) = change.javascript {
            self.scripts_off = !enabled;
        }
        unsupported
    }

    fn media(&self) -> Value {
        let scheme = self.dark.map_or("", |dark| if dark { "dark" } else { "light" });
        let motion = self.reduced_motion.map_or("", |reduced| if reduced { "reduce" } else { "no-preference" });
        json!({
            "media": if self.print { "print" } else { "" },
            "features": [
                { "name": "prefers-color-scheme", "value": scheme },
                { "name": "prefers-reduced-motion", "value": motion },
            ],
        })
    }

    pub fn calls_after(&self, applied: &Self) -> Vec<(&'static str, Value)> {
        let mut calls = Vec::new();
        if self.media() != applied.media() {
            calls.push(("Emulation.setEmulatedMedia", self.media()));
        }
        if self.user_agent != applied.user_agent {
            calls.push(("Emulation.setUserAgentOverride", json!({ "userAgent": self.user_agent })));
        }
        if self.device_scale != applied.device_scale {
            calls.push(match self.device_scale {
                Some(scale) => {
                    ("Emulation.setDeviceMetricsOverride", json!({ "width": 0, "height": 0, "deviceScaleFactor": scale, "mobile": false }))
                }
                None => ("Emulation.clearDeviceMetricsOverride", json!({})),
            });
        }
        if self.scripts_off != applied.scripts_off {
            calls.push(("Emulation.setScriptExecutionDisabled", json!({ "value": self.scripts_off })));
        }
        calls
    }
}

pub fn marked_as_downloaded(stream: &str) -> bool {
    stream.lines().any(|line| {
        line.split_once('=').is_some_and(|(name, zone)| {
            name.trim().eq_ignore_ascii_case("ZoneId") && zone.trim().parse::<u32>().is_ok_and(|zone| zone >= INTERNET_ZONE)
        })
    })
}

pub fn fixed_units<const N: usize>(text: &str) -> [u16; N] {
    let mut units = [0; N];
    let mut length = 0;
    let mut buffer = [0; 2];
    for character in text.chars() {
        let encoded = character.encode_utf16(&mut buffer);
        if length + encoded.len() >= N {
            break;
        }
        units[length..length + encoded.len()].copy_from_slice(encoded);
        length += encoded.len();
    }
    units
}

pub fn balloon_text<'a>(title: &'a str, body: &'a str) -> (&'a str, &'a str) {
    if body.trim().is_empty() { ("orbweave", title) } else { (title, body) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn everything() -> NativeEmulation {
        NativeEmulation {
            dark: Some(true),
            reduced_motion: Some(true),
            user_agent: Some("Example/1.0".into()),
            print: Some(true),
            device_scale: Some(2.0),
            javascript: Some(false),
            ..NativeEmulation::default()
        }
    }

    fn methods(calls: &[(&'static str, Value)]) -> Vec<&'static str> {
        calls.iter().map(|(method, _)| *method).collect()
    }

    #[test]
    fn every_setting_becomes_one_call() {
        let mut wanted = Emulation::default();
        assert!(wanted.merge(&everything()).is_empty());
        let calls = wanted.calls_after(&Emulation::default());
        assert_eq!(
            calls,
            vec![
                (
                    "Emulation.setEmulatedMedia",
                    json!({ "media": "print", "features": [
                        { "name": "prefers-color-scheme", "value": "dark" },
                        { "name": "prefers-reduced-motion", "value": "reduce" },
                    ] }),
                ),
                ("Emulation.setUserAgentOverride", json!({ "userAgent": "Example/1.0" })),
                ("Emulation.setDeviceMetricsOverride", json!({ "width": 0, "height": 0, "deviceScaleFactor": 2.0, "mobile": false })),
                ("Emulation.setScriptExecutionDisabled", json!({ "value": true })),
            ]
        );
    }

    #[test]
    fn only_changes_are_sent_and_earlier_settings_stay() {
        let mut wanted = Emulation::default();
        wanted.merge(&everything());
        let applied = wanted.clone();
        assert!(wanted.merge(&NativeEmulation::default()).is_empty());
        assert!(wanted.calls_after(&applied).is_empty());
        wanted.merge(&NativeEmulation { print: Some(false), ..NativeEmulation::default() });
        let calls = wanted.calls_after(&applied);
        assert_eq!(methods(&calls), ["Emulation.setEmulatedMedia"]);
        assert_eq!(calls[0].1["media"], "");
        assert_eq!(calls[0].1["features"][0]["value"], "dark");
    }

    #[test]
    fn a_reset_clears_every_override() {
        let mut wanted = Emulation::default();
        wanted.merge(&everything());
        let applied = wanted.clone();
        wanted.merge(&NativeEmulation {
            reset_appearance: true,
            user_agent: Some(String::new()),
            print: Some(false),
            javascript: Some(true),
            ..NativeEmulation::default()
        });
        assert_eq!(wanted, Emulation::default());
        let calls = wanted.calls_after(&applied);
        assert_eq!(
            methods(&calls),
            [
                "Emulation.setEmulatedMedia",
                "Emulation.setUserAgentOverride",
                "Emulation.clearDeviceMetricsOverride",
                "Emulation.setScriptExecutionDisabled",
            ]
        );
        assert_eq!(calls[0].1["features"][1]["value"], "");
        assert_eq!(calls[1].1["userAgent"], "");
        assert_eq!(calls[3].1["value"], false);
    }

    #[test]
    fn a_reset_can_set_a_new_value_at_once() {
        let mut wanted = Emulation::default();
        wanted.merge(&everything());
        wanted.merge(&NativeEmulation { reset_appearance: true, dark: Some(false), ..NativeEmulation::default() });
        assert_eq!((wanted.dark, wanted.reduced_motion, wanted.device_scale), (Some(false), None, None));
    }

    #[test]
    fn values_the_engine_would_refuse_are_not_kept() {
        let mut wanted = Emulation::default();
        let change =
            NativeEmulation { user_agent: Some("Example\r\nX-Test: 1".into()), device_scale: Some(f64::NAN), ..NativeEmulation::default() };
        assert_eq!(wanted.merge(&change), ["userAgent"]);
        assert_eq!(wanted, Emulation::default());
    }

    #[test]
    fn existing_download_marks_are_recognised() {
        assert!(marked_as_downloaded(ZONE_IDENTIFIER));
        assert!(marked_as_downloaded("[ZoneTransfer]\nzoneid = 4\nHostUrl=https://example.com/a"));
        assert!(!marked_as_downloaded("[ZoneTransfer]\r\nZoneId=0\r\n"));
        assert!(!marked_as_downloaded(""));
    }

    #[test]
    fn notification_text_fits_and_keeps_whole_characters() {
        assert_eq!(fixed_units::<4>("ab"), [97, 98, 0, 0]);
        assert_eq!(fixed_units::<4>("abcdef"), [97, 98, 99, 0]);
        assert_eq!(fixed_units::<4>("ab\u{1f600}"), [97, 98, 0, 0]);
        assert_eq!(balloon_text("Watcher w1", "done"), ("Watcher w1", "done"));
        assert_eq!(balloon_text("Watcher w1", " "), ("orbweave", "Watcher w1"));
    }
}
