#[cfg(target_vendor = "apple")]
mod apple;
#[cfg(all(unix, not(target_vendor = "apple")))]
mod gio;
#[cfg(target_os = "windows")]
mod windows;

pub fn metered() -> Option<bool> {
    #[cfg(target_vendor = "apple")]
    return apple::metered();
    #[cfg(target_os = "windows")]
    return windows::metered();
    #[cfg(all(unix, not(target_vendor = "apple")))]
    return gio::metered();
}

#[cfg(test)]
mod tests {
    #[test]
    fn metered_answers_without_hanging() {
        let started = std::time::Instant::now();
        let _ = super::metered();
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }
}
