use crate::theme::ThemePalette;
use gpui::{HighlightStyle, StyledText};
use std::ops::Range;

const MAX_HIGHLIGHT_BYTES: usize = 8192;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TokenKind {
    Keyword,
    String,
    Comment,
    Number,
    Type,
    Key,
}

/// Renders lightweight, zero-dependency syntax-highlighted `StyledText` for cards and Quick Look.
pub fn highlight_code(text: &str, language: Option<&str>, theme: &ThemePalette) -> StyledText {
    let raw_spans = tokenize_code(text, language);
    if raw_spans.is_empty() {
        return StyledText::new(text.to_string());
    }
    let highlights: Vec<(Range<usize>, HighlightStyle)> = raw_spans
        .into_iter()
        .map(|(range, kind)| {
            let color = match kind {
                TokenKind::Keyword => theme.syn_keyword,
                TokenKind::String => theme.syn_string,
                TokenKind::Comment => theme.syn_comment,
                TokenKind::Number => theme.syn_number,
                TokenKind::Type => theme.syn_type,
                TokenKind::Key => theme.syn_key,
            };
            (range, HighlightStyle::color(color.into()))
        })
        .collect();
    StyledText::new(text.to_string()).with_highlights(highlights)
}

fn tokenize_code(text: &str, language: Option<&str>) -> Vec<(Range<usize>, TokenKind)> {
    let lang = language.unwrap_or("").to_ascii_lowercase();
    let is_json = lang == "json";
    let is_sql = lang == "sql";
    let hash_comment = matches!(lang.as_str(), "python" | "shell" | "yaml" | "toml" | "bash");
    let dash_comment = is_sql;

    let mut limit = text.len().min(MAX_HIGHLIGHT_BYTES);
    while limit > 0 && !text.is_char_boundary(limit) {
        limit -= 1;
    }
    let bytes = &text.as_bytes()[..limit];
    let len = bytes.len();
    let mut i = 0usize;
    let mut spans: Vec<(Range<usize>, TokenKind)> = Vec::new();

    while i < len {
        let b = bytes[i];

        // 1. Line comments: `//`, `#` (Python/Shell/YAML), `--` (SQL)
        if (b == b'/' && i + 1 < len && bytes[i + 1] == b'/')
            || (hash_comment && b == b'#')
            || (dash_comment && b == b'-' && i + 1 < len && bytes[i + 1] == b'-')
        {
            let start = i;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            spans.push((start..i, TokenKind::Comment));
            continue;
        }

        // 2. Block comments: `/* ... */`
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            let start = i;
            i += 2;
            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(len);
            spans.push((start..i, TokenKind::Comment));
            continue;
        }

        // 3. String literals: "...", '...', `...`
        if b == b'"' || b == b'\'' || b == b'`' {
            let quote = b;
            let start = i;
            i += 1;
            while i < len {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                    continue;
                }
                if bytes[i] == quote {
                    i += 1;
                    break;
                }
                if bytes[i] == b'\n' && quote != b'`' {
                    break;
                }
                i += 1;
            }
            // In JSON, `"key":` gets distinct key highlighting.
            let mut kind = TokenKind::String;
            if is_json && quote == b'"' {
                let mut look = i;
                while look < len && bytes[look].is_ascii_whitespace() {
                    look += 1;
                }
                if look < len && bytes[look] == b':' {
                    kind = TokenKind::Key;
                }
            }
            spans.push((start..i, kind));
            continue;
        }

        // 4. Numeric literals
        if b.is_ascii_digit()
            && (i == 0 || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_'))
        {
            let start = i;
            i += 1;
            while i < len
                && (bytes[i].is_ascii_hexdigit()
                    || matches!(bytes[i], b'.' | b'_' | b'x' | b'X' | b'b' | b'o'))
            {
                i += 1;
            }
            spans.push((start..i, TokenKind::Number));
            continue;
        }

        // 5. Identifiers / Keywords / Types
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            let word = &text[start..i];
            if is_keyword(word, is_sql) {
                spans.push((start..i, TokenKind::Keyword));
            } else if matches!(word, "true" | "false" | "null" | "None" | "True" | "False") {
                spans.push((start..i, TokenKind::Number));
            } else if !is_json
                && word.len() >= 2
                && word.as_bytes()[0].is_ascii_uppercase()
                && word.as_bytes().iter().any(|c| c.is_ascii_lowercase())
            {
                spans.push((start..i, TokenKind::Type));
            }
            continue;
        }

        // Advance cleanly by UTF-8 character width.
        let ch_len = text[i..limit]
            .chars()
            .next()
            .map_or(1, char::len_utf8);
        i += ch_len;
    }

    spans
}

fn is_keyword(word: &str, is_sql: bool) -> bool {
    if is_sql {
        return matches!(
            word.to_ascii_uppercase().as_str(),
            "SELECT"
                | "FROM"
                | "WHERE"
                | "INSERT"
                | "INTO"
                | "UPDATE"
                | "DELETE"
                | "CREATE"
                | "TABLE"
                | "ALTER"
                | "DROP"
                | "JOIN"
                | "LEFT"
                | "RIGHT"
                | "INNER"
                | "ON"
                | "GROUP"
                | "ORDER"
                | "BY"
                | "LIMIT"
                | "OFFSET"
                | "AND"
                | "OR"
                | "NOT"
                | "AS"
                | "IN"
                | "IS"
                | "VALUES"
                | "SET"
                | "DESC"
                | "ASC"
                | "WITH"
        );
    }

    matches!(
        word,
        "fn" | "pub"
            | "let"
            | "mut"
            | "const"
            | "static"
            | "struct"
            | "enum"
            | "impl"
            | "trait"
            | "type"
            | "mod"
            | "use"
            | "crate"
            | "self"
            | "Self"
            | "super"
            | "match"
            | "if"
            | "else"
            | "elif"
            | "for"
            | "in"
            | "while"
            | "loop"
            | "break"
            | "continue"
            | "return"
            | "async"
            | "await"
            | "move"
            | "where"
            | "unsafe"
            | "function"
            | "var"
            | "export"
            | "import"
            | "from"
            | "default"
            | "class"
            | "interface"
            | "extends"
            | "new"
            | "try"
            | "catch"
            | "finally"
            | "throw"
            | "def"
            | "with"
            | "as"
            | "except"
            | "yield"
            | "lambda"
            | "pass"
            | "raise"
            | "then"
            | "fi"
            | "do"
            | "done"
            | "echo"
            | "curl"
            | "cargo"
            | "git"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlights_rust_json_and_chinese_comments_safely() {
        let rust_code = "pub fn main() -> Result<()> {\n    // 中文注释\n    let count = 42;\n    println!(\"你好\");\n}";
        let spans = tokenize_code(rust_code, Some("Rust"));
        assert!(!spans.is_empty());
        let mut prev_end = 0usize;
        for (r, _) in &spans {
            assert!(r.start >= prev_end);
            assert!(rust_code.is_char_boundary(r.start));
            assert!(rust_code.is_char_boundary(r.end));
            prev_end = r.end;
        }

        let json_code = r#"{"name": "maccy-neo", "memory_mb": 14, "fast": true}"#;
        let jspans = tokenize_code(json_code, Some("JSON"));
        assert!(jspans.iter().any(|(_, k)| *k == TokenKind::Key));
        assert!(jspans.iter().any(|(_, k)| *k == TokenKind::String));
        assert!(jspans.iter().any(|(_, k)| *k == TokenKind::Number));
    }
}
