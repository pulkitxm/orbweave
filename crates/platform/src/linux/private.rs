use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::Path;

const OWNER_ONLY: u32 = 0o700;

pub(crate) fn private_dir(path: &Path) -> std::io::Result<()> {
    std::fs::DirBuilder::new().recursive(true).mode(OWNER_ONLY).create(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(OWNER_ONLY))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_dirs_are_owner_only_even_when_they_exist() {
        let root = std::env::temp_dir().join(format!("orbweave-private-{}", std::process::id()));
        let nested = root.join("a").join("b");
        private_dir(&nested).unwrap_or_else(|error| panic!("create: {error}"));
        let mode = |path: &Path| std::fs::metadata(path).map(|meta| meta.permissions().mode() & 0o777).unwrap_or(0);
        assert_eq!(mode(&nested), OWNER_ONLY);
        std::fs::set_permissions(&nested, std::fs::Permissions::from_mode(0o755)).unwrap_or_else(|error| panic!("chmod: {error}"));
        private_dir(&nested).unwrap_or_else(|error| panic!("again: {error}"));
        assert_eq!(mode(&nested), OWNER_ONLY);
        let _ = std::fs::remove_dir_all(root);
    }
}
