use crate::{AutoPaster, ClipboardWatcher};
use anyhow::Result;
use arboard::Clipboard;
use clip_core::{ActiveAppInfo, PasteOutcome, PastePayload, RawClipboardPayload, now_millis};
use std::time::Duration;

pub struct LinuxClipboardWatcher {
    clipboard: Clipboard,
    last_text: Option<String>,
}

impl LinuxClipboardWatcher {
    pub fn new() -> Result<Self> {
        let mut clipboard = Clipboard::new()?;
        let last_text = clipboard.get_text().ok();
        Ok(Self {
            clipboard,
            last_text,
        })
    }
}

impl ClipboardWatcher for LinuxClipboardWatcher {
    fn poll_or_wait(&mut self, timeout: Duration) -> Result<Option<RawClipboardPayload>> {
        // Phase 1 will add direct X11 XFixes event listener & Wayland `ext-data-control-v1` /
        // `wlr-data-control-unstable-v1` listener with GNOME fallback.
        std::thread::sleep(Duration::from_millis(250).min(timeout));
        if let Ok(text) = self.clipboard.get_text()
            && self.last_text.as_deref() != Some(text.as_str())
        {
            self.last_text = Some(text.clone());
            return Ok(Some(RawClipboardPayload {
                text: Some(text),
                html: None,
                rtf: None,
                image_png: None,
                image_dimensions: None,
                files: vec![],
                source_app: ActiveAppInfo::default(),
                is_concealed: false,
                is_transient: false,
                is_auto_generated: false,
                captured_at_ms: now_millis(),
            }));
        }
        Ok(None)
    }
}

pub struct LinuxAutoPaster;

impl AutoPaster for LinuxAutoPaster {
    fn capture_previous_app(&self) -> Option<ActiveAppInfo> {
        None
    }

    fn write_clipboard(&self, payload: &PastePayload) -> Result<()> {
        let mut cb = Clipboard::new()?;
        if let Some(ref text) = payload.text {
            cb.set_text(text.clone())?;
        }
        Ok(())
    }

    fn restore_and_paste(
        &self,
        _target: Option<&ActiveAppInfo>,
        _plain_text: bool,
    ) -> Result<PasteOutcome> {
        Ok(PasteOutcome::CopiedOnlyUnsupportedPlatform)
    }

    fn has_accessibility_permission(&self) -> bool {
        true
    }
}

pub fn current_rss_kb() -> u64 {
    if let Ok(statm) = std::fs::read_to_string("/proc/self/statm") {
        let pages: u64 = statm
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        return pages * 4;
    }
    0
}
