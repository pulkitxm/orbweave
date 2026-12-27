use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::files::unique_path;
use crate::types::{Event, WebViewId};

static ASK_WHERE_TO_SAVE: AtomicBool = AtomicBool::new(false);

pub fn set_ask_where_to_save(on: bool) {
    ASK_WHERE_TO_SAVE.store(on, Ordering::SeqCst);
}

pub fn ask_where_to_save() -> bool {
    ASK_WHERE_TO_SAVE.load(Ordering::SeqCst)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Destination {
    Usual,
    Chosen(PathBuf),
    Cancelled,
}

pub struct SaveRequest {
    pub webview: WebViewId,
    pub url: String,
    pub suggested: PathBuf,
    pub reply: Box<dyn FnOnce(Destination)>,
}

#[cfg(not(target_os = "windows"))]
impl crate::App {
    pub fn leave_failed_page(&mut self, _webview: WebViewId, _url: &str) {}
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
impl crate::App {
    pub fn show_dialog_in_page(&mut self, _page: WebViewId) -> bool {
        false
    }

    pub fn has_keyboard(&self, _webview: WebViewId) -> bool {
        false
    }

    pub fn last_page(&self, _window: crate::WindowId) -> Option<WebViewId> {
        None
    }
}

impl fmt::Debug for SaveRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SaveRequest")
            .field("webview", &self.webview)
            .field("url", &self.url)
            .field("suggested", &self.suggested)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryPressure {
    Low,
    Critical,
}

#[derive(Debug)]
pub enum BrowseEvent {
    MemoryPressure(MemoryPressure),
    PageFocused(WebViewId),
    SteppedInto { webview: WebViewId, backwards: bool },
    SaveRequested(SaveRequest),
    SaveChosen { id: u32, path: PathBuf },
}

pub fn route(
    decided: Option<Destination>,
    webview: WebViewId,
    url: String,
    dir: &Path,
    name: &str,
    place: impl FnOnce(Destination) + 'static,
) -> Option<Event> {
    if decided.is_none() && ask_where_to_save() {
        let suggested = unique_path(dir, name, |candidate| candidate.exists());
        return Some(Event::Browse(BrowseEvent::SaveRequested(SaveRequest { webview, url, suggested, reply: Box::new(place) })));
    }
    place(decided.unwrap_or(Destination::Usual));
    None
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Landing {
    pub file: PathBuf,
    replaces: Option<PathBuf>,
}

impl Landing {
    pub fn usual(dir: &Path, name: &str) -> Option<Landing> {
        std::fs::create_dir_all(dir).ok()?;
        Some(Landing { file: unique_path(dir, name, |candidate| candidate.exists()), replaces: None })
    }

    pub fn chosen(path: PathBuf) -> Option<Landing> {
        let dir = path.parent()?;
        std::fs::create_dir_all(dir).ok()?;
        if !path.exists() {
            return Some(Landing { file: path, replaces: None });
        }
        let name = path.file_name()?.to_string_lossy();
        let file = unique_path(dir, &name, |candidate| candidate.exists());
        Some(Landing { file, replaces: Some(path) })
    }

    pub fn settle(self) -> PathBuf {
        match self.replaces {
            Some(target) if std::fs::rename(&self.file, &target).is_ok() => target,
            _ => self.file,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("orbweave-landing-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn a_free_chosen_path_is_used_as_it_is() {
        let dir = folder("free");
        let path = dir.join("new").join(".notes");
        let landing = Landing::chosen(path.clone()).unwrap();
        assert_eq!(landing.file, path);
        std::fs::write(&landing.file, b"new").unwrap();
        assert_eq!(landing.settle(), path);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_replaced_file_stays_until_the_download_is_complete() {
        let dir = folder("replace");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("report.txt");
        std::fs::write(&path, b"old").unwrap();
        let landing = Landing::chosen(path.clone()).unwrap();
        assert_eq!(landing.file, dir.join("report (1).txt"));
        std::fs::write(&landing.file, b"new").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"old");
        assert_eq!(landing.settle(), path);
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_usual_folder_is_created_and_taken_names_get_a_number() {
        let dir = folder("usual");
        assert_eq!(Landing::usual(&dir, "report.txt").unwrap().file, dir.join("report.txt"));
        std::fs::write(dir.join("report.txt"), b"old").unwrap();
        let landing = Landing::usual(&dir, "report.txt").unwrap();
        assert_eq!(landing.file, dir.join("report (1).txt"));
        assert_eq!(landing.clone().settle(), landing.file);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_decided_destination_never_asks() {
        let dir = folder("route");
        let placed = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let send = |decided: Option<Destination>| {
            let placed = placed.clone();
            route(decided, WebViewId(1), "https://example.com/a.txt".into(), &dir, "a.txt", move |to| placed.borrow_mut().push(to))
        };
        assert!(send(None).is_none());
        set_ask_where_to_save(true);
        assert!(send(Some(Destination::Usual)).is_none());
        assert!(send(Some(Destination::Chosen(dir.join("b.txt")))).is_none());
        let asked = send(None);
        set_ask_where_to_save(false);
        assert_eq!(*placed.borrow(), [Destination::Usual, Destination::Usual, Destination::Chosen(dir.join("b.txt"))]);
        let Some(Event::Browse(BrowseEvent::SaveRequested(request))) = asked else { panic!("a request") };
        assert_eq!(request.suggested, dir.join("a.txt"));
        assert!(!dir.exists());
        (request.reply)(Destination::Cancelled);
        assert_eq!(placed.borrow().last(), Some(&Destination::Cancelled));
    }
}
