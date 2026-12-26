use anyhow::{Context, Result};
use std::fs;
use std::path::{Path, PathBuf};

const LABEL: &str = "io.maccy-neo.app";

fn plist_path() -> Result<PathBuf> {
    let home = std::env::var("HOME").context("HOME environment variable not set")?;
    Ok(PathBuf::from(home)
        .join("Library")
        .join("LaunchAgents")
        .join(format!("{LABEL}.plist")))
}

/// Enables or disables macOS LaunchAgent auto-start for `exe_path`.
pub fn set_launch_at_login(enabled: bool, exe_path: &Path) -> Result<()> {
    let path = plist_path()?;
    if !enabled {
        if path.exists() {
            fs::remove_file(&path).context("remove LaunchAgent plist")?;
        }
        return Ok(());
    }

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).context("create LaunchAgents directory")?;
    }

    let escaped_exe = xml_escape(&exe_path.to_string_lossy());
    let plist = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{LABEL}</string>
    <key>ProgramArguments</key>
    <array>
        <string>{escaped_exe}</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>KeepAlive</key>
    <false/>
</dict>
</plist>
"#
    );
    fs::write(&path, plist).context("write LaunchAgent plist")?;
    Ok(())
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}
