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

/// Opens an HTTP/HTTPS URL or file path in the system default handler.
pub fn open_url(url: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("/usr/bin/open")
            .arg(url)
            .spawn()?;
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn()?;
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open").arg(url).spawn()?;
        Ok(())
    }
}

/// Reveals a file or folder in the OS file manager (Finder / Explorer / xdg-open).
pub fn reveal_in_file_manager(path: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("/usr/bin/open")
            .args(["-R", path])
            .spawn()?;
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(format!("/select,{path}"))
            .spawn()?;
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        let parent = std::path::Path::new(path)
            .parent()
            .and_then(|p| p.to_str())
            .unwrap_or(path);
        std::process::Command::new("xdg-open").arg(parent).spawn()?;
        Ok(())
    }
}

/// Extracts and caches an application's icon PNG, returning its vibrant dominant RGB color if detected.
pub fn extract_app_icon_and_color(
    app_id: &str,
    pid: Option<i32>,
    dest_png: &std::path::Path,
) -> Option<u32> {
    #[cfg(target_os = "macos")]
    {
        macos::extract_app_icon_and_color(app_id, pid, dest_png)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app_id, pid, dest_png);
        None
    }
}

/// Configures OS login auto-start for the given UI executable path.
pub fn set_launch_at_login(enabled: bool, exe_path: &std::path::Path) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        macos::set_launch_at_login(enabled, exe_path)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (enabled, exe_path);
        Ok(())
    }
}

/// Runs native offline OCR on an image file (macOS Apple Vision; returns empty on unsupported platforms).
pub fn recognize_image_text(image_path: &std::path::Path) -> Result<String> {
    #[cfg(target_os = "macos")]
    {
        macos::recognize_image_text(image_path)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = image_path;
        Ok(String::new())
    }
}
