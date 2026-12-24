#[derive(Debug, Default)]
pub(crate) struct LaunchState {
    launched: bool,
    early_urls: Vec<String>,
    dark: Option<bool>,
}

impl LaunchState {
    pub(crate) fn open(&mut self, urls: Vec<String>) -> Option<Vec<String>> {
        if self.launched {
            return Some(urls);
        }
        self.early_urls.extend(urls);
        None
    }

    pub(crate) fn finish_launching(&mut self) -> Vec<String> {
        self.launched = true;
        std::mem::take(&mut self.early_urls)
    }

    pub(crate) fn theme_changed(&mut self, dark: bool) -> bool {
        self.dark.replace(dark) != Some(dark)
    }
}

#[cfg(test)]
mod tests {
    use super::LaunchState;

    #[test]
    fn urls_opened_before_launch_wait_for_it() {
        let mut state = LaunchState::default();
        assert_eq!(state.open(vec!["https://a.test/".into()]), None);
        assert_eq!(state.open(vec!["https://b.test/".into()]), None);
        assert_eq!(state.finish_launching(), vec!["https://a.test/".to_string(), "https://b.test/".to_string()]);
        assert_eq!(state.open(vec!["https://c.test/".into()]), Some(vec!["https://c.test/".to_string()]));
        assert!(state.finish_launching().is_empty());
    }

    #[test]
    fn theme_reports_only_changes() {
        let mut state = LaunchState::default();
        assert!(state.theme_changed(false));
        assert!(!state.theme_changed(false));
        assert!(state.theme_changed(true));
        assert!(!state.theme_changed(true));
    }
}
