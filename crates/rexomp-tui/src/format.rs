//! Field formats and `{…}` templates (§18.3).
//!
//! A template is text with `{path}` holes. Pipes apply formats (`{age|age}`, `{title|trunc:30}`)
//! or choose text: `{stale| · stale}` shows the text when `stale` is set, and
//! `{refreshing|↻ refreshing…|updated {fetched_at|ago} ago}` picks one of two, each itself a
//! template.

use serde_json::Value;

/// What a template's paths read.
pub trait Vars {
    fn value(&self, path: &str) -> Value;
    /// Unix milliseconds now.
    fn now(&self) -> u64;
}

pub struct Format;

impl Format {
    pub const NAMES: [&'static str; 17] = [
        "age", "ago", "in", "time", "hm", "date", "pct", "bytes", "upper", "lower", "icon",
        "pr_state", "model", "count", "json", "ci", "reset",
    ];
    /// The formats whose text changes with the clock.
    pub const TICKING: [&'static str; 3] = ["ago", "in", "reset"];

    /// Whether `spec` names a format: a known name, `trunc:N`, `join:SEP` or a `#{}` pattern.
    pub fn known(spec: &str) -> bool {
        Self::NAMES.contains(&spec)
            || spec
                .strip_prefix("trunc:")
                .is_some_and(|n| n.parse::<usize>().is_ok())
            || spec.starts_with("join:")
            || spec.contains("{}")
    }

    pub fn apply(spec: &str, value: &Value, now_ms: u64) -> String {
        let text = Self::text(value);
        match spec {
            "age" => Self::number(value).map_or(text, |secs| Self::duration(secs.max(0.0) as u64)),
            "ago" => Self::number(value).map_or(text, |ms| {
                Self::duration(now_ms.saturating_sub(ms as u64) / 1000)
            }),
            "in" => Self::number(value).map_or(text, |ms| {
                Self::duration((ms as u64).saturating_sub(now_ms) / 1000)
            }),
            "time" => Self::local(value, "%H:%M:%S"),
            "hm" => Self::local(value, "%H:%M"),
            "date" => Self::local(value, "%a %b %-d"),
            // `↻ HH:MM` today, else `↻ Ddd HH:MM`.
            "reset" => {
                let Some(ms) = Self::number(value) else {
                    return String::new();
                };
                let same_day = Self::local(&Value::from(now_ms), "%F")
                    == Self::local(&Value::from(ms as u64), "%F");
                let at = Self::local(value, if same_day { "%H:%M" } else { "%a %H:%M" });
                format!("↻ {at}")
            }
            "pct" => Self::number(value).map_or(text, |n| format!("{}%", n.round() as i64)),
            "bytes" => Self::number(value).map_or(text, |n| {
                let units = ["B", "K", "M", "G", "T"];
                let mut size = n;
                let mut unit = 0;
                while size >= 1024.0 && unit + 1 < units.len() {
                    size /= 1024.0;
                    unit += 1;
                }
                if unit == 0 {
                    format!("{size}B")
                } else {
                    format!("{size:.1}{}", units[unit])
                }
            }),
            "upper" => text.to_uppercase(),
            "lower" => text.to_lowercase(),
            "icon" => {
                if value.is_null() || text.is_empty() {
                    String::new()
                } else {
                    "●".to_owned()
                }
            }
            "ci" => match text.as_str() {
                "ok" => "✓",
                "running" => "◐",
                "failed" => "✗",
                _ => "–",
            }
            .to_owned(),
            "pr_state" => {
                if text.is_empty() {
                    "-".to_owned()
                } else {
                    text.to_lowercase()
                }
            }
            "model" => Self::model(&text),
            "count" => match value {
                Value::Array(items) => items.len().to_string(),
                Value::Object(map) => map.len().to_string(),
                Value::Null => "0".to_owned(),
                _ => text,
            },
            "json" => value.to_string(),
            spec if spec.starts_with("trunc:") => {
                let n = spec[6..].parse().unwrap_or(usize::MAX);
                crate::text::cut(&text, n)
            }
            spec if spec.starts_with("join:") => match value {
                Value::Array(items) => items
                    .iter()
                    .map(Self::text)
                    .collect::<Vec<_>>()
                    .join(&spec[5..]),
                _ => text,
            },
            pattern if pattern.contains("{}") => {
                if text.is_empty() {
                    String::new()
                } else {
                    pattern.replacen("{}", &text, 1)
                }
            }
            _ => text,
        }
    }

    /// A value as display text, cleaned of control characters.
    pub fn text(value: &Value) -> String {
        crate::text::clean(&match value {
            Value::Null => String::new(),
            Value::String(s) => s.clone(),
            Value::Number(n) => n.to_string(),
            Value::Bool(b) => b.to_string(),
            other => other.to_string(),
        })
    }

    fn number(value: &Value) -> Option<f64> {
        match value {
            Value::Number(n) => n.as_f64(),
            Value::String(s) => s.parse().ok(),
            _ => None,
        }
    }

    /// `45s 12m 2h14 3d4h`.
    pub fn duration(secs: u64) -> String {
        match secs {
            0..60 => format!("{secs}s"),
            60..3600 => format!("{}m", secs / 60),
            3600..86_400 => format!("{}h{:02}", secs / 3600, secs % 3600 / 60),
            _ => format!("{}d{}h", secs / 86_400, secs % 86_400 / 3600),
        }
    }

    fn local(value: &Value, pattern: &str) -> String {
        let Some(ms) = Self::number(value) else {
            return Self::text(value);
        };
        jiff::Timestamp::from_millisecond(ms as i64)
            .map(|ts| {
                ts.to_zoned_datetime(jiff::tz::TimeZone::system())
                    .strftime(pattern)
                    .to_string()
            })
            .unwrap_or_default()
    }

    /// `anthropic/claude-sonnet-4-5-20250929:thinking` → `sonnet-4-5`.
    fn model(model: &str) -> String {
        let name = model.rsplit('/').next().unwrap_or(model);
        let name = name.split(':').next().unwrap_or(name);
        let name = name.strip_prefix("claude-").unwrap_or(name);
        match name.rsplit_once('-') {
            Some((head, date)) if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) => {
                head.to_owned()
            }
            _ => name.to_owned(),
        }
    }
}

