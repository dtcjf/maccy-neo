use crate::model::{ClipKind, ClipMeta};

pub fn compute_content_hash(
    kind: ClipKind,
    text: Option<&str>,
    binary: Option<&[u8]>,
    files: &[String],
) -> String {
    let mut hasher = blake3::Hasher::new();
    let hash_kind = match kind {
        ClipKind::Image => "image",
        ClipKind::Files => "files",
        _ => "text",
    };
    hasher.update(hash_kind.as_bytes());
    hasher.update(&[0u8]);
    if let Some(t) = text {
        hasher.update(t.as_bytes());
        hasher.update(&[0u8]);
    }
    if let Some(b) = binary {
        hasher.update(b);
        hasher.update(&[0u8]);
    }
    for f in files {
        hasher.update(f.as_bytes());
        hasher.update(&[0u8]);
    }
    hasher.finalize().to_hex().to_string()
}

pub fn classify_text(raw: &str) -> (ClipKind, ClipMeta) {
    let trimmed = raw.trim();
    let line_count = raw.lines().count().max(1) as u32;
    let char_count = raw.chars().count() as u32;
    let mut meta = ClipMeta {
        line_count: Some(line_count),
        char_count: Some(char_count),
        ..Default::default()
    };

    if trimmed.is_empty() {
        return (ClipKind::Text, meta);
    }

    if !trimmed.contains('\n') {
        if let Some(rgb) = parse_color_rgb(trimmed) {
            meta.color_rgb = Some(rgb);
            return (ClipKind::Color, meta);
        }
        if let Some(domain) = parse_url_domain(trimmed) {
            meta.domain = Some(domain);
            return (ClipKind::Link, meta);
        }
    }

    if let Some(lang) = detect_code_language(trimmed) {
        meta.language = Some(lang.to_string());
        return (ClipKind::Code, meta);
    }

    (ClipKind::Text, meta)
}

