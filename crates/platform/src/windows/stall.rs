use std::path::Path;
use std::time::Duration;

pub(crate) const PATIENCE: Duration = Duration::from_secs(5);

pub(crate) struct Stall<T> {
    seen: Option<T>,
    quiet: Duration,
}

impl<T: PartialEq> Stall<T> {
    pub(crate) fn new() -> Self {
        Self { seen: None, quiet: Duration::ZERO }
    }

    pub(crate) fn stopped(&mut self, progress: T, waited: Duration) -> bool {
        if self.seen.as_ref() == Some(&progress) {
            self.quiet += waited;
        } else {
            self.seen = Some(progress);
            self.quiet = Duration::ZERO;
        }
        self.quiet >= PATIENCE
    }
}

pub(crate) fn file_length(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |file| file.len())
}

pub(crate) fn stalled(path: &Path) -> String {
    format!("the video encoder stopped answering; what it had written until then is kept in {}", path.display())
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: Duration = Duration::from_secs(1);

    #[test]
    fn only_five_quiet_seconds_in_a_row_are_a_stall() {
        let mut stall = Stall::new();
        for length in 0..100 {
            assert!(!stall.stopped(length, STEP), "the file still grows");
        }
        let quiet: Vec<bool> = (0..6).map(|_| stall.stopped(200, STEP)).collect();
        assert_eq!(quiet, [false, false, false, false, false, true]);
        assert!(!stall.stopped(201, STEP), "the encoder answers again");
    }

    #[test]
    fn the_message_names_the_kept_file() {
        assert!(stalled(Path::new("tour.mp4")).ends_with("is kept in tour.mp4"));
        assert_eq!(file_length(Path::new("missing.test/tour.mp4")), 0);
    }
}
