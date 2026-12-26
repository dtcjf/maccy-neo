use crate::privacy::PrivacyConfig;
use anyhow::{Context, Result};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    System,
    Dark,
    Light,
}

impl ThemeMode {
    pub fn label_zh(&self) -> &'static str {
        match self {
            Self::System => "跟随系统",
            Self::Dark => "深色",
            Self::Light => "浅色",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum DockPosition {
    #[default]
    Bottom,
    Top,
}

impl DockPosition {
    pub fn label_zh(&self) -> &'static str {
        match self {
            Self::Bottom => "屏幕底部",
            Self::Top => "屏幕顶部",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct AppConfig {
    pub theme: ThemeMode,
    pub dock_position: DockPosition,
    pub hotkey: String,
    /// Number of days to keep non-pinned clipboard history (`0` = keep forever).
    pub retention_days: u32,
    /// Maximum number of non-pinned history items (`0` = unlimited).
    pub max_history_items: usize,
    /// Single-clip capture cap in MiB.
    pub max_payload_mb: usize,
    pub launch_at_login: bool,
    pub fetch_link_metadata: bool,
    pub enable_ocr: bool,
    pub respect_concealed: bool,
    pub respect_transient: bool,
    pub respect_auto_generated: bool,
    pub ignored_app_ids: Vec<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        let privacy = PrivacyConfig::default();
        let mut ignored: Vec<String> = privacy.ignored_app_ids.into_iter().collect();
        ignored.sort();
        Self {
            theme: ThemeMode::System,
            dock_position: DockPosition::Bottom,
            hotkey: default_hotkey_str().to_string(),
            retention_days: 30,
            max_history_items: 5000,
            max_payload_mb: 50,
            launch_at_login: false,
            fetch_link_metadata: true,
            enable_ocr: true,
            respect_concealed: privacy.respect_concealed,
            respect_transient: privacy.respect_transient,
            respect_auto_generated: privacy.respect_auto_generated,
            ignored_app_ids: ignored,
        }
    }
}

pub fn default_hotkey_str() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "cmd+shift+v"
    }
    #[cfg(not(target_os = "macos"))]
    {
        "alt+v"
    }
}

impl AppConfig {
    pub fn default_path() -> PathBuf {
        if let Some(proj) = ProjectDirs::from("io", "maccy-neo", "maccy-neo") {
            proj.config_dir().join("config.toml")
        } else {
            std::env::temp_dir().join("maccy-neo-config.toml")
        }
    }

    pub fn load_default() -> Self {
        Self::load_from(&Self::default_path())
    }

    pub fn load_from(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        toml::from_str::<Self>(&raw).unwrap_or_default()
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).context("create config directory")?;
        }
        let body = toml::to_string_pretty(self).context("serialize config to TOML")?;
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, body).context("write temporary config file")?;
        fs::rename(&tmp, path).context("commit config file")?;
        Ok(())
    }

    pub fn to_privacy_config(&self) -> PrivacyConfig {
        let max_mb = self.max_payload_mb.clamp(1, 512);
        PrivacyConfig {
            respect_concealed: self.respect_concealed,
            respect_transient: self.respect_transient,
            respect_auto_generated: self.respect_auto_generated,
            max_payload_bytes: max_mb * 1024 * 1024,
            ignored_app_ids: self
                .ignored_app_ids
                .iter()
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn roundtrips_toml_config() {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("maccy-neo-cfg-{ts}.toml"));
        let mut cfg = AppConfig {
            theme: ThemeMode::Light,
            dock_position: DockPosition::Top,
            retention_days: 14,
            ..Default::default()
        };
        cfg.ignored_app_ids.push("com.example.secret".into());
        cfg.save_to(&path).unwrap();

        let loaded = AppConfig::load_from(&path);
        assert_eq!(loaded, cfg);
        assert!(loaded.to_privacy_config().ignored_app_ids.contains("com.example.secret"));
        let _ = fs::remove_file(&path);
    }
}
