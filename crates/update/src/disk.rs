use std::fs::File;
use std::io::{self, Write};
use std::path::Path;

#[cfg(debug_assertions)]
thread_local! {
    static ROOM: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

#[cfg(debug_assertions)]
pub fn leave_room(bytes: Option<usize>) {
    ROOM.set(bytes);
}

#[cfg(debug_assertions)]
fn room() -> Option<usize> {
    ROOM.get()
}

#[cfg(not(debug_assertions))]
fn room() -> Option<usize> {
    None
}

fn take(wanted: usize) -> io::Result<usize> {
    let Some(left) = room() else { return Ok(wanted) };
    if left == 0 && wanted > 0 {
        return Err(io::ErrorKind::StorageFull.into());
    }
    let granted = wanted.min(left);
    #[cfg(debug_assertions)]
    leave_room(Some(left - granted));
    Ok(granted)
}

fn same_disk() -> io::Result<()> {
    if room().is_some() { Err(io::ErrorKind::CrossesDevices.into()) } else { Ok(()) }
}

pub struct Output(File);

impl Write for Output {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let granted = take(bytes.len())?;
        self.0.write(&bytes[..granted])
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

pub fn create(path: &Path) -> io::Result<Output> {
    File::create(path).map(Output)
}

pub fn save(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if take(bytes.len())? < bytes.len() {
        return Err(io::ErrorKind::StorageFull.into());
    }
    orbweave_sys::paths::write_atomic(path, bytes)
}

pub fn link(from: &Path, to: &Path) -> io::Result<()> {
    same_disk().and_then(|()| std::fs::hard_link(from, to))
}

pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
    same_disk().and_then(|()| std::fs::rename(from, to))
}

pub fn copy(from: &Path, to: &Path) -> io::Result<()> {
    let temp = to.with_extension("copying");
    let copied = write_copy(from, &temp).and_then(|()| orbweave_sys::fsx::replace(&temp, to));
    if copied.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    copied
}

fn write_copy(from: &Path, to: &Path) -> io::Result<()> {
    let mut source = File::open(from)?;
    let mut output = create(to)?;
    io::copy(&mut source, &mut output)?;
    std::fs::set_permissions(to, source.metadata()?.permissions())?;
    output.0.sync_all()
}
