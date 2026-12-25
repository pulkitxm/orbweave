#[cfg(target_os = "macos")]
use std::ffi::CString;
use std::path::Path;

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::{c_char, c_int, c_void};

    pub type Attr = *mut c_void;
    pub type Actions = *mut c_void;

    unsafe extern "C" {
        pub fn posix_spawnattr_init(attr: *mut Attr) -> c_int;
        pub fn posix_spawnattr_destroy(attr: *mut Attr) -> c_int;
        pub fn posix_spawn_file_actions_init(actions: *mut Actions) -> c_int;
        pub fn posix_spawn_file_actions_destroy(actions: *mut Actions) -> c_int;
        pub fn posix_spawn_file_actions_addopen(actions: *mut Actions, fd: c_int, path: *const c_char, flags: c_int, mode: u16) -> c_int;
        pub fn posix_spawn(
            pid: *mut c_int,
            path: *const c_char,
            actions: *const Actions,
            attr: *const Attr,
            argv: *const *const c_char,
            envp: *const *const c_char,
        ) -> c_int;
        pub fn waitpid(pid: c_int, status: *mut c_int, options: c_int) -> c_int;
        pub fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }

    pub type Disclaim = unsafe extern "C" fn(*mut Attr, c_int) -> c_int;

    pub fn disclaim_fn() -> Option<Disclaim> {
        let symbol = unsafe { dlsym(-2isize as *mut c_void, c"responsibility_spawnattrs_setdisclaim".as_ptr()) };
        (!symbol.is_null()).then(|| unsafe { std::mem::transmute::<*mut c_void, Disclaim>(symbol) })
    }
}

pub fn environment(remove: &[&str], add: &[(String, String)]) -> Vec<String> {
    let mut vars: Vec<(String, String)> = std::env::vars().filter(|(key, _)| !remove.contains(&key.as_str())).collect();
    for (key, value) in add {
        vars.retain(|(k, _)| k != key);
        vars.push((key.clone(), value.clone()));
    }
    vars.into_iter().map(|(k, v)| format!("{k}={v}")).collect()
}

#[cfg(target_os = "macos")]
fn c_strings(items: &[String]) -> Result<Vec<CString>, String> {
    items.iter().map(|item| CString::new(item.as_str()).map_err(|_| format!("NUL byte in {item:?}"))).collect()
}

#[cfg(target_os = "macos")]
pub fn spawn_disclaimed(program: &Path, args: &[String], env: &[String], stderr: &Path) -> Result<(u32, bool), String> {
    use mac::*;
    let program = CString::new(program.display().to_string()).map_err(|_| "bad program path")?;
    let mut argv_owned = vec![program.clone()];
    argv_owned.extend(c_strings(args)?);
    let env_owned = c_strings(env)?;
    let argv: Vec<*const std::ffi::c_char> = argv_owned.iter().map(|s| s.as_ptr()).chain(std::iter::once(std::ptr::null())).collect();
    let envp: Vec<*const std::ffi::c_char> = env_owned.iter().map(|s| s.as_ptr()).chain(std::iter::once(std::ptr::null())).collect();
    let null = c"/dev/null";
    let stderr = CString::new(stderr.display().to_string()).map_err(|_| "bad stderr path")?;
    const O_RDONLY: i32 = 0;
    const O_WRONLY_CREAT_TRUNC: i32 = 0x0001 | 0x0200 | 0x0400;
    let mut attr: Attr = std::ptr::null_mut();
    let mut actions: Actions = std::ptr::null_mut();
    let mut pid = 0;
    let disclaimed;
    let status = unsafe {
        posix_spawnattr_init(&mut attr);
        posix_spawn_file_actions_init(&mut actions);
        posix_spawn_file_actions_addopen(&mut actions, 0, null.as_ptr(), O_RDONLY, 0);
        posix_spawn_file_actions_addopen(&mut actions, 1, null.as_ptr(), O_WRONLY_CREAT_TRUNC, 0o644);
        posix_spawn_file_actions_addopen(&mut actions, 2, stderr.as_ptr(), O_WRONLY_CREAT_TRUNC, 0o644);
        disclaimed = match disclaim_fn() {
            Some(disclaim) => disclaim(&mut attr, 1) == 0,
            None => false,
        };
        let status = posix_spawn(&mut pid, program.as_ptr(), &actions, &attr, argv.as_ptr(), envp.as_ptr());
        posix_spawn_file_actions_destroy(&mut actions);
        posix_spawnattr_destroy(&mut attr);
        status
    };
    if status != 0 {
        return Err(format!("posix_spawn failed with {status}"));
    }
    Ok((pid as u32, disclaimed))
}

#[cfg(not(target_os = "macos"))]
pub fn spawn_disclaimed(program: &Path, args: &[String], env: &[String], stderr: &Path) -> Result<(u32, bool), String> {
    let stderr = std::fs::File::create(stderr).map_err(|e| e.to_string())?;
    let mut command = std::process::Command::new(program);
    command.args(args).env_clear().stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(stderr);
    for pair in env {
        if let Some((key, value)) = pair.split_once('=') {
            command.env(key, value);
        }
    }
    let child = command.spawn().map_err(|e| e.to_string())?;
    Ok((child.id(), false))
}

#[cfg(target_os = "macos")]
pub fn reaped(pid: u32) -> bool {
    const WNOHANG: i32 = 1;
    let mut status = 0;
    let result = unsafe { mac::waitpid(pid as i32, &mut status, WNOHANG) };
    result == pid as i32 || result < 0
}

#[cfg(not(target_os = "macos"))]
pub fn reaped(pid: u32) -> bool {
    !orbweave_sys::process::alive(pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_environment_drops_and_overrides_variables() {
        let env = environment(&["PATH"], &[("ORBWEAVE_HIDDEN".into(), "1".into()), ("HOME".into(), "/tmp/x".into())]);
        assert!(!env.iter().any(|v| v.starts_with("PATH=")));
        assert!(env.contains(&"ORBWEAVE_HIDDEN=1".to_string()));
        assert_eq!(env.iter().filter(|v| v.starts_with("HOME=")).count(), 1);
        assert!(env.contains(&"HOME=/tmp/x".to_string()));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_disclaimed_child_is_its_own_responsible_process() {
        let stderr = std::env::temp_dir().join(format!("bench-spawn-{}.log", std::process::id()));
        let (pid, disclaimed) = spawn_disclaimed(Path::new("/bin/sleep"), &["5".into()], &environment(&[], &[]), &stderr).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(100));
        if disclaimed {
            assert_eq!(crate::probe::responsible(pid), Some(pid));
        }
        unsafe extern "C" {
            fn kill(pid: i32, signal: i32) -> i32;
        }
        unsafe { kill(pid as i32, 9) };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !reaped(pid) && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let _ = std::fs::remove_file(stderr);
    }
}
