use crate::model::ClipKind;
use anyhow::{Result, bail};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransformId {
    TrimWhitespace,
    SingleLine,
    SortLinesUnique,
    StripUrlTracking,
    JsonPretty,
    JsonMinify,
    Base64Encode,
    Base64Decode,
    UrlEncode,
    UrlDecode,
    TimestampConvert,
    ToUpperCase,
    ToLowerCase,
    ToCamelCase,
    ToSnakeCase,
    ToKebabCase,
    MaskSecrets,
    ExtractUrls,
    MarkdownQuote,
    MarkdownCodeBlock,
}

impl TransformId {
    pub const ALL: &'static [Self] = &[
        Self::TrimWhitespace,
        Self::SingleLine,
        Self::SortLinesUnique,
        Self::StripUrlTracking,
        Self::JsonPretty,
        Self::JsonMinify,
        Self::Base64Encode,
        Self::Base64Decode,
        Self::UrlEncode,
        Self::UrlDecode,
        Self::TimestampConvert,
        Self::ToUpperCase,
        Self::ToLowerCase,
        Self::ToCamelCase,
        Self::ToSnakeCase,
        Self::ToKebabCase,
        Self::MaskSecrets,
        Self::ExtractUrls,
        Self::MarkdownQuote,
        Self::MarkdownCodeBlock,
    ];

    pub fn label_zh(&self) -> &'static str {
        match self {
            Self::TrimWhitespace => "去除首尾空白",
            Self::SingleLine => "合并为单行",
            Self::SortLinesUnique => "按行排序并去重",
            Self::StripUrlTracking => "去除 URL 追踪参数 (utm/fbclid/spm)",
            Self::JsonPretty => "JSON 美化格式化",
            Self::JsonMinify => "JSON 压缩为单行",
            Self::Base64Encode => "Base64 编码",
            Self::Base64Decode => "Base64 解码",
            Self::UrlEncode => "URL 编码 (Percent-Encode)",
            Self::UrlDecode => "URL 解码",
            Self::TimestampConvert => "Unix 时间戳 ↔ 日期互转",
            Self::ToUpperCase => "转为全大写 (UPPERCASE)",
            Self::ToLowerCase => "转为全小写 (lowercase)",
            Self::ToCamelCase => "转为驼峰命名 (camelCase)",
            Self::ToSnakeCase => "转为蛇形命名 (snake_case)",
            Self::ToKebabCase => "转为短横线命名 (kebab-case)",
            Self::MaskSecrets => "敏感信息脱敏 (手机/邮箱/密钥)",
            Self::ExtractUrls => "提取全部 HTTP(S) 链接",
            Self::MarkdownQuote => "转为 Markdown 引用 (> )",
            Self::MarkdownCodeBlock => "包裹为 Markdown 代码块",
        }
    }

    pub fn category(&self) -> &'static str {
        match self {
            Self::TrimWhitespace | Self::SingleLine | Self::SortLinesUnique => "清洗",
            Self::StripUrlTracking | Self::ExtractUrls | Self::UrlEncode | Self::UrlDecode => {
                "链接"
            }
            Self::JsonPretty | Self::JsonMinify | Self::Base64Encode | Self::Base64Decode => "编解码",
            Self::TimestampConvert => "时间",
            Self::ToUpperCase
            | Self::ToLowerCase
            | Self::ToCamelCase
            | Self::ToSnakeCase
            | Self::ToKebabCase => "命名",
            Self::MaskSecrets => "隐私",
            Self::MarkdownQuote | Self::MarkdownCodeBlock => "格式",
        }
    }

    /// Returns a relevance rank (higher = shown first in Transform Palette for this clip).
    pub fn relevance(&self, kind: ClipKind, text: &str) -> u8 {
        let trimmed = text.trim();
        match self {
            Self::StripUrlTracking if kind == ClipKind::Link => 100,
            Self::UrlDecode if kind == ClipKind::Link && trimmed.contains('%') => 95,
            Self::UrlEncode if kind == ClipKind::Link => 80,
            Self::JsonPretty | Self::JsonMinify
                if (trimmed.starts_with('{') || trimmed.starts_with('['))
                    && serde_json::from_str::<serde_json::Value>(trimmed).is_ok() =>
            {
                100
            }
            Self::TimestampConvert if looks_like_timestamp_or_date(trimmed) => 98,
            Self::Base64Decode if looks_like_base64(trimmed) => 90,
            Self::SortLinesUnique | Self::SingleLine if trimmed.contains('\n') => 75,
            Self::MaskSecrets if looks_sensitive(trimmed) => 92,
            Self::ExtractUrls if trimmed.contains("http://") || trimmed.contains("https://") => 85,
            Self::MarkdownCodeBlock if kind == ClipKind::Code => 85,
            Self::TrimWhitespace if text != trimmed => 80,
            _ => 30,
        }
    }

    /// Returns all transforms ordered by smart relevance for the given clip.
    pub fn ranked_for(kind: ClipKind, text: &str) -> Vec<Self> {
        let mut list = Self::ALL.to_vec();
        list.sort_by_key(|a| std::cmp::Reverse(a.relevance(kind, text)));
        list
    }
}

