use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, REG_SZ, RRF_RT_REG_SZ, RegCloseKey, RegDeleteKeyValueW, RegDeleteKeyW, RegDeleteTreeW, RegGetValueW,
    RegOpenKeyExW, RegQueryInfoKeyW, RegSetKeyValueW,
};

use super::strings::{hstring, wide};
use crate::registration::{Entry, keys_to_prune, own_trees, shared_values};

pub(crate) const SOFTWARE: &str = "Software";

fn done(status: WIN32_ERROR, key: &str) -> Result<bool, String> {
    match status {
        ERROR_SUCCESS => Ok(true),
        ERROR_FILE_NOT_FOUND => Ok(false),
        error => Err(format!("the registry key {key} could not be changed (error {})", error.0)),
    }
}

pub(crate) fn read(key: &str, name: &str) -> Option<String> {
    let (key, name) = (hstring(key), hstring(name));
    let mut size = 0u32;
    let measured = unsafe { RegGetValueW(HKEY_CURRENT_USER, &key, &name, RRF_RT_REG_SZ, None, None, Some(&mut size)) };
    if measured != ERROR_SUCCESS {
        return None;
    }
    let mut units = vec![0u16; (size as usize).div_ceil(2)];
    let target = units.as_mut_ptr().cast();
    let read = unsafe { RegGetValueW(HKEY_CURRENT_USER, &key, &name, RRF_RT_REG_SZ, None, Some(target), Some(&mut size)) };
    let end = units.iter().position(|unit| *unit == 0).unwrap_or(units.len());
    (read == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&units[..end]))
}

fn write(key: &str, name: &str, value: &str) -> Result<bool, String> {
    let units = wide(value);
    let size = u32::try_from(units.len() * 2).map_err(|error| error.to_string())?;
    let status = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &hstring(key), &hstring(name), REG_SZ.0, Some(units.as_ptr().cast()), size) };
    done(status, key)
}

fn prune(key: &str) -> Result<bool, String> {
    let mut handle = HKEY::default();
    if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &hstring(key), None, KEY_READ, &mut handle) } != ERROR_SUCCESS {
        return Ok(false);
    }
    let (mut keys, mut values) = (0u32, 0u32);
    let counted =
        unsafe { RegQueryInfoKeyW(handle, None, None, None, Some(&mut keys), None, None, Some(&mut values), None, None, None, None) };
    let _ = unsafe { RegCloseKey(handle) };
    if counted != ERROR_SUCCESS || keys + values > 0 {
        return Ok(false);
    }
    done(unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, &hstring(key)) }, key)
}

pub(crate) fn holds(root: &str, entries: &[Entry]) -> bool {
    entries.iter().all(|entry| read(&format!(r"{root}\{}", entry.key), entry.name).as_ref() == Some(&entry.value))
}

pub(crate) fn apply(root: &str, entries: &[Entry]) -> Result<bool, String> {
    if holds(root, entries) {
        return Ok(false);
    }
    for entry in entries {
        write(&format!(r"{root}\{}", entry.key), entry.name, &entry.value)?;
    }
    Ok(true)
}

pub(crate) fn remove(root: &str) -> Result<bool, String> {
    let mut changed = false;
    for (key, name) in shared_values() {
        let key = format!(r"{root}\{key}");
        changed |= done(unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &hstring(&key), &hstring(name)) }, &key)?;
    }
    for tree in own_trees() {
        let key = format!(r"{root}\{tree}");
        changed |= done(unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &hstring(&key)) }, &key)?;
    }
    for key in keys_to_prune() {
        prune(&format!(r"{root}\{key}"))?;
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registration::entries;

    struct Private(String);

    impl Private {
        fn new() -> Self {
            Self(format!(r"Software\Classes\OrbweaveTest-{}", orbweave_sys::random_u64()))
        }
    }

    impl Drop for Private {
        fn drop(&mut self) {
            let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &hstring(&self.0)) };
        }
    }

    #[test]
    fn registering_twice_writes_once_and_a_moved_program_writes_again() {
        let root = Private::new();
        let first = entries(r"C:\Test Apps\orbweave.exe");
        assert_eq!(apply(&root.0, &first), Ok(true));
        assert!(holds(&root.0, &first));
        assert_eq!(apply(&root.0, &first), Ok(false));
        let moved = entries(r"D:\orbweave.exe");
        assert!(!holds(&root.0, &moved));
        assert_eq!(apply(&root.0, &moved), Ok(true));
        assert_eq!(read(&format!(r"{}\Classes\OrbweaveURL\DefaultIcon", root.0), "").as_deref(), Some(r"D:\orbweave.exe,0"));
    }

    #[test]
    fn removing_leaves_only_what_others_wrote() {
        let root = Private::new();
        let others = format!(r"{}\Classes\.html\OpenWithProgids", root.0);
        assert_eq!(write(&others, "OtherHTML", ""), Ok(true));
        assert_eq!(apply(&root.0, &entries(r"C:\orbweave.exe")), Ok(true));
        assert_eq!(remove(&root.0), Ok(true));
        assert_eq!(remove(&root.0), Ok(false));
        assert_eq!(read(&others, "OtherHTML").as_deref(), Some(""));
        assert_eq!(read(&others, "OrbweaveHTML"), None);
        for key in own_trees().iter().map(String::as_str).chain([r"Classes\.pdf", r"Clients\StartMenuInternet"]) {
            let mut handle = HKEY::default();
            let key = hstring(&format!(r"{}\{key}", root.0));
            assert_eq!(unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, &key, None, KEY_READ, &mut handle) }, ERROR_FILE_NOT_FOUND);
        }
    }
}
