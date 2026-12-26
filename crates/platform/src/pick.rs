use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileType {
    pub name: String,
    pub extensions: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    Folder { start: Option<PathBuf> },
    Files { multiple: bool, types: Vec<FileType> },
    Save { suggested: PathBuf, types: Vec<FileType> },
}

impl Pick {
    pub(crate) fn needs(&self, what: &str) -> String {
        let purpose = match self {
            Pick::Folder { .. } => "choosing a folder",
            Pick::Files { .. } => "choosing files",
            Pick::Save { .. } => "choosing where to save",
        };
        format!("{purpose} needs {what}")
    }

    pub(crate) fn start(&self) -> Option<&Path> {
        match self {
            Pick::Folder { start } => start.as_deref()?.ancestors().find(|folder| folder.is_dir()),
            Pick::Files { .. } => None,
            Pick::Save { suggested, .. } => suggested.parent(),
        }
    }

    pub(crate) fn name(&self) -> Option<String> {
        match self {
            Pick::Save { suggested, .. } => suggested.file_name().map(|name| name.to_string_lossy().into_owned()),
            _ => None,
        }
    }

    pub(crate) fn types(&self) -> &[FileType] {
        match self {
            Pick::Folder { .. } => &[],
            Pick::Files { types, .. } | Pick::Save { types, .. } => types,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_that_is_gone_starts_at_the_nearest_one_left() {
        let base = std::env::temp_dir();
        let start = Some(base.join("orbweave-no-such-folder").join("deeper"));
        assert_eq!(Pick::Folder { start }.start(), Some(base.as_path()));
        assert_eq!(Pick::Folder { start: None }.start(), None);
        assert_eq!(Pick::Folder { start: Some("relative/nowhere".into()) }.start(), None);
    }

    #[test]
    fn saving_starts_in_the_suggested_place_with_its_name() {
        let pick = Pick::Save { suggested: base().join("report.csv"), types: Vec::new() };
        assert_eq!((pick.start(), pick.name().as_deref()), (Some(base().as_path()), Some("report.csv")));
        assert_eq!(pick.needs("a visible window"), "choosing where to save needs a visible window");
    }

    fn base() -> PathBuf {
        std::env::temp_dir()
    }
}