pub fn apply_transform(id: TransformId, input: &str) -> Result<String> {
    match id {
        TransformId::TrimWhitespace => Ok(input
            .lines()
            .map(str::trim)
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_string()),
        TransformId::SingleLine => Ok(input.split_whitespace().collect::<Vec<_>>().join(" ")),
        TransformId::SortLinesUnique => {
            let mut lines: Vec<&str> = input
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .collect();
            lines.sort_unstable();
            lines.dedup();
            Ok(lines.join("\n"))
        }
        TransformId::StripUrlTracking => Ok(strip_url_tracking(input.trim())),
        TransformId::JsonPretty => {
            let val: serde_json::Value =
                serde_json::from_str(input.trim()).map_err(|e| anyhow::anyhow!("非有效 JSON：{e}"))?;
            Ok(serde_json::to_string_pretty(&val)?)
        }
        TransformId::JsonMinify => {
            let val: serde_json::Value =
                serde_json::from_str(input.trim()).map_err(|e| anyhow::anyhow!("非有效 JSON：{e}"))?;
            Ok(serde_json::to_string(&val)?)
        }
        TransformId::Base64Encode => Ok(base64_encode(input.as_bytes())),
        TransformId::Base64Decode => {
            let bytes = base64_decode(input.trim())?;
            String::from_utf8(bytes).map_err(|_| anyhow::anyhow!("解码结果不是有效 UTF-8 文本"))
        }
        TransformId::UrlEncode => Ok(percent_encode(input)),
        TransformId::UrlDecode => percent_decode(input),
        TransformId::TimestampConvert => convert_timestamp(input.trim()),
        TransformId::ToUpperCase => Ok(input.to_uppercase()),
        TransformId::ToLowerCase => Ok(input.to_lowercase()),
        TransformId::ToCamelCase => Ok(convert_case(input, CaseStyle::Camel)),
        TransformId::ToSnakeCase => Ok(convert_case(input, CaseStyle::Snake)),
        TransformId::ToKebabCase => Ok(convert_case(input, CaseStyle::Kebab)),
        TransformId::MaskSecrets => Ok(mask_secrets(input)),
        TransformId::ExtractUrls => {
            let urls = extract_urls(input);
            if urls.is_empty() {
                bail!("未在文本中找到 HTTP/HTTPS 链接");
            }
            Ok(urls.join("\n"))
        }
        TransformId::MarkdownQuote => Ok(input
            .lines()
            .map(|l| format!("> {l}"))
            .collect::<Vec<_>>()
            .join("\n")),
        TransformId::MarkdownCodeBlock => Ok(format!("```\n{}\n```", input.trim_end())),
    }
}

