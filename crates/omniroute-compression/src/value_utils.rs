//! CNV-1 W29 — portable chunk/value utility parity.
//!
//! Pure, dependency-light ports of deterministic helpers from the OmniRoute
//! TypeScript runtime. No default runtime wiring, no FS/Node calls. The
//! source-of-truth semantics are:
//!
//! - `open-sse/utils/number.ts` → `clamp01`
//! - `open-sse/services/usage/scalars.ts` → `clamp_percentage`, `round_currency`
//! - `open-sse/services/combo/comboPredicates.ts` → `clamp_combo_depth`
//! - `open-sse/executors/gtts.ts` → `normalize_gtts_lang`, `chunk_gtts_text`
//!
//! `chunk_gtts_text` counts UTF-16 code units to match JS `String.length`
//! exactly, including non-BMP characters (surrogate pairs count as two).

use regex::Regex;
use serde_json::Value;

/// `Math.max(0, Math.min(100, value))` — NaN propagates as in JS.
pub fn clamp_percentage(value: f64) -> f64 {
    if value.is_nan() {
        return f64::NAN;
    }
    value.clamp(0.0, 100.0)
}

/// `Number.isFinite(value) ? Math.min(1, Math.max(0, value)) : 0`.
pub fn clamp01(value: f64) -> f64 {
    if !value.is_finite() {
        return 0.0;
    }
    value.clamp(0.0, 1.0)
}

/// JS `Math.round` semantics: half rounds toward +∞ (unlike Rust `f64::round`).
fn js_round(value: f64) -> f64 {
    if !value.is_finite() {
        return value;
    }
    (value + 0.5).floor()
}

/// `Math.round(value * 100) / 100`.
pub fn round_currency(value: f64) -> f64 {
    js_round(value * 100.0) / 100.0
}

/// Defaults and ceiling from `open-sse/services/combo/comboPredicates.ts`.
pub const MAX_COMBO_DEPTH: i64 = 3;
pub const MAX_COMBO_DEPTH_HARD_CAP: i64 = 10;

/// JS `Number(value)` coercion for the scalar cases used by combo config.
/// Arrays/objects coerce to NaN here (documented subset, not full JS ToNumber).
fn js_number(value: &Value) -> f64 {
    match value {
        Value::Null => 0.0,
        Value::Bool(true) => 1.0,
        Value::Bool(false) => 0.0,
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(s) => {
            let t = s.trim();
            if t.is_empty() {
                return 0.0;
            }
            if t == "Infinity" || t == "+Infinity" {
                return f64::INFINITY;
            }
            if t == "-Infinity" {
                return f64::NEG_INFINITY;
            }
            if t == "NaN" {
                return f64::NAN;
            }
            if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
                return i64::from_str_radix(hex, 16)
                    .map(|n| n as f64)
                    .unwrap_or(f64::NAN);
            }
            t.parse::<f64>().unwrap_or(f64::NAN)
        }
        Value::Array(_) | Value::Object(_) => f64::NAN,
    }
}

/// `Math.floor(Number(value))`, defaulting to [`MAX_COMBO_DEPTH`] when the
/// coerced number is non-finite or below 1, then capped at
/// [`MAX_COMBO_DEPTH_HARD_CAP`].
pub fn clamp_combo_depth(value: &Value) -> i64 {
    let n = js_number(value).floor();
    if !n.is_finite() || n < 1.0 {
        return MAX_COMBO_DEPTH;
    }
    (n as i64).min(MAX_COMBO_DEPTH_HARD_CAP)
}

/// Google TTS per-request character ceiling.
pub const GOOGLE_TTS_MAX_CHARS: usize = 100;

/// `^[a-z]{2,3}(-[A-Za-z0-9]{2,8})?$` with English fallback.
pub fn normalize_gtts_lang(lang: &str) -> String {
    let value = lang.trim();
    let pattern = Regex::new(r"^[a-z]{2,3}(-[A-Za-z0-9]{2,8})?$")
        .expect("static language pattern must compile");
    if pattern.is_match(value) {
        value.to_string()
    } else {
        "en".to_string()
    }
}

fn trim_units(units: &[u16]) -> Vec<u16> {
    String::from_utf16_lossy(units)
        .trim()
        .encode_utf16()
        .collect()
}

