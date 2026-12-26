use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use orbweave_net::endpoint::{EndpointInfo, InstanceLock, RunDir};
use orbweave_net::ipc::{IpcListener, IpcStream};
use serde_json::{Value, json};

pub const LIMIT: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_millis(10);
const PIXEL: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";

pub fn eventually<T>(what: &str, mut check: impl FnMut() -> Option<T>) -> T {
    let started = Instant::now();
    loop {
        if let Some(found) = check() {
            return found;
        }
        assert!(started.elapsed() < LIMIT, "{what} did not happen within {LIMIT:?}");
        std::thread::sleep(POLL);
    }
}

pub struct Page {
    pub title: String,
    pub markdown: String,
    pub image: String,
}

impl Default for Page {
    fn default() -> Page {
        Page { title: "Term fixture".into(), markdown: "# Term fixture\n\nplain caf\u{e9} text".into(), image: PIXEL.into() }
    }
}

struct Shared {
    calls: Mutex<Vec<(String, Value)>>,
    page: Mutex<Page>,
}

pub struct StandIn {
    shared: Arc<Shared>,
    _lock: InstanceLock,
}

impl Shared {
    fn answer(&self, id: &str) -> Value {
        let page = self.page.lock().unwrap();
        match id {
            "tab.open" => json!({ "tab": "t1" }),
            "page.info" => json!({ "title": page.title, "url": "https://example.com/" }),
            "markdown" => json!({ "markdown": page.markdown }),
            "screenshot" => json!({ "image": { "data": page.image } }),
            _ => json!({}),
        }
    }

    fn serve(&self, stream: IpcStream) -> std::io::Result<()> {
        let mut writer = stream.try_clone()?;
        for line in BufReader::new(stream).lines() {
            let request: Value = serde_json::from_str(&line?)?;
            let Some(number) = request.get("id") else { continue };
            let id = request["params"]["id"].as_str().unwrap_or_default().to_owned();
            let reply = json!({ "jsonrpc": "2.0", "id": number, "result": { "ok": self.answer(&id) } });
            self.calls.lock().unwrap().push((id, request["params"]["args"].clone()));
            writeln!(writer, "{reply}")?;
            writer.flush()?;
        }
        Ok(())
    }
}

impl StandIn {
    pub fn start(data: &Path) -> StandIn {
        let dir = RunDir::new(data.join("run"));
        let lock = dir.acquire_lock().unwrap();
        let listener = IpcListener::bind(&dir.ipc_endpoint()).unwrap();
        dir.write_endpoint(&EndpointInfo::for_current_process(dir.ipc_endpoint(), None)).unwrap();
        let shared = Arc::new(Shared { calls: Mutex::default(), page: Mutex::default() });
        let serving = shared.clone();
        std::thread::spawn(move || {
            while let Ok(stream) = listener.accept() {
                let shared = serving.clone();
                std::thread::spawn(move || shared.serve(stream));
            }
        });
        StandIn { shared, _lock: lock }
    }

    #[cfg(windows)]
    pub fn find(&self, id: &str, matches: impl Fn(&Value) -> bool) -> Value {
        eventually(id, || {
            self.shared.calls.lock().unwrap().iter().find(|(name, args)| name == id && matches(args)).map(|(_, args)| args.clone())
        })
    }

    pub fn count(&self, id: &str) -> usize {
        self.shared.calls.lock().unwrap().iter().filter(|(name, _)| name == id).count()
    }

    #[cfg(unix)]
    pub fn show(&self, change: impl FnOnce(&mut Page)) {
        change(&mut self.shared.page.lock().unwrap());
    }
}
