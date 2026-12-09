//! Naming rules of rexompTabs (§7.2, Spec §1.1): slug, type, title and the tab label.

/// The canonical rexompTab types, in display form.
pub const TYPES: [&str; 7] = ["Feat", "Fix", "Chore", "Refactor", "Docs", "Test", "Perf"];

pub const ROLE_MASTER: &str = "master";
pub const ROLE_REXOMP_TAB: &str = "rexomp_tab";
pub const ROLE_CORE: &str = "core";

pub struct Naming;

impl Naming {
    /// `^[a-z0-9][a-z0-9._-]*$`.
    pub fn slug_valid(slug: &str) -> bool {
        let mut bytes = slug.bytes();
        bytes
            .next()
            .is_some_and(|first| first.is_ascii_lowercase() || first.is_ascii_digit())
            && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
    }

    /// A type given by the user, case-insensitive, in canonical form.
    pub fn canonical_type(input: &str) -> Option<&'static str> {
        TYPES
            .into_iter()
            .find(|kind| kind.eq_ignore_ascii_case(input))
    }

    /// No type given: the canonical type of a branch prefix `x/…`, else `Chore`.
    pub fn type_from_branch(branch: &str) -> &'static str {
        branch
            .split_once('/')
            .and_then(|(prefix, _)| Self::canonical_type(prefix))
            .unwrap_or("Chore")
    }

    /// The given title, else the slug with `-_.` as spaces; first character upper-cased.
    pub fn title(given: Option<&str>, slug: &str) -> String {
        let text = match given.map(str::trim).filter(|title| !title.is_empty()) {
            Some(title) => title.to_owned(),
            None => slug
                .chars()
                .map(|c| if "-_.".contains(c) { ' ' } else { c })
                .collect(),
        };
        let mut chars = text.chars();
        chars
            .next()
            .map(|first| first.to_uppercase().chain(chars).collect())
            .unwrap_or_default()
    }

    /// `spawn.branch_template` with `{slug}` and `{type}` (lower-case) filled in.
    pub fn branch(template: &str, slug: &str, kind: Option<&str>) -> String {
        template
            .replace("{slug}", slug)
            .replace("{type}", &kind.unwrap_or("chore").to_lowercase())
    }

    /// The rexompTab's Rex tab label.
    pub fn tab(kind: &str, title: &str) -> String {
        format!("[{kind}] {title}")
    }
}

pub fn role_from_env(role: Option<String>) -> Option<String> {
    role.map(|role| {
        if role == "worker" {
            ROLE_REXOMP_TAB.to_owned()
        } else {
            role
        }
    })
}

#[cfg(test)]
mod tests {
    use super::{Naming, role_from_env};

    #[test]
    fn slugs() {
        for good in ["a", "0x", "fix-login.v2", "a_b"] {
            assert!(Naming::slug_valid(good), "{good}");
        }
        for bad in ["", "-a", ".a", "A", "a b", "a/b", "é"] {
            assert!(!Naming::slug_valid(bad), "{bad}");
        }
    }

    #[test]
    fn types_titles_branches_and_tabs() {
        assert_eq!(Naming::canonical_type("fEaT"), Some("Feat"));
        assert_eq!(Naming::canonical_type("feature"), None);
        assert_eq!(Naming::type_from_branch("fix/login"), "Fix");
        assert_eq!(Naming::type_from_branch("jonas/login"), "Chore");
        assert_eq!(Naming::type_from_branch("login"), "Chore");
        assert_eq!(
            Naming::title(None, "add-csv_export.v2"),
            "Add csv export v2"
        );
        assert_eq!(
            Naming::title(Some("  évite le cache "), "x"),
            "Évite le cache"
        );
        assert_eq!(Naming::branch("{slug}", "x", None), "x");
        assert_eq!(Naming::branch("{type}/{slug}", "x", Some("Feat")), "feat/x");
        assert_eq!(Naming::tab("Fix", "Login"), "[Fix] Login");
    }

    #[test]
    fn legacy_role_reads_as_rexomp_tab() {
        assert_eq!(
            role_from_env(Some("worker".to_owned())).as_deref(),
            Some("rexomp_tab")
        );
        assert_eq!(
            role_from_env(Some("master".to_owned())).as_deref(),
            Some("master")
        );
        assert_eq!(role_from_env(None), None);
    }
}