pub fn parse_color_rgb(s: &str) -> Option<u32> {
    if let Some(hex) = s.strip_prefix('#') {
        match hex.len() {
            3 => {
                let r = u8::from_str_radix(&hex[0..1], 16).ok()?;
                let g = u8::from_str_radix(&hex[1..2], 16).ok()?;
                let b = u8::from_str_radix(&hex[2..3], 16).ok()?;
                return Some((((r * 17) as u32) << 16) | (((g * 17) as u32) << 8) | ((b * 17) as u32));
            }
            6 | 8 => {
                let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
                let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
                let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
                if hex.len() == 8 {
                    let _a = u8::from_str_radix(&hex[6..8], 16).ok()?;
                }
                return Some(((r as u32) << 16) | ((g as u32) << 8) | (b as u32));
            }
            _ => return None,
        }
    }

    let lower = s.to_ascii_lowercase();
    if let Some(inner) = lower
        .strip_prefix("rgb(")
        .or_else(|| lower.strip_prefix("rgba("))
        .and_then(|v| v.strip_suffix(')'))
    {
        let parts: Vec<&str> = inner.split(',').map(|p| p.trim()).collect();
        if parts.len() == 3 || parts.len() == 4 {
            let r: u8 = parts[0].parse().ok()?;
            let g: u8 = parts[1].parse().ok()?;
            let b: u8 = parts[2].parse().ok()?;
            return Some(((r as u32) << 16) | ((g as u32) << 8) | (b as u32));
        }
    }

    if let Some(inner) = lower
        .strip_prefix("hsl(")
        .or_else(|| lower.strip_prefix("hsla("))
        .and_then(|v| v.strip_suffix(')'))
    {
        let parts: Vec<&str> = inner.split(',').map(|p| p.trim()).collect();
        if parts.len() == 3 || parts.len() == 4 {
            let h: f32 = parts[0].trim_end_matches("deg").parse().ok()?;
            let s: f32 = parts[1].strip_suffix('%')?.parse::<f32>().ok()? / 100.0;
            let l: f32 = parts[2].strip_suffix('%')?.parse::<f32>().ok()? / 100.0;
            if (0.0..=1.0).contains(&s) && (0.0..=1.0).contains(&l) {
                return Some(hsl_to_rgb(h, s, l));
            }
        }
    }
    None
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> u32 {
    let h = h.rem_euclid(360.0);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r1, g1, b1) = match h as u32 {
        0..60 => (c, x, 0.0),
        60..120 => (x, c, 0.0),
        120..180 => (0.0, c, x),
        180..240 => (0.0, x, c),
        240..300 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let r = ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    let g = ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    let b = ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    (r << 16) | (g << 8) | b
}

pub fn rgb_to_hsl(rgb: u32) -> (u16, u8, u8) {
    let r = ((rgb >> 16) & 0xFF) as f32 / 255.0;
    let g = ((rgb >> 8) & 0xFF) as f32 / 255.0;
    let b = (rgb & 0xFF) as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let l = (max + min) / 2.0;
    let s = if d == 0.0 {
        0.0
    } else {
        d / (1.0 - (2.0 * l - 1.0).abs())
    };
    let h = if d == 0.0 {
        0.0
    } else if (max - r).abs() < f32::EPSILON {
        60.0 * (((g - b) / d).rem_euclid(6.0))
    } else if (max - g).abs() < f32::EPSILON {
        60.0 * (((b - r) / d) + 2.0)
    } else {
        60.0 * (((r - g) / d) + 4.0)
    };
    (
        h.round().rem_euclid(360.0) as u16,
        (s * 100.0).round().clamp(0.0, 100.0) as u8,
        (l * 100.0).round().clamp(0.0, 100.0) as u8,
    )
}

pub fn parse_url_domain(s: &str) -> Option<String> {
    if s.contains(char::is_whitespace) {
        return None;
    }
    let rest = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))?;
    let host_port = rest.split(['/', '?', '#']).next()?;
    let host = host_port.split('@').next_back()?.split(':').next()?;
    if host.is_empty() || !host.contains('.') {
        return None;
    }
    Some(host.to_ascii_lowercase())
}

pub fn detect_code_language(s: &str) -> Option<&'static str> {
    if ((s.starts_with('{') && s.ends_with('}')) || (s.starts_with('[') && s.ends_with(']')))
        && s.len() >= 2
        && serde_json::from_str::<serde_json::Value>(s).is_ok()
    {
        return Some("JSON");
    }

    let lines: Vec<&str> = s.lines().collect();
    if s.starts_with("SELECT ")
        || s.starts_with("INSERT INTO ")
        || s.starts_with("UPDATE ")
        || s.starts_with("CREATE TABLE ")
        || s.starts_with("select ")
    {
        return Some("SQL");
    }
    if s.starts_with("#!/") || s.starts_with("curl ") || s.starts_with("cargo ") || s.starts_with("git ") {
        return Some("Shell");
    }
    if lines.len() < 2 {
        return None;
    }

    let has_rust = s.contains("fn ") && (s.contains("->") || s.contains("let ") || s.contains("pub "));
    if has_rust || s.contains("impl ") || s.contains("use crate::") {
        return Some("Rust");
    }
    if (s.contains("function ") || s.contains("const ") || s.contains("export "))
        && (s.contains("=>") || s.contains('{'))
    {
        return Some("TypeScript/JS");
    }
    if s.contains("def ") && s.contains(':') && (s.contains("import ") || s.contains("return ")) {
        return Some("Python");
    }
    if s.contains("<!DOCTYPE") || (s.contains("<div") && s.contains("</div>")) {
        return Some("HTML");
    }

    let code_symbols = s
        .chars()
        .filter(|c| matches!(c, '{' | '}' | ';' | '(' | ')' | '=' | '[' | ']'))
        .count();
    let indented_lines = lines
        .iter()
        .filter(|l| l.starts_with("  ") || l.starts_with('\t'))
        .count();
    if code_symbols >= 6 && indented_lines >= 1 {
        return Some("Code");
    }
    None
}

