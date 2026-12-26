pub mod classifier;
pub mod config;
pub mod model;
pub mod privacy;
pub mod stack;
pub mod transform;

pub use classifier::{accent_color_for_app, classify_text, compute_content_hash, rgb_to_hsl};
pub use config::{AppConfig, DockPosition, ThemeMode, default_hotkey_str};
pub use model::{
    ActiveAppInfo, CleanupReport, ClipContent, ClipItem, ClipKind, ClipMeta, PasteOutcome,
    PastePayload, Pinboard, RawClipboardPayload, SearchQuery, SearchResult, now_millis,
};
pub use privacy::{PrivacyConfig, PrivacyRejection, should_ignore};
pub use stack::{PasteStackManager, StackEntry, StackMode, StackState};
pub use transform::{TransformId, apply_transform};
