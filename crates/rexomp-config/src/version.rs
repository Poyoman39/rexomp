use semver::Version;

pub fn current() -> String {
    env!("CARGO_PKG_VERSION")
        .split('.')
        .take(2)
        .collect::<Vec<_>>()
        .join(".")
}

pub fn is_before(v: Option<&str>, version: &str) -> bool {
    v.and_then(parse)
        .is_none_or(|v| parse(version).is_some_and(|version| v < version))
}

fn parse(text: &str) -> Option<Version> {
    Version::parse(&format!("{text}.0")).ok()
}

#[cfg(test)]
mod tests {
    use super::is_before;

    #[test]
    fn absent_is_before_everything_and_versions_compare_numerically() {
        assert!(is_before(None, "0.1"));
        assert!(is_before(Some("1.3"), "1.4"));
        assert!(is_before(Some("1.9"), "1.10"));
        assert!(!is_before(Some("1.4"), "1.4"));
        assert!(!is_before(Some("2.0"), "1.4"));
    }
}
