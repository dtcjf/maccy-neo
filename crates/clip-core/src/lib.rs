pub mod classifier;
pub mod model;
pub mod privacy;

pub use classifier::{accent_color_for_app, classify_text, compute_content_hash, rgb_to_hsl};
pub use model::{
    ActiveAppInfo, ClipContent, ClipItem, ClipKind, ClipMeta, PasteOutcome, PastePayload, Pinboard,
    RawClipboardPayload, SearchQuery, SearchResult, now_millis,
};
pub use privacy::{PrivacyConfig, PrivacyRejection, should_ignore};
