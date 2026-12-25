use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, IntoRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use orbweave::client::term::tty;
use orbweave_net::endpoint::{EndpointInfo, InstanceLock, RunDir};
use orbweave_net::ipc::{IpcListener, IpcStream};
use serde_json::{Value, json};
use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Console::{
    CONSOLE_MODE, COORD, CTRL_BREAK_EVENT, ClosePseudoConsole, CreatePseudoConsole, GenerateConsoleCtrlEvent, GetConsoleCP, GetConsoleMode,
    GetConsoleOutputCP, GetStdHandle, HPCON, ResizePseudoConsole, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, SetConsoleCP,
    SetConsoleCtrlHandler, SetConsoleOutputCP, SetStdHandle,
};
use windows::Win32::System::Pipes::CreatePipe;
use windows::Win32::System::Threading::{
    CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetExitCodeProcess,
    InitializeProcThreadAttributeList, LPPROC_THREAD_ATTRIBUTE_LIST, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, PROCESS_INFORMATION,
    STARTF_USESTDHANDLES, STARTUPINFOEXW, TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject,
};
use windows::core::{BOOL, PCWSTR, PWSTR};

use super::support::{self, TempDir};

const LIMIT: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_millis(50);
const SHELL: &str = "conpty::shell_inside_the_pseudo_console";
const PLAN: &str = "ORBWEAVE_TEST_CONSOLE_PLAN";
const FAILURE: &str = "failure.txt";
const CONTROL_C_EXIT: i32 = 0xc000_013a_u32 as i32;
const WESTERN_PAGE: u32 = 437;
const COLS: i16 = 100;
const ROWS: i16 = 30;
const PIXEL: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";

fn eventually<T>(what: &str, mut check: impl FnMut() -> Option<T>) -> T {
    let started = Instant::now();
    loop {
        if let Some(found) = check() {
            return found;
        }
        assert!(started.elapsed() < LIMIT, "{what} did not happen within {LIMIT:?}");
        std::thread::sleep(POLL);
    }
}

type Calls = Arc<Mutex<Vec<(String, Value)>>>;

struct StandIn {
    calls: Calls,
    _lock: InstanceLock,
}

fn answer(id: &str) -> Value {
    match id {
        "tab.open" => json!({ "tab": "t1" }),
        "page.info" => json!({ "title": "Term fixture", "url": "https://example.com/" }),
        "markdown" => json!({ "markdown": "# Term fixture\n\nplain caf\u{e9} text" }),
        "screenshot" => json!({ "image": { "data": PIXEL } }),
        _ => json!({}),
    }
}

fn serve(stream: IpcStream, calls: &Calls) -> std::io::Result<()> {
    let mut writer = stream.try_clone()?;
    for line in BufReader::new(stream).lines() {
        let request: Value = serde_json::from_str(&line?)?;
        let Some(number) = request.get("id") else { continue };
        let id = request["params"]["id"].as_str().unwrap_or_default().to_owned();
        let reply = json!({ "jsonrpc": "2.0", "id": number, "result": { "ok": answer(&id) } });
        calls.lock().unwrap().push((id, request["params"]["args"].clone()));
        writeln!(writer, "{reply}")?;
        writer.flush()?;
    }
    Ok(())
}

impl StandIn {
    fn start(data: &Path) -> StandIn {
        let dir = RunDir::new(data.join("run"));
        let lock = dir.acquire_lock().unwrap();
        let listener = IpcListener::bind(&dir.ipc_endpoint()).unwrap();
        dir.write_endpoint(&EndpointInfo::for_current_process(dir.ipc_endpoint(), None)).unwrap();
        let calls = Calls::default();
        let seen = calls.clone();
        std::thread::spawn(move || {
            while let Ok(stream) = listener.accept() {
                let _ = serve(stream, &seen);
            }
        });
        StandIn { calls, _lock: lock }
    }