const TRACKING_PARAMS: &[&str] = &[
    "utm_source",
    "utm_medium",
    "utm_campaign",
    "utm_term",
    "utm_content",
    "utm_id",
    "fbclid",
    "gclid",
    "dclid",
    "msclkid",
    "igshid",
    "mc_cid",
    "mc_eid",
    "spm",
    "spm_id_from",
    "vd_source",
    "share_source",
    "share_medium",
    "share_plat",
    "share_session_id",
    "share_tag",
    "si",
    "ref",
    "ref_src",
    "ref_url",
    "feature",
    "from_spmid",
    "buvid",
    "is_story_h5",
];

fn strip_url_tracking(url: &str) -> String {
    let (before_hash, hash_part) = match url.split_once('#') {
        Some((a, b)) => (a, Some(b)),
        None => (url, None),
    };
    let Some((base, query)) = before_hash.split_once('?') else {
        return url.to_string();
    };
    let kept: Vec<&str> = query
        .split('&')
        .filter(|pair| {
            if pair.is_empty() {
                return false;
            }
            let key = pair.split('=').next().unwrap_or("").to_ascii_lowercase();
            !key.starts_with("utm_") && !TRACKING_PARAMS.contains(&key.as_str())
        })
        .collect();
    let mut out = base.to_string();
    if !kept.is_empty() {
        out.push('?');
        out.push_str(&kept.join("&"));
    }
    if let Some(h) = hash_part {
        out.push('#');
        out.push_str(h);
    }
    out
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn base64_decode(input: &str) -> Result<Vec<u8>> {
    let cleaned: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if cleaned.is_empty() {
        bail!("空输入无法 Base64 解码");
    }
    let val_of = |b: u8| -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' | b'-' => Some(62),
            b'/' | b'_' => Some(63),
            _ => None,
        }
    };
    let mut out = Vec::with_capacity(cleaned.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0u32;
    for b in cleaned {
        if b == b'=' {
            break;
        }
        let Some(v) = val_of(b) else {
            bail!("包含非法 Base64 字符");
        };
        buf = (buf << 6) | (v as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Ok(out)
}

fn looks_like_base64(s: &str) -> bool {
    s.len() >= 8
        && !s.contains(' ')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'-' | b'_'))
        && base64_decode(s)
            .ok()
            .and_then(|b| String::from_utf8(b).ok())
            .is_some_and(|decoded| decoded.chars().all(|c| !c.is_control() || c.is_whitespace()))
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn percent_decode(input: &str) -> Result<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3])
                .map_err(|_| anyhow::anyhow!("非法 URL 编码"))?;
            if let Ok(val) = u8::from_str_radix(hex, 16) {
                out.push(val);
                i += 3;
                continue;
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).map_err(|_| anyhow::anyhow!("URL 解码结果不是有效 UTF-8"))
}

fn looks_like_timestamp_or_date(s: &str) -> bool {
    if (s.len() == 10 || s.len() == 13) && s.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    s.len() >= 10
        && s.as_bytes().get(4) == Some(&b'-')
        && s.as_bytes().get(7) == Some(&b'-')
}

fn convert_timestamp(s: &str) -> Result<String> {
    if s.bytes().all(|b| b.is_ascii_digit()) && (s.len() == 10 || s.len() == 13) {
        let raw: i64 = s.parse()?;
        let secs = if s.len() == 13 { raw / 1000 } else { raw };
        let (y, m, d, hh, mm, ss) = unix_secs_to_utc_ymd_hms(secs);
        return Ok(format!(
            "{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}:{ss:02} UTC"
        ));
    }

    // Parse YYYY-MM-DD[ T]HH:MM:SS (UTC) -> Unix seconds
    let cleaned = s.trim_end_matches("UTC").trim_end_matches('Z').trim();
    let (date_part, time_part) = cleaned
        .split_once('T')
        .or_else(|| cleaned.split_once(' '))
        .unwrap_or((cleaned, "00:00:00"));
    let d_parts: Vec<&str> = date_part.split('-').collect();
    if d_parts.len() == 3 {
        let y: i64 = d_parts[0].parse()?;
        let m: u32 = d_parts[1].parse()?;
        let d: u32 = d_parts[2].parse()?;
        let t_parts: Vec<&str> = time_part.split(':').collect();
        let hh: u32 = t_parts.first().and_then(|v| v.parse().ok()).unwrap_or(0);
        let mm: u32 = t_parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
        let ss: u32 = t_parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(0);
        let secs = ymd_hms_to_unix_secs(y, m, d, hh, mm, ss)?;
        return Ok(secs.to_string());
    }

    // Fallback: return current Unix timestamp
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_secs();
    bail!("未识别为 10/13 位时间戳或 YYYY-MM-DD 日期（当前 Unix 时间戳：{now}）")
}