pub fn accent_color_for_app(app_id: &str) -> u32 {
    let lower = app_id.to_ascii_lowercase();
    if lower.contains("vscode") || lower.contains("code") {
        return 0x007ACC;
    }
    if lower.contains("zed") {
        return 0x084CCF;
    }
    if lower.contains("chrome") || lower.contains("chromium") {
        return 0x3B82F6;
    }
    if lower.contains("safari") {
        return 0x0EA5E9;
    }
    if lower.contains("firefox") || lower.contains("zen") {
        return 0xF97316;
    }
    if lower.contains("terminal")
        || lower.contains("iterm")
        || lower.contains("ghostty")
        || lower.contains("wezterm")
        || lower.contains("alacritty")
    {
        return 0x10B981;
    }
    if lower.contains("figma") {
        return 0xA855F7;
    }
    if lower.contains("wechat") || lower.contains("xinweave") {
        return 0x22C55E;
    }
    if lower.contains("slack") {
        return 0xE11D48;
    }
    if lower.contains("finder") || lower.contains("explorer") {
        return 0x0284C7;
    }
    if lower.contains("notes") || lower.contains("obsidian") {
        return 0xEAB308;
    }

    const PALETTE: &[u32] = &[
        0x6366F1, // indigo
        0x3B82F6, // blue
        0x0EA5E9, // sky
        0x10B981, // emerald
        0xF59E0B, // amber
        0xF97316, // orange
        0xEC4899, // pink
        0x8B5CF6, // violet
        0x14B8A6, // teal
    ];
    let hash = blake3::hash(lower.as_bytes());
    let idx = (hash.as_bytes()[0] as usize) % PALETTE.len();
    PALETTE[idx]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_colors() {
        let (kind, meta) = classify_text("#3B82F6");
        assert_eq!(kind, ClipKind::Color);
        assert_eq!(meta.color_rgb, Some(0x3B82F6));

        let (kind, meta) = classify_text("#0f8");
        assert_eq!(kind, ClipKind::Color);
        assert_eq!(meta.color_rgb, Some(0x00FF88));

        let (kind, meta) = classify_text("rgba(255, 87, 51, 0.8)");
        assert_eq!(kind, ClipKind::Color);
        assert_eq!(meta.color_rgb, Some(0xFF5733));

        let (kind, meta) = classify_text("hsl(217, 91%, 60%)");
        assert_eq!(kind, ClipKind::Color);
        assert!(meta.color_rgb.is_some());
        let (h, s, l) = rgb_to_hsl(0x3B82F6);
        assert!((215..=219).contains(&h));
        assert!((89..=93).contains(&s));
        assert!((58..=62).contains(&l));
    }

    #[test]
    fn detects_links() {
        let (kind, meta) = classify_text("https://github.com/dtcjf/maccy-neo");
        assert_eq!(kind, ClipKind::Link);
        assert_eq!(meta.domain.as_deref(), Some("github.com"));
    }

    #[test]
    fn detects_code_and_json() {
        let (kind, meta) = classify_text(r#"{"name":"maccy-neo","light":true}"#);
        assert_eq!(kind, ClipKind::Code);
        assert_eq!(meta.language.as_deref(), Some("JSON"));

        let (kind, meta) = classify_text("pub fn main() -> Result<()> {\n    let x = 1;\n}");
        assert_eq!(kind, ClipKind::Code);
        assert_eq!(meta.language.as_deref(), Some("Rust"));
    }

    #[test]
    fn dedup_hash_is_stable() {
        let h1 = compute_content_hash(ClipKind::Text, Some("hello"), None, &[]);
        let h2 = compute_content_hash(ClipKind::Code, Some("hello"), None, &[]);
        assert_eq!(h1, h2);
    }
}