    fn find(&self, id: &str, matches: impl Fn(&Value) -> bool) -> Value {
        eventually(id, || self.calls.lock().unwrap().iter().find(|(name, args)| name == id && matches(args)).map(|(_, args)| args.clone()))
    }

    fn was_asked(&self, id: &str) -> bool {
        self.calls.lock().unwrap().iter().any(|(name, _)| name == id)
    }
}

fn pipe() -> (File, File) {
    let (mut read, mut write) = (HANDLE::default(), HANDLE::default());
    unsafe {
        CreatePipe(&mut read, &mut write, None, 0).unwrap();
        (File::from_raw_handle(read.0), File::from_raw_handle(write.0))
    }
}

fn size(cols: i16, rows: i16) -> COORD {
    COORD { X: cols, Y: rows }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

struct Terminal {
    console: HPCON,
    shell: OwnedHandle,
    keys: File,
    seen: Arc<Mutex<Vec<u8>>>,
    report: PathBuf,
}

impl Terminal {
    fn open(data: &Path, plan: &Value) -> Terminal {
        let (console_input, keys) = pipe();
        let (mut screen, console_output) = pipe();
        let console = unsafe {
            CreatePseudoConsole(size(COLS, ROWS), HANDLE(console_input.as_raw_handle()), HANDLE(console_output.as_raw_handle()), 0)
        }
        .unwrap();
        drop((console_input, console_output));
        let shell = start_shell(console, plan);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = seen.clone();
        std::thread::spawn(move || {
            let mut buffer = [0u8; 4096];
            while let Ok(count @ 1..) = screen.read(&mut buffer) {
                sink.lock().unwrap().extend_from_slice(&buffer[..count]);
            }
        });
        Terminal { console, shell, keys, seen, report: data.join("report.json") }
    }

    fn press(&mut self, keys: &str) {
        self.keys.write_all(keys.as_bytes()).unwrap();
        self.keys.flush().unwrap();
    }

    fn wait_for(&self, text: &str) {
        eventually(text, || String::from_utf8_lossy(&self.seen.lock().unwrap()).contains(text).then_some(()));
    }

    fn press_and_wait_for(&mut self, keys: &str, text: &str) {
        let shown = self.seen.lock().unwrap().len();
        self.press(keys);
        eventually(text, || String::from_utf8_lossy(&self.seen.lock().unwrap()[shown..]).contains(text).then_some(()));
    }

    fn report(&self) -> Value {
        let process = HANDLE(self.shell.as_raw_handle());
        let waited = unsafe { WaitForSingleObject(process, LIMIT.as_millis() as u32) };
        let screen = String::from_utf8_lossy(&self.seen.lock().unwrap()).into_owned();
        let failure = std::fs::read_to_string(self.report.with_file_name(FAILURE)).unwrap_or_default();
        assert_eq!(waited, WAIT_OBJECT_0, "the shell is still running: {screen:?}");
        let mut code = 0;
        unsafe { GetExitCodeProcess(process, &mut code) }.unwrap();
        assert_eq!(code, 0, "the shell failed: {failure} {screen:?}");
        serde_json::from_slice(&std::fs::read(&self.report).unwrap()).unwrap()
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        unsafe {
            let _ = TerminateProcess(HANDLE(self.shell.as_raw_handle()), 1);
            ClosePseudoConsole(self.console);
        }
    }
}

fn start_shell(console: HPCON, plan: &Value) -> OwnedHandle {
    let exe = std::env::current_exe().unwrap();
    let mut line = wide(&format!("\"{}\" --exact {SHELL} --ignored --nocapture", exe.display()));
    let variables: Vec<u16> = std::env::vars()
        .filter(|(name, _)| name != "TERM" && name != "TERM_PROGRAM" && name != "KITTY_WINDOW_ID")
        .chain([(PLAN.to_owned(), plan.to_string())])
        .flat_map(|(name, value)| wide(&format!("{name}={value}")))
        .chain([0])
        .collect();
    let mut length = 0;
    let mut process = PROCESS_INFORMATION::default();
    unsafe {
        let _ = InitializeProcThreadAttributeList(None, 1, None, &mut length);
        let mut storage = vec![0usize; length.div_ceil(size_of::<usize>())];
        let attributes = LPPROC_THREAD_ATTRIBUTE_LIST(storage.as_mut_ptr().cast());
        InitializeProcThreadAttributeList(Some(attributes), 1, None, &mut length).unwrap();
        let kind = PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize;
        UpdateProcThreadAttribute(attributes, 0, kind, Some(console.0 as *const _), size_of::<HPCON>(), None, None).unwrap();
        let mut startup = STARTUPINFOEXW { lpAttributeList: attributes, ..Default::default() };
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        CreateProcessW(
            PCWSTR::null(),
            Some(PWSTR(line.as_mut_ptr())),
            None,
            None,
            false,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
            Some(variables.as_ptr().cast()),
            PCWSTR::null(),
            &startup.StartupInfo,
            &mut process,
        )
        .unwrap();
        DeleteProcThreadAttributeList(attributes);
        drop(OwnedHandle::from_raw_handle(process.hThread.0));
        OwnedHandle::from_raw_handle(process.hProcess.0)
    }
}

fn console_state() -> Value {
    let (mut input, mut output) = (CONSOLE_MODE::default(), CONSOLE_MODE::default());
    unsafe {
        GetConsoleMode(GetStdHandle(STD_INPUT_HANDLE).unwrap(), &mut input).unwrap();
        GetConsoleMode(GetStdHandle(STD_OUTPUT_HANDLE).unwrap(), &mut output).unwrap();
        json!({ "input": input.0, "output": output.0, "pages": [GetConsoleCP(), GetConsoleOutputCP()] })
    }
}

fn use_the_console() {
    let open = |name: &str| File::options().read(true).write(true).open(name).unwrap();
    for (which, name) in [(STD_INPUT_HANDLE, "CONIN$"), (STD_OUTPUT_HANDLE, "CONOUT$"), (STD_ERROR_HANDLE, "CONOUT$")] {
        unsafe { SetStdHandle(which, HANDLE(open(name).into_raw_handle())) }.unwrap();
    }
}

unsafe extern "system" fn stay(_event: u32) -> BOOL {
    true.into()
}

fn panic_in_raw_mode() -> Value {
    let caught = std::panic::catch_unwind(|| {
        std::mem::forget(tty::Raw::enter().unwrap());
        let raw = console_state();
        std::panic::panic_any(raw);
    });
    caught.unwrap_err().downcast_ref::<Value>().unwrap().clone()
}

#[test]
#[ignore = "started by the other tests inside their pseudo console"]
fn shell_inside_the_pseudo_console() {
    let plan: Value = serde_json::from_str(&std::env::var(PLAN).unwrap()).unwrap();
    let data = PathBuf::from(plan["data"].as_str().unwrap());
    let failure = data.join(FAILURE);
    std::panic::set_hook(Box::new(move |panic| {
        let _ = std::fs::write(&failure, panic.to_string());
    }));
    use_the_console();
    unsafe {
        SetConsoleCP(WESTERN_PAGE).unwrap();
        SetConsoleOutputCP(WESTERN_PAGE).unwrap();
        SetConsoleCtrlHandler(Some(stay), true).unwrap();
    }
    let before = console_state();
    let mut report = json!({ "before": before });
    if plan["panic"] == json!(true) {
        report["during"] = panic_in_raw_mode();
    } else {
        let mut command: Command = support::command(&data);
        command.args(["term", "https://example.com/", "--no-launch"]);
        command.args(plan["args"].as_array().into_iter().flatten().filter_map(Value::as_str));
        let mut child = command.spawn().unwrap();
        if plan["break"] == json!(true) {
            eventually("the go-ahead", || data.join("break").exists().then_some(()));
            report["during"] = console_state();
            unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, 0) }.unwrap();
        }
        report["exit"] = json!(child.wait().unwrap().code());
    }
    report["after"] = console_state();
    std::fs::write(data.join("report.json"), report.to_string()).unwrap();
}

