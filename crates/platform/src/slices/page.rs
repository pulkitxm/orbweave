use crate::types::WebViewId;

#[derive(Debug)]
pub enum PageEvent {
    HttpAuth(AuthChallenge),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthChallenge {
    pub id: u64,
    pub webview: WebViewId,
    pub scheme: String,
    pub host: String,
    pub port: u16,
    pub realm: String,
    pub method: String,
    pub failures: u32,
}

impl AuthChallenge {
    pub fn origin(&self) -> String {
        format!("{}://{}:{}", self.scheme, self.host, self.port)
    }
}

pub enum AuthAnswer {
    Credential { user: String, password: String },
    Ask { message: String, detail: String },
    Default,
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Jpeg,
    Png,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Rgba {
    pub fn new(width: u32, height: u32) -> Rgba {
        Rgba { width, height, pixels: vec![255; width as usize * height as usize * 4] }
    }

    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let at = (y as usize * self.width as usize + x as usize) * 4;
        [self.pixels[at], self.pixels[at + 1], self.pixels[at + 2], self.pixels[at + 3]]
    }

    pub fn set_pixel(&mut self, x: u32, y: u32, value: [u8; 4]) {
        let at = (y as usize * self.width as usize + x as usize) * 4;
        self.pixels[at..at + 4].copy_from_slice(&value);
    }

    pub fn blit(&mut self, source: &Rgba, top: u32, skip_rows: u32) {
        let width = self.width.min(source.width) as usize * 4;
        for row in skip_rows..source.height {
            let target = top + row - skip_rows;
            if target >= self.height {
                break;
            }
            let from = row as usize * source.width as usize * 4;
            let to = target as usize * self.width as usize * 4;
            self.pixels[to..to + width].copy_from_slice(&source.pixels[from..from + width]);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageUsage {
    pub process: u32,
    pub memory_bytes: u64,
    pub cpu_ms: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PrintOptions {
    pub paper_width: f64,
    pub paper_height: f64,
    pub landscape: bool,
    pub margins: [f64; 4],
    pub background: bool,
}

#[cfg(not(windows))]
impl crate::App {
    pub fn mark_clicked(&mut self, _id: crate::types::WebViewId) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn challenges_name_their_origin() {
        let challenge = AuthChallenge {
            id: 1,
            webview: WebViewId(3),
            scheme: "https".into(),
            host: "intranet.test".into(),
            port: 443,
            realm: "Staff".into(),
            method: "basic".into(),
            failures: 0,
        };
        assert_eq!(challenge.origin(), "https://intranet.test:443");
    }

    #[test]
    fn blitting_copies_rows_into_place() {
        let mut canvas = Rgba::new(2, 4);
        let mut tile = Rgba::new(2, 2);
        tile.set_pixel(0, 0, [1, 2, 3, 255]);
        tile.set_pixel(1, 1, [9, 9, 9, 255]);
        canvas.blit(&tile, 2, 0);
        assert_eq!(canvas.pixel(0, 2), [1, 2, 3, 255]);
        assert_eq!(canvas.pixel(1, 3), [9, 9, 9, 255]);
        assert_eq!(canvas.pixel(0, 0), [255, 255, 255, 255]);
        canvas.blit(&tile, 0, 1);
        assert_eq!(canvas.pixel(1, 0), [9, 9, 9, 255]);
        canvas.blit(&tile, 3, 0);
        assert_eq!(canvas.pixel(0, 3), [1, 2, 3, 255]);
    }
}
