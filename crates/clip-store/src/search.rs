use clip_core::ClipKind;
use pinyin::ToPinyin;

const MAX_FTS_INDEX_CHARS: usize = 24_576;
const MAX_PINYIN_INDEX_CHARS: usize = 2_048;

/// Separates CJK characters with spaces so SQLite FTS5 `unicode61` indexes every
/// CJK character cleanly and supports 1-char / multi-char substring matching.
pub fn space_cjk_for_fts(input: &str) -> String {
    let mut out = String::with_capacity(input.len().min(MAX_FTS_INDEX_CHARS * 2) + 32);
    let mut prev_was_space = true;
    for ch in input.chars().take(MAX_FTS_INDEX_CHARS) {
        if is_cjk(ch) {
            if !prev_was_space {
                out.push(' ');
            }
            out.push(ch);
            out.push(' ');
            prev_was_space = true;
        } else {
            out.push(ch);
            prev_was_space = ch.is_whitespace();
        }
    }
    out
}

/// Generates `(pinyin_full_spaced, pinyin_initials_compact)` for CJK text.
pub fn to_pinyin_index(input: &str) -> (String, String) {
    let mut full = String::new();
    let mut initials = String::new();
    let mut has_cjk = false;

    for ch in input.chars().take(MAX_PINYIN_INDEX_CHARS) {
        if is_cjk(ch) {
            has_cjk = true;
            if let Some(py) = ch.to_pinyin() {
                let plain = py.plain();
                if !full.is_empty() && !full.ends_with(' ') {
                    full.push(' ');
                }
                full.push_str(plain);
                if let Some(first) = plain.chars().next() {
                    initials.push(first);
                }
            }
        } else if ch.is_ascii_alphanumeric() {
            if !full.is_empty() && full.ends_with(|c: char| c.is_ascii_lowercase()) && !has_cjk {
                // keep ascii words together
            }
        } else if !initials.is_empty() && !initials.ends_with(' ') {
            initials.push(' ');
        }
    }

    if !has_cjk {
        return (String::new(), String::new());
    }
    // Also add concatenated full pinyin without spaces so "jiantieban" matches directly
    let joined: String = full.split_whitespace().collect();
    if !joined.is_empty() && joined != full {
        full.push(' ');
        full.push_str(&joined);
    }
    (full, initials.trim().to_string())
}

#[derive(Debug, Default, Clone)]
pub struct ParsedQuery {
    pub kind_filter: Option<ClipKind>,
    pub app_filter: Option<String>,
    pub free_terms: Vec<String>,
    pub raw_free_text: String,
}

pub fn parse_search_query(raw: &str) -> ParsedQuery {
    let mut parsed = ParsedQuery::default();
    let mut free_parts = Vec::new();

    for token in raw.split_whitespace() {
        let lower = token.to_ascii_lowercase();
        if let Some(val) = lower.strip_prefix("type:") {
            parsed.kind_filter = match val {
                "img" | "image" => Some(ClipKind::Image),
                "code" => Some(ClipKind::Code),
                "link" | "url" => Some(ClipKind::Link),
                "color" => Some(ClipKind::Color),
                "file" | "files" => Some(ClipKind::Files),
                "html" => Some(ClipKind::Html),
                "rtf" => Some(ClipKind::Rtf),
                "text" => Some(ClipKind::Text),
                _ => None,
            };
        } else if let Some(val) = lower.strip_prefix("app:") {
            if !val.is_empty() {
                parsed.app_filter = Some(val.to_string());
            }
        } else {
            free_parts.push(token.to_string());
        }
    }

    parsed.raw_free_text = free_parts.join(" ");
    parsed.free_terms = free_parts;
    parsed
}

/// Builds a safe SQLite FTS5 `MATCH` expression from free search terms plus optional
/// `kind` and `app` filter predicates pushed directly into the inverted index.
pub fn build_fts_match_expr(
    terms: &[String],
    kind_filter: Option<ClipKind>,
    app_filter: Option<&str>,
) -> Option<String> {
    let mut clauses = Vec::new();
    if let Some(kind) = kind_filter {
        clauses.push(format!("kind_token : \"k_{}\"", kind.as_str()));
    }
    if let Some(app) = app_filter {
        let cleaned_app: String = app
            .chars()
            .filter(|c| c.is_alphanumeric() || is_cjk(*c))
            .collect();
        if !cleaned_app.is_empty() {
            clauses.push(format!("source_app_name : \"{cleaned_app}\"*"));
        }
    }
    for term in terms {
        let spaced = space_cjk_for_fts(term);
        for sub in spaced.split_whitespace() {
            let cleaned: String = sub
                .chars()
                .filter(|c| c.is_alphanumeric() || is_cjk(*c) || *c == '_')
                .collect();
            if cleaned.is_empty() {
                continue;
            }
            if cleaned.chars().all(is_cjk) {
                clauses.push(format!("\"{cleaned}\""));
            } else {
                clauses.push(format!("\"{cleaned}\"*"));
            }
        }
    }
    if clauses.is_empty() {
        None
    } else {
        Some(clauses.join(" AND "))
    }
}

#[inline]
pub fn is_cjk(c: char) -> bool {
    matches!(
        c as u32,
        0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0x20000..=0x2A6DF | 0xF900..=0xFAFF
    )
}