/// Howard Hinnant's civil-from-days algorithm (UTC).
fn unix_secs_to_utc_ymd_hms(secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400) as u32;
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;
    let ss = rem % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u32;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y + 1 } else { y };
    (year, m, d, hh, mm, ss)
}

fn ymd_hms_to_unix_secs(y: i64, m: u32, d: u32, hh: u32, mm: u32, ss: u32) -> Result<i64> {
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || hh > 23 || mm > 59 || ss > 59 {
        bail!("日期或时间字段超出合法范围");
    }
    let y_adj = if m <= 2 { y - 1 } else { y };
    let era = if y_adj >= 0 { y_adj } else { y_adj - 399 } / 400;
    let yoe = (y_adj - era * 400) as u32;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe as i64 - 719_468;
    Ok(days * 86_400 + (hh as i64) * 3600 + (mm as i64) * 60 + ss as i64)
}

#[derive(Clone, Copy)]
enum CaseStyle {
    Camel,
    Snake,
    Kebab,
}

fn split_identifier_words(s: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = s.chars().collect();
    for (idx, &ch) in chars.iter().enumerate() {
        if !ch.is_alphanumeric() {
            if !cur.is_empty() {
                words.push(std::mem::take(&mut cur));
            }
            continue;
        }
        if ch.is_uppercase()
            && !cur.is_empty()
            && idx > 0
            && (chars[idx - 1].is_lowercase()
                || chars.get(idx + 1).is_some_and(|n| n.is_lowercase()))
        {
            words.push(std::mem::take(&mut cur));
        }
        cur.push(ch.to_ascii_lowercase());
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words
}

fn convert_case(input: &str, style: CaseStyle) -> String {
    input
        .lines()
        .map(|line| {
            let words = split_identifier_words(line);
            match style {
                CaseStyle::Snake => words.join("_"),
                CaseStyle::Kebab => words.join("-"),
                CaseStyle::Camel => {
                    let mut out = String::new();
                    for (i, w) in words.into_iter().enumerate() {
                        if i == 0 {
                            out.push_str(&w);
                        } else {
                            let mut chars = w.chars();
                            if let Some(first) = chars.next() {
                                out.push(first.to_ascii_uppercase());
                                out.push_str(chars.as_str());
                            }
                        }
                    }
                    out
                }
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn looks_sensitive(s: &str) -> bool {
    s.contains("sk-")
        || s.contains("ghp_")
        || s.contains("Bearer ")
        || s.contains('@')
        || s.bytes().filter(|b| b.is_ascii_digit()).count() >= 11
}

fn mask_secrets(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for line in input.lines() {
        if !out.is_empty() {
            out.push('\n');
        }
        let tokens: Vec<String> = line
            .split_inclusive(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '"' | '\''))
            .map(mask_token)
            .collect();
        out.push_str(&tokens.concat());
    }
    out
}

fn mask_token(tok: &str) -> String {
    let split_at = tok
        .find(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '"' | '\''))
        .unwrap_or(tok.len());
    let (word, suffix) = tok.split_at(split_at);

    // 1. API keys / tokens (sk-..., ghp_..., gho_..., AIza..., AKIA...)
    if (word.starts_with("sk-")
        || word.starts_with("ghp_")
        || word.starts_with("gho_")
        || word.starts_with("AIza")
        || word.starts_with("AKIA")
        || word.starts_with("xoxb-"))
        && word.len() >= 12
    {
        let head: String = word.chars().take(6).collect();
        let tail: String = word
            .chars()
            .rev()
            .take(4)
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        return format!("{head}****{tail}{suffix}");
    }

    // 2. Email addresses
    if let Some((user, domain)) = word.split_once('@')
        && !user.is_empty()
        && domain.contains('.')
    {
        let first = user.chars().next().unwrap_or('*');
        return format!("{first}***@{domain}{suffix}");
    }

    // 3. Mainland China mobile (11 digits starting with 1)
    if word.len() == 11 && word.starts_with('1') && word.bytes().all(|b| b.is_ascii_digit()) {
        return format!("{}****{}{suffix}", &word[..3], &word[7..]);
    }

    // 4. 18-char ID number
    if word.len() == 18
        && word[..17].bytes().all(|b| b.is_ascii_digit())
        && (word.as_bytes()[17].is_ascii_digit() || matches!(word.as_bytes()[17], b'X' | b'x'))
    {
        return format!("{}**********{}{suffix}", &word[..4], &word[14..]);
    }

    tok.to_string()
}

fn extract_urls(input: &str) -> Vec<String> {
    let mut urls = Vec::new();
    for raw in input.split_whitespace() {
        let cleaned = raw.trim_matches(|c: char| {
            matches!(
                c,
                '(' | ')' | '[' | ']' | '<' | '>' | '"' | '\'' | ',' | ';' | '。' | '，'
            )
        });
        if (cleaned.starts_with("https://") || cleaned.starts_with("http://"))
            && cleaned.len() > 10
            && !urls.iter().any(|u| u == cleaned)
        {
            urls.push(cleaned.to_string());
        }
    }
    urls
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transforms_json_url_base64_case_timestamp_and_secrets() {
        let stripped = apply_transform(
            TransformId::StripUrlTracking,
            "https://example.com/post?id=42&utm_source=twitter&fbclid=abc#sec",
        )
        .unwrap();
        assert_eq!(stripped, "https://example.com/post?id=42#sec");

        let pretty = apply_transform(TransformId::JsonPretty, r#"{"a":1,"b":[2,3]}"#).unwrap();
        assert!(pretty.contains('\n'));
        let mini = apply_transform(TransformId::JsonMinify, &pretty).unwrap();
        assert_eq!(mini, r#"{"a":1,"b":[2,3]}"#);

        let b64 = apply_transform(TransformId::Base64Encode, "Maccy-Neo 剪贴板").unwrap();
        let dec = apply_transform(TransformId::Base64Decode, &b64).unwrap();
        assert_eq!(dec, "Maccy-Neo 剪贴板");

        assert_eq!(
            apply_transform(TransformId::ToSnakeCase, "helloWorldAPI").unwrap(),
            "hello_world_api"
        );
        assert_eq!(
            apply_transform(TransformId::ToCamelCase, "hello_world_api").unwrap(),
            "helloWorldApi"
        );
        assert_eq!(
            apply_transform(TransformId::ToKebabCase, "HelloWorld").unwrap(),
            "hello-world"
        );

        let utc = apply_transform(TransformId::TimestampConvert, "1700000000").unwrap();
        assert_eq!(utc, "2023-11-14 22:13:20 UTC");
        let back = apply_transform(TransformId::TimestampConvert, &utc).unwrap();
        assert_eq!(back, "1700000000");

        let masked = apply_transform(
            TransformId::MaskSecrets,
            "phone 13812345678 email test@example.com key sk-1234567890abcdef",
        )
        .unwrap();
        assert!(masked.contains("138****5678"));
        assert!(masked.contains("t***@example.com"));
        assert!(masked.contains("sk-123****cdef"));
    }
}
