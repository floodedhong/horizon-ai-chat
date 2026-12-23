//! Minimal JSON builder/escaping helpers (Rust-side, no serde dependency).

use std::fmt::Write;

pub fn push_json_string(out: &mut String, value: &str) {
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

pub fn push_json_number(out: &mut String, value: f64) {
    if value.is_finite() {
        let rounded = (value * 100.0).round() / 100.0;
        let _ = write!(out, "{rounded:.2}");
    } else {
        out.push_str("0.0");
    }
}

pub fn push_json_bool(out: &mut String, value: bool) {
    out.push_str(if value { "true" } else { "false" });
}

#[allow(dead_code)]
pub fn json_stringify(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    push_json_string(&mut out, value);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_text() {
        assert_eq!(json_stringify("a\"b\\c\n\t\u{0001}"), "\"a\\\"b\\\\c\\n\\t\\u0001\"");
        assert_eq!(json_stringify("豆包"), "\"豆包\"");
    }
}
