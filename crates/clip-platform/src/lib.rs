use anyhow::Result;
use clip_core::{ActiveAppInfo, PasteOutcome, PastePayload, RawClipboardPayload};
use std::time::Duration;

#[cfg(target_os = "macos")]
pub mod macos;

#[cfg(target_os = "windows")]
pub mod windows;

#[cfg(target_os = "linux")]
pub mod linux;

pub trait ClipboardWatcher: Send {
    /// Polls or waits up to `timeout` for a new clipboard change.
    fn poll_or_wait(&mut self, timeout: Duration) -> Result<Option<RawClipboardPayload>>;
}

pub trait AutoPaster: Send + Sync {
    fn capture_previous_app(&self) -> Option<ActiveAppInfo>;
    fn write_clipboard(&self, payload: &PastePayload) -> Result<()>;
    fn restore_and_paste(
        &self,
        target: Option<&ActiveAppInfo>,
        plain_text: bool,
    ) -> Result<PasteOutcome>;
    fn has_accessibility_permission(&self) -> bool;
}

pub fn create_watcher() -> Result<Box<dyn ClipboardWatcher>> {
    #[cfg(target_os = "macos")]
    {
        Ok(Box::new(macos::MacClipboardWatcher::new()))
    }
    #[cfg(target_os = "windows")]
    {
        Ok(Box::new(windows::WindowsClipboardWatcher::new()?))
    }
    #[cfg(target_os = "linux")]
    {
        Ok(Box::new(linux::LinuxClipboardWatcher::new()?))
    }
}

pub fn create_paster() -> Box<dyn AutoPaster> {
    #[cfg(target_os = "macos")]
    {
        Box::new(macos::MacAutoPaster::new())
    }
    #[cfg(target_os = "windows")]
    {
        Box::new(windows::WindowsAutoPaster)
    }
    #[cfg(target_os = "linux")]
    {
        Box::new(linux::LinuxAutoPaster)
    }
}

/// Returns current process resident memory in KiB.
pub fn current_process_rss_kb() -> u64 {
    #[cfg(target_os = "macos")]
    {
        macos::current_rss_kb()
    }
    #[cfg(target_os = "linux")]
    {
        linux::current_rss_kb()
    }
    #[cfg(target_os = "windows")]
    {
        windows::current_rss_kb()
    }
}