/// Split text into chunks of at most `max_chars` UTF-16 units, preferring
/// whitespace boundaries and hard-splitting when a single word is too long.
///
/// Defensive deviation: `max_chars == 0` returns `[]` (the JS loop would never
/// advance). All other cases follow `chunkGttsText` from `gtts.ts`.
pub fn chunk_gtts_text(text: &str, max_chars: usize) -> Vec<String> {
    if max_chars == 0 {
        return vec![];
    }
    let trimmed = text.trim();
    let units: Vec<u16> = trimmed.encode_utf16().collect();
    if units.is_empty() {
        return vec![];
    }
    if units.len() <= max_chars {
        return vec![String::from_utf16_lossy(&units)];
    }

    let mut chunks = Vec::new();
    let mut remaining = units;
    while remaining.len() > max_chars {
        // JS scans `remaining[i]` from i = maxChars down to 1 (the whitespace
        // at the boundary is allowed because slice(0, i) excludes it).
        let mut split_at = None;
        for i in (1..=max_chars).rev() {
            if i < remaining.len() {
                if let Some(c) = char::from_u32(remaining[i] as u32) {
                    if c.is_whitespace() {
                        split_at = Some(i);
                        break;
                    }
                }
            }
        }
        let at = split_at.unwrap_or(max_chars);
        let head = trim_units(&remaining[..at]);
        if !head.is_empty() {
            chunks.push(String::from_utf16_lossy(&head));
        }
        remaining = trim_units(&remaining[at..]);
    }
    let tail = trim_units(&remaining);
    if !tail.is_empty() {
        chunks.push(String::from_utf16_lossy(&tail));
    }
    chunks
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn clamp01_matches_js_finite_and_nonfinite() {
        assert_eq!(clamp01(0.5), 0.5);
        assert_eq!(clamp01(-2.0), 0.0);
        assert_eq!(clamp01(7.0), 1.0);
        assert_eq!(clamp01(f64::NAN), 0.0);
        assert_eq!(clamp01(f64::INFINITY), 0.0);
        assert_eq!(clamp01(f64::NEG_INFINITY), 0.0);
    }

    #[test]
    fn clamp_percentage_keeps_nan_and_clamps_infinities() {
        assert_eq!(clamp_percentage(-5.0), 0.0);
        assert_eq!(clamp_percentage(150.0), 100.0);
        assert_eq!(clamp_percentage(42.5), 42.5);
        assert!(clamp_percentage(f64::NAN).is_nan());
        assert_eq!(clamp_percentage(f64::INFINITY), 100.0);
    }

    #[test]
    fn round_currency_uses_js_half_toward_positive_infinity() {
        assert_eq!(round_currency(1.005), 1.0);
        assert_eq!(round_currency(-1.5), -1.5);
        assert_eq!(round_currency(1.5), 1.5);
        assert_eq!(round_currency(0.0), 0.0);
    }

    #[test]
    fn clamp_combo_depth_handles_scalar_json_coercion() {
        assert_eq!(clamp_combo_depth(&json!(5)), 5);
        assert_eq!(clamp_combo_depth(&json!(20)), MAX_COMBO_DEPTH_HARD_CAP);
        assert_eq!(clamp_combo_depth(&json!(0)), MAX_COMBO_DEPTH);
        assert_eq!(clamp_combo_depth(&json!(2.9)), 2);
        assert_eq!(clamp_combo_depth(&json!("7")), 7);
        assert_eq!(clamp_combo_depth(&json!("0x10")), MAX_COMBO_DEPTH_HARD_CAP);
        assert_eq!(clamp_combo_depth(&json!(null)), MAX_COMBO_DEPTH);
        assert_eq!(clamp_combo_depth(&json!(true)), 1);
        assert_eq!(clamp_combo_depth(&json!("NaN")), MAX_COMBO_DEPTH);
        assert_eq!(clamp_combo_depth(&json!([])), MAX_COMBO_DEPTH);
    }

    #[test]
    fn normalize_gtts_lang_matches_pattern_and_falls_back() {
        assert_eq!(normalize_gtts_lang(" en "), "en");
        assert_eq!(normalize_gtts_lang("en-US"), "en-US");
        assert_eq!(normalize_gtts_lang("pt-br123"), "pt-br123");
        assert_eq!(normalize_gtts_lang("EN"), "en");
        assert_eq!(normalize_gtts_lang("english"), "en");
        assert_eq!(normalize_gtts_lang(""), "en");
    }

    #[test]
    fn chunk_gtts_text_short_and_exact_limit() {
        assert!(chunk_gtts_text("  ", GOOGLE_TTS_MAX_CHARS).is_empty());
        assert_eq!(chunk_gtts_text(" hello ", 100), vec!["hello"]);
        let exact = "a".repeat(100);
        assert_eq!(chunk_gtts_text(&exact, 100), vec![exact]);
    }

    #[test]
    fn chunk_gtts_text_prefers_whitespace_boundary() {
        let mut text = "a".repeat(50);
        text.push(' ');
        text.push_str(&"b".repeat(60));
        assert_eq!(
            chunk_gtts_text(&text, 100),
            vec!["a".repeat(50), "b".repeat(60)]
        );
    }

    #[test]
    fn chunk_gtts_text_hard_splits_long_word() {
        let text = "z".repeat(250);
        let chunks = chunk_gtts_text(&text, 100);
        assert_eq!(
            chunks,
            vec!["z".repeat(100), "z".repeat(100), "z".repeat(50)]
        );
    }

    #[test]
    fn chunk_gtts_text_counts_utf16_units_like_js() {
        let text = "😀".repeat(60);
        let chunks = chunk_gtts_text(&text, 100);
        assert_eq!(chunks, vec!["😀".repeat(50), "😀".repeat(10)]);
    }

    #[test]
    fn chunk_gtts_text_zero_limit_is_defensive_empty() {
        assert!(chunk_gtts_text("anything", 0).is_empty());
    }
}