fn assert_restored(report: &Value) {
    assert_eq!(report["before"], report["after"], "{report}");
    assert_eq!(report["after"]["pages"], json!([WESTERN_PAGE, WESTERN_PAGE]));
}

#[test]
fn text_mode_reads_scrolls_opens_addresses_and_restores_the_console() {
    let data = TempDir::new("conpty-text");
    let browser = StandIn::start(data.path());
    let mut terminal = Terminal::open(data.path(), &json!({ "data": data.path(), "args": ["--mode", "text"] }));
    terminal.wait_for("# Term fixture");
    terminal.wait_for("plain caf\u{e9} text");
    terminal.press("abc \u{e9}");
    browser.find("keyboard.type", |args| args["text"].as_str().is_some_and(|text| text.contains('a')));
    terminal.press_and_wait_for("\x0c", "Op");
    terminal.press("https://example.com/next\r");
    browser.find("navigate", |args| args["url"] == json!("https://example.com/next"));
    terminal.press("\x11");
    let report = terminal.report();
    assert_eq!(report["exit"], json!(0), "{report}");
    assert_restored(&report);
    assert!(browser.was_asked("tab.close"));
}

#[test]
fn sixel_mode_decodes_frames_and_forwards_clicks_and_resizes() {
    let data = TempDir::new("conpty-sixel");
    let browser = StandIn::start(data.path());
    let mut terminal = Terminal::open(data.path(), &json!({ "data": data.path(), "args": ["--mode", "sixel"] }));
    let first = browser.find("viewport.set", |_| true);
    browser.find("page.info", |_| true);
    terminal.press("\x1b[<0;50;20M\x1b[<0;50;20m");
    let click = browser.find("mouse.click", |_| true);
    assert_eq!(click["button"], json!("left"));
    unsafe { ResizePseudoConsole(terminal.console, size(COLS / 2, ROWS)) }.unwrap();
    browser.find("viewport.set", |args| args["width"].as_u64() < first["width"].as_u64());
    terminal.press("\x11");
    let report = terminal.report();
    assert_eq!(report["exit"], json!(0), "{report}");
    assert_restored(&report);
}

