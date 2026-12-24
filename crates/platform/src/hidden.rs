use std::sync::atomic::{AtomicBool, Ordering};

static HIDDEN: AtomicBool = AtomicBool::new(false);

pub fn set_hidden(hidden: bool) {
    HIDDEN.store(hidden, Ordering::SeqCst);
}

pub fn is_hidden() -> bool {
    HIDDEN.load(Ordering::SeqCst)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_mode_round_trips() {
        let before = is_hidden();
        set_hidden(true);
        assert!(is_hidden());
        set_hidden(false);
        assert!(!is_hidden());
        set_hidden(before);
    }
}
