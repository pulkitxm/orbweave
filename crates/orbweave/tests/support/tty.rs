use std::ffi::OsString;
use std::process::Command;

use super::Run;

type Parts = (OsString, Vec<OsString>, Vec<(OsString, Option<OsString>)>);

fn parts(command: &Command) -> Parts {
    let program = command.get_program().to_os_string();
    let args = command.get_args().map(|arg| arg.to_os_string()).collect();
    let envs = command.get_envs().map(|(key, value)| (key.to_os_string(), value.map(|value| value.to_os_string()))).collect();
    (program, args, envs)
}

#[cfg(unix)]
pub fn person(command: &Command) -> Run {
    let (program, args, envs) = parts(command);
    let mut wrapped = Command::new("script");
    if cfg!(target_os = "linux") {
        let words = std::iter::once(&program).chain(&args);
        let line: Vec<String> = words.map(|word| format!("'{}'", word.to_string_lossy().replace('\'', "'\\''"))).collect();
        wrapped.args(["-q", "-e", "-c", &line.join(" "), "/dev/null"]);
    } else {
        wrapped.args(["-q", "/dev/null"]).arg(program).args(args);
    }
    for (key, value) in envs {
        match value {
            Some(value) => wrapped.env(key, value),
            None => wrapped.env_remove(key),
        };
    }
    let output = wrapped.stdin(std::process::Stdio::null()).output().unwrap_or_else(|error| panic!("cannot run script: {error}"));
    Run {
        status: output.status.code(),
        stdout: strip_controls(&String::from_utf8_lossy(&output.stdout).replace("^D", "")),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

#[cfg(windows)]
pub fn person(command: &Command) -> Run {
    let (program, args, envs) = parts(command);
    let (status, text) = console::run(&program, &args, &envs);
    Run { status: Some(status), stdout: strip_controls(&text), stderr: String::new() }
}

pub fn strip_controls(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => match chars.next() {
                Some('[') => {
                    for next in chars.by_ref() {
                        if ('\u{40}'..='\u{7e}').contains(&next) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    while let Some(next) = chars.next() {
                        if next == '\u{7}' {
                            break;
                        }
                        if next == '\u{1b}' {
                            chars.next();
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\r' | '\u{7}' | '\u{8}' => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(windows)]
mod console {
    use std::ffi::{OsStr, OsString};
    use std::fs::File;
    use std::io::Read;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::FromRawHandle;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
    use windows::Win32::System::Console::{COORD, ClosePseudoConsole, CreatePseudoConsole};
    use windows::Win32::System::Pipes::CreatePipe;
    use windows::Win32::System::Threading::{
        CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetExitCodeProcess,
        InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, PROCESS_INFORMATION,
        STARTF_USESTDHANDLES, STARTUPINFOEXW, TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject,
    };
    use windows::core::{PCWSTR, PWSTR};

    const COLUMNS: i16 = 16000;
    const ROWS: i16 = 200;
    const WAIT_MS: u32 = 180_000;
    const LAST_OUTPUT: Duration = Duration::from_secs(2);

    fn quote(arg: &OsStr) -> Vec<u16> {
        let text: Vec<u16> = arg.encode_wide().collect();
        let plain =
            !text.is_empty() && !text.iter().any(|&unit| unit == u16::from(b' ') || unit == u16::from(b'\t') || unit == u16::from(b'"'));
        if plain {
            return text;
        }
        let mut out = vec![u16::from(b'"')];
        let mut slashes = 0usize;
        for unit in text {
            if unit == u16::from(b'\\') {
                slashes += 1;
                continue;
            }
            if unit == u16::from(b'"') {
                out.extend(std::iter::repeat_n(u16::from(b'\\'), slashes * 2 + 1));
            } else {
                out.extend(std::iter::repeat_n(u16::from(b'\\'), slashes));
            }
            slashes = 0;
            out.push(unit);
        }
        out.extend(std::iter::repeat_n(u16::from(b'\\'), slashes * 2));
        out.push(u16::from(b'"'));
        out
    }

    fn command_line(program: &OsStr, args: &[OsString]) -> Vec<u16> {
        let mut line = quote(program);
        for arg in args {
            line.push(u16::from(b' '));
            line.extend(quote(arg));
        }
        line.push(0);
        line
    }

    fn environment(changes: &[(OsString, Option<OsString>)]) -> Vec<u16> {
        let mut vars: Vec<(OsString, OsString)> = std::env::vars_os().collect();
        for (key, value) in changes {
            let upper = key.to_string_lossy().to_uppercase();
            vars.retain(|(existing, _)| existing.to_string_lossy().to_uppercase() != upper);
            if let Some(value) = value {
                vars.push((key.clone(), value.clone()));
            }
        }
        vars.sort_by_key(|(key, _)| key.to_string_lossy().to_uppercase());
        let mut block = Vec::new();
        for (key, value) in vars {
            block.extend(key.encode_wide());
            block.push(u16::from(b'='));
            block.extend(value.encode_wide());
            block.push(0);
        }
        block.push(0);
        block
    }

    pub fn run(program: &OsStr, args: &[OsString], envs: &[(OsString, Option<OsString>)]) -> (i32, String) {
        unsafe {
            let mut input_read = HANDLE::default();
            let mut input_write = HANDLE::default();
            let mut output_read = HANDLE::default();
            let mut output_write = HANDLE::default();
            CreatePipe(&mut input_read, &mut input_write, None, 0).expect("input pipe");
            CreatePipe(&mut output_read, &mut output_write, None, 0).expect("output pipe");
            let console = CreatePseudoConsole(COORD { X: COLUMNS, Y: ROWS }, input_read, output_write, 0).expect("pseudo console");
            let _ = CloseHandle(input_read);
            let _ = CloseHandle(output_write);
            let reader = File::from_raw_handle(output_read.0);
            let output = Arc::new(Mutex::new(Vec::new()));
            let (ended, end) = std::sync::mpsc::channel();
            let sink = Arc::clone(&output);
            std::thread::spawn(move || {
                let mut reader = reader;
                let mut chunk = [0u8; 65536];
                while let Ok(count) = reader.read(&mut chunk) {
                    if count == 0 {
                        break;
                    }
                    sink.lock().expect("console output").extend_from_slice(&chunk[..count]);
                }
                let _ = ended.send(());
            });

            let mut size = 0usize;
            let _ = InitializeProcThreadAttributeList(None, 1, None, &mut size);
            let mut storage = vec![0u8; size];
            let list = LPPROC_THREAD_ATTRIBUTE_LIST(storage.as_mut_ptr().cast());
            InitializeProcThreadAttributeList(Some(list), 1, None, &mut size).expect("attribute list");
            UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
                Some(console.0 as *const std::ffi::c_void),
                std::mem::size_of_val(&console),
                None,
                None,
            )
            .expect("pseudo console attribute");

            let mut startup = STARTUPINFOEXW::default();
            startup.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
            startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
            startup.lpAttributeList = list;
            let mut line = command_line(program, args);
            let block = environment(envs);
            let mut process = PROCESS_INFORMATION::default();
            let created = CreateProcessW(
                PCWSTR::null(),
                Some(PWSTR(line.as_mut_ptr())),
                None,
                None,
                false,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
                Some(block.as_ptr().cast()),
                PCWSTR::null(),
                &startup.StartupInfo,
                &mut process,
            );
            if let Err(error) = created {
                DeleteProcThreadAttributeList(list);
                ClosePseudoConsole(console);
                let _ = CloseHandle(input_write);
                panic!("cannot start {}: {error}", program.to_string_lossy());
            }
            let finished = WaitForSingleObject(process.hProcess, WAIT_MS) == WAIT_OBJECT_0;
            if !finished {
                let _ = TerminateProcess(process.hProcess, 1);
            }
            let mut code = 1u32;
            let _ = GetExitCodeProcess(process.hProcess, &mut code);
            let _ = CloseHandle(process.hThread);
            let _ = CloseHandle(process.hProcess);
            DeleteProcThreadAttributeList(list);
            ClosePseudoConsole(console);
            let _ = CloseHandle(input_write);
            let _ = end.recv_timeout(LAST_OUTPUT);
            let bytes = output.lock().expect("console output").clone();
            assert!(finished, "{} did not finish under the pseudo console", program.to_string_lossy());
            (code as i32, String::from_utf8_lossy(&bytes).into_owned())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::strip_controls;

    #[test]
    fn terminal_controls_are_removed() {
        assert_eq!(strip_controls("\u{1b}[?25l\u{1b}[2J\u{1b}[H{\"a\":1}\r\n\u{1b}]0;title\u{7}done"), "{\"a\":1}\ndone");
    }
}