pub struct Template;

impl Template {
    pub fn render(template: &str, vars: &dyn Vars) -> String {
        let mut out = String::with_capacity(template.len());
        let (mut copied, mut from) = (0, 0);
        while let Some(open) = Self::next_open(template, from) {
            match Self::closing(template, open) {
                Some(end) => {
                    out.push_str(&template[copied..open]);
                    out.push_str(&Self::hole(&template[open + 1..end], vars));
                    (copied, from) = (end + 1, end + 1);
                }
                None => from = open + 1,
            }
        }
        out.push_str(&template[copied..]);
        out
    }

    /// Checks every hole's formats and nested templates; the first problem found.
    pub fn check(template: &str) -> Result<(), String> {
        let mut from = 0;
        while let Some(open) = Self::next_open(template, from) {
            let Some(end) = Self::closing(template, open) else {
                return Err(format!("unclosed `{{` in {template:?}"));
            };
            let parts = Self::split(&template[open + 1..end]);
            let chain = parts.get(1).is_some_and(|spec| Format::known(spec.trim()));
            if parts.len() == 2 && !chain {
                // `{flag|text}`: the text is a template.
                Self::check(&parts[1])?;
            } else if parts.len() == 3 && !chain {
                Self::check(&parts[1])?;
                Self::check(&parts[2])?;
            } else if let Some(spec) = parts[1..].iter().find(|spec| !Format::known(spec.trim())) {
                return Err(format!("unknown format `{}` in {template:?}", spec.trim()));
            }
            from = end + 1;
        }
        Ok(())
    }

    /// Whether the rendered text moves with the clock: a `now` hole or a [`Format::TICKING`]
    /// format, in this template or a nested one.
    pub fn ticks(template: &str) -> bool {
        let mut from = 0;
        while let Some(open) = Self::next_open(template, from) {
            let Some(end) = Self::closing(template, open) else {
                from = open + 1;
                continue;
            };
            let parts = Self::split(&template[open + 1..end]);
            let texts = matches!(parts.len(), 2 | 3) && !Format::known(parts[1].trim());
            let moves = parts[0].trim() == "now"
                || if texts {
                    parts[1..].iter().any(|text| Self::ticks(text))
                } else {
                    parts[1..]
                        .iter()
                        .any(|spec| Format::TICKING.contains(&spec.trim()))
                };
            if moves {
                return true;
            }
            from = end + 1;
        }
        false
    }

    fn next_open(template: &str, from: usize) -> Option<usize> {
        template[from..].find('{').map(|i| from + i)
    }

