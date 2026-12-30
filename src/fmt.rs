//! Formatting helpers matching Python's exact numeric and HTML output rules.

use std::path::Path;

pub fn mb(n: f64) -> String {
    format!("{:.1} MB", n / (1u64 << 20) as f64)
}

pub fn size(n: f64) -> String {
    if n >= (1u64 << 20) as f64 {
        format!("{:.1} MB", n / (1u64 << 20) as f64)
    } else if n >= (1u64 << 10) as f64 {
        format!("{:.1} KB", n / (1u64 << 10) as f64)
    } else if n.fract() == 0.0 {
        format!("{} B", n as i64)
    } else {
        format!("{n} B")
    }
}

pub fn pct(n: f64, total: f64) -> String {
    if total != 0.0 {
        format!("{:.1}%", (n / total) * 100.0)
    } else {
        "0%".to_string()
    }
}

/// Round using decimal representation and round-half-to-even to match Python `round(x, ndigits)`
/// (avoids double-rounding from multiplying by `10^digits` in binary float, preserves `-0.0` sign).
pub fn round_ties_even_digits(val: f64, digits: i32) -> f64 {
    let prec = digits.max(0) as usize;
    format!("{val:.prec$}").parse::<f64>().unwrap_or(val)
}

pub fn round_opt(val: Option<f64>, digits: i32) -> Option<f64> {
    val.map(|v| round_ties_even_digits(v, digits))
}

pub fn commas_u64(n: u64) -> String {
    let s = n.to_string();
    insert_commas(&s)
}

pub fn commas_i64(n: i64) -> String {
    if n < 0 {
        format!("-{}", commas_u64(n.unsigned_abs()))
    } else {
        commas_u64(n as u64)
    }
}

pub fn signed_commas(n: i64) -> String {
    if n >= 0 {
        format!("+{}", commas_u64(n as u64))
    } else {
        format!("-{}", commas_u64(n.unsigned_abs()))
    }
}

pub fn signed_rate(val: Option<f64>, unit: &str) -> String {
    match val {
        None => "n/a".to_string(),
        Some(v) => {
            let abs_fmt = format!("{:.1}", v.abs());
            let (int_part, frac_part) = abs_fmt.split_once('.').unwrap_or((&abs_fmt, "0"));
            let grouped = insert_commas(int_part);
            let sign = if v.is_sign_negative() { '-' } else { '+' };
            format!("{sign}{grouped}.{frac_part}{unit}")
        }
    }
}

fn insert_commas(digits: &str) -> String {
    let bytes = digits.as_bytes();
    let len = bytes.len();
    if len <= 3 {
        return digits.to_string();
    }
    let mut out = String::with_capacity(len + (len - 1) / 3);
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 && (len - i) % 3 == 0 {
            out.push(',');
        }
        out.push(b as char);
    }
    out
}

/// Escape `&`, `<`, `>`, `"`, `'` identically to Python `html.escape(s, quote=True)`.
pub fn html_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            other => out.push(other),
        }
    }
    out
}

/// Format a path as a `file://` URI matching Python `Path.as_uri()` basics for `--open`.
pub fn path_to_file_uri(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let prefix = if raw.starts_with('/') {
        "file://"
    } else {
        "file:///"
    };
    let mut out = String::from(prefix);
    for &b in raw.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' | b':' => {
                out.push(b as char);
            }
            _ => {
                out.push('%');
                out.push_str(&format!("{b:02X}"));
            }
        }
    }
    out
}

/// Match Python's `json.dumps(..., ensure_ascii=False, indent=2)` formatting,
/// including preserving insertion order for objects.
pub fn to_pretty_json<T: serde::Serialize>(value: &T) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(value)
}

/// Normalize Python's `str(path)` representation on Windows/Unix without verbatim `\\?\` prefix.
pub fn display_path(path: &Path) -> String {
    let s = path.to_string_lossy();
    if cfg!(windows) {
        if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
            return format!(r"\\{rest}");
        }
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            return rest.to_string();
        }
    }
    s.into_owned()
}

pub fn strip_verbatim(path: &Path) -> std::path::PathBuf {
    std::path::PathBuf::from(display_path(path))
}

/// Match Python `pathlib.Path.expanduser()` for leading `~`.
pub fn expand_user(raw: &str) -> std::path::PathBuf {
    if raw == "~" {
        if let Some(home) = home_dir() {
            return home;
        }
    } else if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
        if let Some(home) = home_dir() {
            return home.join(rest);
        }
    }
    std::path::PathBuf::from(raw)
}

pub fn home_dir() -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    {
        if let Some(profile) = std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()) {
            return Some(std::path::PathBuf::from(profile));
        }
        if let (Some(drive), Some(path)) = (
            std::env::var_os("HOMEDRIVE").filter(|v| !v.is_empty()),
            std::env::var_os("HOMEPATH").filter(|v| !v.is_empty()),
        ) {
            let mut combined = drive;
            combined.push(path);
            return Some(std::path::PathBuf::from(combined));
        }
        std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(std::path::PathBuf::from)
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(std::path::PathBuf::from)
    }
}

/// Python-like `repr()` for a string using single quotes when no single quote is inside.
pub fn py_repr_str(s: &str) -> String {
    if s.contains('\'') && !s.contains('"') {
        format!("\"{}\"", s.replace('\\', "\\\\"))
    } else {
        let escaped = s.replace('\\', "\\\\").replace('\'', "\\'");
        format!("'{escaped}'")
    }
}

/// Absolute resolved path without Windows `\\?\` verbatim prefix (matches Python `Path.resolve()`).
pub fn resolve_clean(path: &Path) -> std::path::PathBuf {
    match std::fs::canonicalize(path) {
        Ok(canon) => strip_verbatim(&canon),
        Err(_) => {
            if path.is_absolute() {
                path.to_path_buf()
            } else {
                std::env::current_dir()
                    .map(|cwd| cwd.join(path))
                    .unwrap_or_else(|_| path.to_path_buf())
            }
        }
    }
}

/// Check whether a byte slice is non-empty and purely ASCII digits.
pub fn is_ascii_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}
