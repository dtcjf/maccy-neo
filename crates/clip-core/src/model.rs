use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClipKind {
    Text,
    Html,
    Rtf,
    Image,
    Files,
    Link,
    Color,
    Code,
}

impl ClipKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Html => "html",
            Self::Rtf => "rtf",
            Self::Image => "image",
            Self::Files => "files",
            Self::Link => "link",
            Self::Color => "color",
            Self::Code => "code",
        }
    }

    pub fn from_db_str(s: &str) -> Self {
        match s {
            "html" => Self::Html,
            "rtf" => Self::Rtf,
            "image" => Self::Image,
            "files" => Self::Files,
            "link" => Self::Link,
            "color" => Self::Color,
            "code" => Self::Code,
            _ => Self::Text,
        }
    }

    pub fn label_zh(&self) -> &'static str {
        match self {
            Self::Text => "文本",
            Self::Html => "富文本",
            Self::Rtf => "RTF",
            Self::Image => "图片",
            Self::Files => "文件",
            Self::Link => "链接",
            Self::Color => "色值",
            Self::Code => "代码",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClipMeta {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color_rgb: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub domain: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_count: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub char_count: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_height: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_count: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ActiveAppInfo {
    pub app_id: String,
    pub app_name: String,
    pub pid: Option<i32>,
    pub accent_color: u32,
}

impl Default for ActiveAppInfo {
    fn default() -> Self {
        Self {
            app_id: "unknown".to_string(),
            app_name: "系统剪贴板".to_string(),
            pid: None,
            accent_color: 0x6366F1,
        }
    }
}

/// Raw clipboard capture from OS watcher before privacy check and storage.
#[derive(Debug, Clone)]
pub struct RawClipboardPayload {
    pub text: Option<String>,
    pub html: Option<String>,
    pub rtf: Option<Vec<u8>>,
    pub image_png: Option<Vec<u8>>,
    pub image_dimensions: Option<(u32, u32)>,
    pub files: Vec<String>,
    pub source_app: ActiveAppInfo,
    pub is_concealed: bool,
    pub is_transient: bool,
    pub is_auto_generated: bool,
    pub captured_at_ms: i64,
}

impl RawClipboardPayload {
    pub fn approx_byte_size(&self) -> usize {
        self.text.as_ref().map_or(0, |s| s.len())
            + self.html.as_ref().map_or(0, |s| s.len())
            + self.rtf.as_ref().map_or(0, |b| b.len())
            + self.image_png.as_ref().map_or(0, |b| b.len())
            + self.files.iter().map(|f| f.len()).sum::<usize>()
    }

    pub fn is_empty(&self) -> bool {
        let text_empty = self.text.as_deref().is_none_or(|s| s.trim().is_empty());
        let html_empty = self.html.as_deref().is_none_or(|s| s.trim().is_empty());
        let rtf_empty = self.rtf.as_ref().is_none_or(|b| b.is_empty());
        let img_empty = self.image_png.as_ref().is_none_or(|b| b.is_empty());
        text_empty && html_empty && rtf_empty && img_empty && self.files.is_empty()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipItem {
    pub id: i64,
    pub content_hash: String,
    pub kind: ClipKind,
    pub preview_text: String,
    pub title_alias: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ocr_text: Option<String>,
    pub source_app_id: String,
    pub source_app_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_app_icon: Option<String>,
    pub accent_color: u32,
    pub thumb_path: Option<String>,
    pub byte_size: i64,
    pub use_count: i64,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub meta: ClipMeta,
    pub pinboard_ids: Vec<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipContent {
    pub id: i64,
    pub kind: ClipKind,
    pub text: Option<String>,
    pub html: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rtf: Option<Vec<u8>>,
    pub image_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ocr_text: Option<String>,
    pub files: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Pinboard {
    pub id: i64,
    pub name: String,
    pub icon: String,
    pub color: u32,
    pub sort_order: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SearchQuery {
    pub query: String,
    pub pinboard_id: Option<i64>,
    pub limit: usize,
    pub offset: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResult {
    pub items: Vec<ClipItem>,
    pub total_count: usize,
    pub query_ms: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PastePayload {
    pub text: Option<String>,
    pub html: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rtf: Option<Vec<u8>>,
    pub image_path: Option<String>,
    pub files: Vec<String>,
    pub plain_text_only: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PasteOutcome {
    Pasted,
    CopiedOnlyNeedsAccessibility,
    CopiedOnlyUnsupportedPlatform,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct CleanupReport {
    pub deleted_clips: usize,
    pub removed_blobs: usize,
    pub removed_thumbs: usize,
    pub freed_bytes: u64,
}

pub fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