    /// `{` and `}` are ASCII, so byte offsets are char boundaries.
    fn closing(template: &str, open: usize) -> Option<usize> {
        let mut depth = 0;
        for (i, b) in template.bytes().enumerate().skip(open) {
            match b {
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i);
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// Splits at top-level `|`.
    fn split(inner: &str) -> Vec<String> {
        let mut parts = vec![String::new()];
        let mut depth = 0;
        for c in inner.chars() {
            match c {
                '{' => depth += 1,
                '}' => depth -= 1,
                '|' if depth == 0 => {
                    parts.push(String::new());
                    continue;
                }
                _ => {}
            }
            if let Some(last) = parts.last_mut() {
                last.push(c);
            }
        }
        parts
    }

    fn hole(inner: &str, vars: &dyn Vars) -> String {
        let parts = Self::split(inner);
        let value = vars.value(parts[0].trim());
        match parts.len() {
            1 => Format::text(&value),
            2 if !Format::known(parts[1].trim()) => {
                if truthy(&value) {
                    Self::render(&parts[1], vars)
                } else {
                    String::new()
                }
            }
            3 if !Format::known(parts[1].trim()) => {
                Self::render(if truthy(&value) { &parts[1] } else { &parts[2] }, vars)
            }
            _ => {
                let mut current = value;
                let mut text = String::new();
                for spec in &parts[1..] {
                    text = Format::apply(spec.trim(), &current, vars.now());
                    current = Value::String(text.clone());
                }
                text
            }
        }
    }
}

pub fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => !map.is_empty(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{Format, Template, Vars};

    struct Fixed(Value);

    impl Vars for Fixed {
        fn value(&self, path: &str) -> Value {
            self.0
                .as_object()
                .and_then(|record| crate::data::lookup_record(record, path))
                .map_or(Value::Null, std::borrow::Cow::into_owned)
        }
        fn now(&self) -> u64 {
            1_000_000
        }
    }

    #[test]
    fn formats_follow_eclips() {
        assert_eq!(Format::duration(45), "45s");
        assert_eq!(Format::duration(12 * 60), "12m");
        assert_eq!(Format::duration(2 * 3600 + 14 * 60), "2h14");
        assert_eq!(Format::duration(3 * 86_400 + 4 * 3600), "3d4h");
        assert_eq!(
            Format::apply("model", &json!("anthropic/claude-sonnet-4-5-20250929:x"), 0),
            "sonnet-4-5"
        );
        assert_eq!(Format::apply("pr_state", &json!("MERGED"), 0), "merged");
        assert_eq!(Format::apply("pr_state", &Value::Null, 0), "-");
        assert_eq!(Format::apply("#{}", &json!(42), 0), "#42");
        assert_eq!(Format::apply("trunc:4", &json!("abcdef"), 0), "abc…");
        assert_eq!(Format::apply("ago", &json!(940_000), 1_000_000), "1m");
        assert_eq!(Format::apply("in", &json!(1_120_000), 1_000_000), "2m");
        assert_eq!(Format::apply("ci", &json!("running"), 0), "◐");
    }

    #[test]
    fn templates_pick_text_and_nest() {
        let vars = Fixed(
            json!({"project": "demo", "stale": true, "refreshing": false, "fetched_at": 880_000,
            "items": [1, 2, 3], "title": "x\u{1b}[31my"}),
        );
        assert_eq!(
            Template::render(" rexomp · {project}", &vars),
            " rexomp · demo"
        );
        assert_eq!(
            Template::render("{items|count} active{stale| · stale}", &vars),
            "3 active · stale"
        );
        assert_eq!(
            Template::render(
                "{refreshing|↻ refreshing…|updated {fetched_at|ago} ago}",
                &vars
            ),
            "updated 2m ago"
        );
        assert_eq!(Template::render("{title}", &vars), "xy");
        assert!(Template::check("{a|b|c|bogus}").is_err());
        assert!(Template::check("{x|age|bogus}").is_err());
        assert!(Template::check("{x|yes|no}").is_ok());
        assert!(Template::check("{a|ago}{b| · {c|age}}").is_ok());
        assert!(Template::check("{a").is_err());
        assert_eq!(Template::render("é{ {project}·", &vars), "é{ demo·");
    }

    #[test]
    fn ticking_templates_are_the_clock_dependent_ones() {
        assert!(Template::ticks("updated {fetched_at|ago} ago"));
        assert!(Template::ticks(
            "{refreshing|↻|updated {fetched_at| ago } ago}"
        ));
        assert!(Template::ticks("{resets_at|reset}"));
        assert!(Template::ticks("{ {now|hm}"));
        assert!(!Template::ticks("{age|age} {title|trunc:30} {done| done}"));
        assert!(!Template::ticks("plain text"));
    }
}
