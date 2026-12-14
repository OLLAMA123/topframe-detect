//! Typed scan policies. Desktop, CLI and browser requests share these options.
use serde::Serialize;
use serde_json::{Map, Value};

pub const PROFILES: [&str; 5] = ["balanced", "quick", "detailed", "cautious", "provenance"];
pub const IMAGE_VIEWS: [&str; 3] = ["adaptive", "single", "double"];

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Options {
    pub profile: String,
    pub threads: u32,
    pub idle_seconds: u32,
    pub cache_entries: u32,
    pub max_passages: u32,
    pub min_words: u32,
    pub verdict_words: u32,
    pub text_threshold: f64,
    pub image_threshold: f64,
    pub low_threshold: f64,
    pub disagreement: f64,
    pub image_views: String,
    pub thumbnail_side: u32,
    pub english_only: bool,
    pub strip_urls: bool,
    pub strip_repeated_lines: bool,
    pub report_passages: bool,
    pub metadata: bool,
    pub allow_animated: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            profile: "balanced".into(),
            threads: 2,
            idle_seconds: 8,
            cache_entries: 32,
            max_passages: 3,
            min_words: 35,
            verdict_words: 75,
            text_threshold: 0.80,
            image_threshold: 0.80,
            low_threshold: 0.20,
            disagreement: 0.55,
            image_views: "adaptive".into(),
            thumbnail_side: 128,
            english_only: true,
            strip_urls: false,
            strip_repeated_lines: false,
            report_passages: true,
            metadata: true,
            allow_animated: false,
        }
    }
}

const INTEGERS: [(&str, u32, u32); 7] = [
    ("threads", 1, 0), // upper bound is the CPU count, capped at 4
    ("idle_seconds", 2, 120),
    ("cache_entries", 0, 96),
    ("max_passages", 1, 6),
    ("min_words", 25, 250),
    ("verdict_words", 35, 450),
    ("thumbnail_side", 64, 512),
];
const FRACTIONS: [(&str, f64, f64); 4] = [
    ("text_threshold", 0.55, 0.99),
    ("image_threshold", 0.55, 0.99),
    ("low_threshold", 0.01, 0.45),
    ("disagreement", 0.25, 0.98),
];
pub const BOOLEANS: [&str; 6] = ["english_only", "strip_urls", "strip_repeated_lines", "report_passages", "metadata", "allow_animated"];

impl Options {
    pub fn profile(name: &str) -> Self {
        let base = Self::default();
        match name {
            "quick" => Self { profile: name.into(), idle_seconds: 4, max_passages: 1, image_views: "single".into(), text_threshold: 0.90, image_threshold: 0.90, ..base },
            "detailed" => Self { profile: name.into(), max_passages: 6, image_views: "double".into(), ..base },
            "cautious" => Self { profile: name.into(), text_threshold: 0.97, image_threshold: 0.95, verdict_words: 100, image_views: "double".into(), ..base },
            "provenance" => Self { profile: name.into(), idle_seconds: 4, ..base },
            _ => base,
        }
    }

    /// Start from the requested profile and accept only in-range overrides.
    pub fn parse(raw: Option<&Value>) -> Self {
        let Some(raw) = raw.and_then(Value::as_object) else { return Self::default() };
        let mut o = Self::profile(raw.get("profile").and_then(Value::as_str).unwrap_or("balanced"));
        let cpus = std::thread::available_parallelism().map_or(1, |n| n.get() as u32).min(4);
        for (key, low, high) in INTEGERS {
            let high = if high == 0 { cpus } else { high };
            if let Some(v) = raw.get(key).and_then(Value::as_f64).filter(|v| v.is_finite() && *v >= low as f64 && *v <= high as f64) {
                *o.int_mut(key) = v as u32;
            }
        }
        for (key, low, high) in FRACTIONS {
            if let Some(v) = raw.get(key).and_then(Value::as_f64).filter(|v| v.is_finite() && *v >= low && *v <= high) {
                *o.float_mut(key) = v;
            }
        }
        for key in BOOLEANS {
            if let Some(v) = raw.get(key).and_then(Value::as_bool) {
                *o.bool_mut(key) = v;
            }
        }
        if let Some(v) = raw.get("image_views").and_then(Value::as_str).filter(|v| IMAGE_VIEWS.contains(v)) {
            o.image_views = v.into();
        }
        o
    }

    pub fn as_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or_else(|_| Value::Object(Map::new()))
    }

    /// Stable identity for cache keys.
    pub fn key(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    fn int_mut(&mut self, key: &str) -> &mut u32 {
        match key {
            "threads" => &mut self.threads,
            "idle_seconds" => &mut self.idle_seconds,
            "cache_entries" => &mut self.cache_entries,
            "max_passages" => &mut self.max_passages,
            "min_words" => &mut self.min_words,
            "verdict_words" => &mut self.verdict_words,
            _ => &mut self.thumbnail_side,
        }
    }

    fn float_mut(&mut self, key: &str) -> &mut f64 {
        match key {
            "text_threshold" => &mut self.text_threshold,
            "image_threshold" => &mut self.image_threshold,
            "low_threshold" => &mut self.low_threshold,
            _ => &mut self.disagreement,
        }
    }

    pub fn bool_mut(&mut self, key: &str) -> &mut bool {
        match key {
            "english_only" => &mut self.english_only,
            "strip_urls" => &mut self.strip_urls,
            "strip_repeated_lines" => &mut self.strip_repeated_lines,
            "report_passages" => &mut self.report_passages,
            "metadata" => &mut self.metadata,
            _ => &mut self.allow_animated,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn profiles_and_bounds() {
        let o = Options::parse(Some(&json!({"profile": "quick", "max_passages": 9, "text_threshold": 0.7, "strip_urls": true, "image_views": "double"})));
        assert_eq!(o.max_passages, 1);
        assert_eq!(o.text_threshold, 0.7);
        assert!(o.strip_urls);
        assert_eq!(o.image_views, "double");
        assert_eq!(Options::parse(Some(&json!({"threads": 99}))).threads, 2);
        assert_eq!(Options::parse(Some(&json!({"profile": "nope"}))), Options::default());
        assert_eq!(Options::parse(None), Options::default());
    }
}
