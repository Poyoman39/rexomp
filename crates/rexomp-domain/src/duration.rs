use std::time::Duration;

const UNITS: [(&str, u64); 5] = [
    ("", 1000),
    ("ms", 1),
    ("s", 1000),
    ("m", 60_000),
    ("h", 3_600_000),
];

pub fn parse(text: &str) -> Option<Duration> {
    let text = text.trim();
    let (number, unit) = text.split_at(
        text.find(|c: char| !c.is_ascii_digit())
            .unwrap_or(text.len()),
    );
    let count: u64 = number.parse().ok()?;
    UNITS
        .iter()
        .find(|(name, _)| *name == unit)
        .and_then(|(_, millis)| count.checked_mul(*millis))
        .map(Duration::from_millis)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::parse;

    #[test]
    fn units_and_plain_seconds_parse_and_others_do_not() {
        assert_eq!(parse("2m"), Some(Duration::from_secs(120)));
        assert_eq!(parse("90"), Some(Duration::from_secs(90)));
        assert_eq!(parse("250ms"), Some(Duration::from_millis(250)));
        assert_eq!(parse(" 1h "), Some(Duration::from_secs(3600)));
        assert_eq!(parse("2d"), None);
        assert_eq!(parse("m"), None);
    }
}