#[test]
fn the_mode_is_settled_even_when_the_console_draws_no_images() {
    let data = TempDir::new("conpty-detect");
    let browser = StandIn::start(data.path());
    let mut terminal = Terminal::open(data.path(), &json!({ "data": data.path(), "args": [] }));
    browser.find("page.info", |_| true);
    assert!(browser.was_asked("markdown") != browser.was_asked("screenshot"));
    terminal.press("\x03");
    let report = terminal.report();
    assert_eq!(report["exit"], json!(0), "{report}");
    assert_restored(&report);
}

#[test]
fn a_break_event_restores_the_console_before_the_process_ends() {
    let data = TempDir::new("conpty-break");
    let _browser = StandIn::start(data.path());
    let terminal = Terminal::open(data.path(), &json!({ "data": data.path(), "args": ["--mode", "text"], "break": true }));
    terminal.wait_for("# Term fixture");
    std::fs::write(data.path().join("break"), "").unwrap();
    let report = terminal.report();
    assert_eq!(report["exit"], json!(CONTROL_C_EXIT), "{report}");
    assert_ne!(report["before"], report["during"]);
    assert_restored(&report);
}

#[test]
fn a_panic_restores_the_console_without_unwinding() {
    let data = TempDir::new("conpty-panic");
    let terminal = Terminal::open(data.path(), &json!({ "data": data.path(), "panic": true }));
    let report = terminal.report();
    assert_ne!(report["before"], report["during"]);
    assert_restored(&report);
}
