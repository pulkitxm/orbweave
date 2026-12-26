use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::OnceLock;

use orbweave_sys::dylib::Library;

use super::ffi::{GError, Ptr};
use crate::pdf_text;

const LIBRARIES: [&CStr; 1] = [c"libpoppler-glib.so.8"];

struct Poppler {
    _library: Library,
    filename_to_uri: unsafe extern "C" fn(*const c_char, *const c_char, *mut *mut GError) -> *mut c_char,
    free: unsafe extern "C" fn(*mut c_void),
    error_free: unsafe extern "C" fn(*mut GError),
    object_unref: unsafe extern "C" fn(Ptr),
    document_open: unsafe extern "C" fn(*const c_char, *const c_char, *mut *mut GError) -> Ptr,
    document_pages: unsafe extern "C" fn(Ptr) -> c_int,
    document_page: unsafe extern "C" fn(Ptr, c_int) -> Ptr,
    page_text: unsafe extern "C" fn(Ptr) -> *mut c_char,
}

struct Object<'a> {
    poppler: &'a Poppler,
    pointer: Ptr,
}

impl Drop for Object<'_> {
    fn drop(&mut self) {
        unsafe { (self.poppler.object_unref)(self.pointer) };
    }
}

struct Text<'a> {
    poppler: &'a Poppler,
    pointer: *mut c_char,
}

impl Drop for Text<'_> {
    fn drop(&mut self) {
        unsafe { (self.poppler.free)(self.pointer.cast()) };
    }
}

impl Poppler {
    fn open(libraries: &[&'static CStr]) -> Result<Self, String> {
        let library = Library::open(libraries)?;
        unsafe {
            Ok(Self {
                filename_to_uri: library.symbol(c"g_filename_to_uri")?,
                free: library.symbol(c"g_free")?,
                error_free: library.symbol(c"g_error_free")?,
                object_unref: library.symbol(c"g_object_unref")?,
                document_open: library.symbol(c"poppler_document_new_from_file")?,
                document_pages: library.symbol(c"poppler_document_get_n_pages")?,
                document_page: library.symbol(c"poppler_document_get_page")?,
                page_text: library.symbol(c"poppler_page_get_text")?,
                _library: library,
            })
        }
    }

    fn object(&self, pointer: Ptr) -> Option<Object<'_>> {
        (!pointer.is_null()).then(|| Object { poppler: self, pointer })
    }

    fn text(&self, pointer: *mut c_char) -> Option<Text<'_>> {
        (!pointer.is_null()).then(|| Text { poppler: self, pointer })
    }

    fn checked<T>(&self, call: impl FnOnce(*mut *mut GError) -> T) -> T {
        let mut error: *mut GError = std::ptr::null_mut();
        let result = call(&mut error);
        if !error.is_null() {
            unsafe { (self.error_free)(error) };
        }
        result
    }

    fn read(&self, path: &Path) -> Option<String> {
        let path = CString::new(path.as_os_str().as_bytes()).ok()?;
        let uri = self.text(self.checked(|error| unsafe { (self.filename_to_uri)(path.as_ptr(), std::ptr::null(), error) }))?;
        let document = self.object(self.checked(|error| unsafe { (self.document_open)(uri.pointer, std::ptr::null(), error) }))?;
        let count = unsafe { (self.document_pages)(document.pointer) };
        let pages: Vec<String> = (0..count).filter_map(|index| self.page(&document, index)).collect();
        Some(pages.join("\n"))
    }

    fn page(&self, document: &Object<'_>, index: c_int) -> Option<String> {
        let page = self.object(unsafe { (self.document_page)(document.pointer, index) })?;
        let text = self.text(unsafe { (self.page_text)(page.pointer) })?;
        Some(unsafe { CStr::from_ptr(text.pointer) }.to_string_lossy().into_owned())
    }
}

fn poppler() -> Option<&'static Poppler> {
    static POPPLER: OnceLock<Poppler> = OnceLock::new();
    if POPPLER.get().is_none() {
        let _ = POPPLER.set(Poppler::open(&LIBRARIES).ok()?);
    }
    POPPLER.get()
}

fn text_with(poppler: Option<&Poppler>, path: &Path) -> Option<String> {
    match poppler {
        Some(poppler) => poppler.read(path),
        None => pdf_text::text(path),
    }
}

pub(crate) fn text(path: &Path) -> Option<String> {
    text_with(poppler(), path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_library_is_an_error_that_names_it() {
        let error = Poppler::open(&[c"liborbweave-absent.so.0"]).err().unwrap_or_default();
        assert!(error.contains("liborbweave-absent.so.0"), "{error}");
    }

    #[test]
    fn a_library_without_poppler_is_refused() {
        assert!(Poppler::open(&[c"libc.so.6"]).is_err());
    }

    #[test]
    fn unreadable_paths_have_no_text() {
        for poppler in [None, poppler()] {
            for path in ["/nonexistent/report.pdf", "relative.pdf", "/nul\0byte.pdf", "/"] {
                assert_eq!(text_with(poppler, Path::new(path)), None, "{path}");
            }
        }
    }

    #[test]
    fn files_are_read_without_the_library() {
        let path = std::env::temp_dir().join(format!("orbweave-pdf-{}.pdf", std::process::id()));
        std::fs::write(&path, pdf_text::sample_file("Quarterly report")).expect("a PDF fixture");
        let read = [None, poppler()].map(|poppler| text_with(poppler, &path));
        let _ = std::fs::remove_file(&path);
        for text in read {
            assert_eq!(text.as_deref().map(str::trim), Some("Quarterly report"));
        }
    }
}
