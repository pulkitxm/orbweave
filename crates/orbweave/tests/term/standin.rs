use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use orbweave_net::endpoint::{EndpointInfo, InstanceLock, RunDir};
use orbweave_net::ipc::{IpcListener, IpcStream};
use serde_json::{Value, json};

pub const LIMIT: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_millis(10);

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

fn checksum(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(u32::MAX, |sum, byte| {
        (0..8).fold(sum ^ u32::from(*byte), |sum, _| if sum & 1 == 1 { 0xedb8_8320 ^ (sum >> 1) } else { sum >> 1 })
    })
}

fn chunk(png: &mut Vec<u8>, kind: &[u8; 4], body: &[u8]) {
    png.extend((body.len() as u32).to_be_bytes());
    let named = [kind.as_slice(), body].concat();
    png.extend(&named);
    png.extend(checksum(&named).to_be_bytes());
}

pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub rgb: Vec<u8>,
}

impl Picture {
    pub fn encoded(&self, clip: Option<&Value>) -> String {
        let whole = json!({ "x": 0, "y": 0, "width": self.width, "height": self.height });
        let edge = |key: &str| clip.unwrap_or(&whole)[key].as_f64().unwrap() as usize;
        let (left, top) = (edge("x").min(self.width - 1), edge("y").min(self.height - 1));
        let (width, height) = (edge("width").min(self.width - left), edge("height").min(self.height - top));
        let mut raw = Vec::with_capacity((width * 3 + 1) * height);
        for y in top..top + height {
            raw.push(0);
            raw.extend_from_slice(&self.rgb[(y * self.width + left) * 3..(y * self.width + left + width) * 3]);
        }
        let mut data = vec![0x78, 0x01];
        let blocks = raw.chunks(0xffff).count();
        for (index, block) in raw.chunks(0xffff).enumerate() {
            let length = block.len() as u16;
            data.push(u8::from(index + 1 == blocks));
            data.extend(length.to_le_bytes());
            data.extend((!length).to_le_bytes());
            data.extend(block);
        }
        let (low, high) = raw.iter().fold((1u32, 0u32), |(low, high), byte| {
            let low = (low + u32::from(*byte)) % 65_521;
            (low, (high + low) % 65_521)
        });
        data.extend((high << 16 | low).to_be_bytes());
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        let header = [(width as u32).to_be_bytes(), (height as u32).to_be_bytes()].concat();
        chunk(&mut png, b"IHDR", &[header.as_slice(), &[8, 2, 0, 0, 0]].concat());
        chunk(&mut png, b"IDAT", &data);
        chunk(&mut png, b"IEND", &[]);
        orbweave_sys::base64::encode(&png)
    }
}

pub struct Page {
    pub title: String,
    pub markdown: String,
    pub image: Picture,
}

impl Default for Page {
    fn default() -> Page {
        Page {
            title: "Term fixture".into(),
            markdown: "# Term fixture\n\nplain caf\u{e9} text".into(),
            image: Picture { width: 1, height: 1, rgb: vec![255, 0, 0] },
        }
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
    fn answer(&self, id: &str, args: &Value) -> Value {
        let page = self.page.lock().unwrap();
        match id {
            "tab.open" => json!({ "tab": "t1" }),
            "page.info" => json!({ "title": page.title, "url": "https://example.com/" }),
            "markdown" => json!({ "markdown": page.markdown }),
            "screenshot" => json!({ "image": { "data": page.image.encoded(args.get("clip")) } }),
            _ => json!({}),
        }
    }

    fn serve(&self, stream: IpcStream) -> std::io::Result<()> {
        let mut writer = stream.try_clone()?;
        for line in BufReader::new(stream).lines() {
            let request: Value = serde_json::from_str(&line?)?;
            let Some(number) = request.get("id") else { continue };
            let id = request["params"]["id"].as_str().unwrap_or_default().to_owned();
            let reply = json!({ "jsonrpc": "2.0", "id": number, "result": { "ok": self.answer(&id, &request["params"]["args"]) } });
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
