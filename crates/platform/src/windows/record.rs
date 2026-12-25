use std::path::PathBuf;

use super::UNSUPPORTED;
use crate::slices::env::{Overlay, RecorderOptions, RecordingSummary, VideoFormat};
use crate::types::{Reply, WebViewId};

impl super::App {
    pub fn env_jpeg(&mut self, _webview: WebViewId, _max_width: u32, _quality: f64, reply: Reply<Vec<u8>>) {
        reply(self, Err(UNSUPPORTED.to_string()));
    }

    pub fn env_video_format(&mut self, _wanted: VideoFormat, reply: Reply<VideoFormat>) {
        reply(self, Err(UNSUPPORTED.to_string()));
    }

    pub fn env_record_start(&mut self, options: RecorderOptions) -> Result<u32, String> {
        drop(options);
        Err(UNSUPPORTED.to_string())
    }

    pub fn env_record_frame(
        &mut self,
        _id: u32,
        _webview: WebViewId,
        overlay: Overlay,
        _pts_ms: u64,
        _skip_unchanged: bool,
        reply: Reply<bool>,
    ) {
        drop(overlay);
        reply(self, Err(UNSUPPORTED.to_string()));
    }

    pub fn env_record_finish(&mut self, _id: u32, poster: Option<PathBuf>, reply: Reply<RecordingSummary>) {
        drop(poster);
        reply(self, Err(UNSUPPORTED.to_string()));
    }
}
