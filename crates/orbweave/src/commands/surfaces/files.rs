use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const LIMIT: usize = 500;

#[derive(Debug, Default)]
pub struct Files {
    next: u64,
    paths: BTreeMap<u64, PathBuf>,
}

impl Files {
    pub fn register(&mut self, path: impl Into<PathBuf>) -> String {
        self.next += 1;
        self.paths.insert(self.next, path.into());
        while self.paths.len() > LIMIT {
            self.paths.pop_first();
        }
        format!("f{}", self.next)
    }

    pub fn path(&self, id: &str) -> Option<&Path> {
        let number: u64 = id.strip_prefix('f')?.parse().ok()?;
        self.paths.get(&number).map(PathBuf::as_path)
    }
}

pub fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|ext| ext.to_str()).map(str::to_ascii_lowercase).as_deref() {
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("png") => "image/png",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("mp4") => "video/mp4",
        Some("mov") => "video/quicktime",
        Some("webm") => "video/webm",
        Some("json") => "application/json",
        Some("zip") => "application/zip",
        Some("pdf") => "application/pdf",
        Some("html") => "text/html; charset=utf-8",
        Some("txt" | "md") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registered_files_get_short_ids_and_old_ones_fall_off() {
        let mut files = Files::default();
        let first = files.register("/tmp/shot.jpg");
        assert_eq!(first, "f1");
        assert_eq!(files.path("f1"), Some(Path::new("/tmp/shot.jpg")));
        assert_eq!(files.path("f9"), None);
        assert_eq!(files.path("../etc/passwd"), None);
        for n in 0..LIMIT {
            files.register(format!("/tmp/{n}.png"));
        }
        assert_eq!(files.path("f1"), None);
        assert!(files.path(&format!("f{}", LIMIT + 1)).is_some());
    }

    #[test]
    fn content_types_follow_the_extension() {
        assert_eq!(content_type(Path::new("a.JPG")), "image/jpeg");
        assert_eq!(content_type(Path::new("a.webm")), "video/webm");
        assert_eq!(content_type(Path::new("a")), "application/octet-stream");
    }
}
