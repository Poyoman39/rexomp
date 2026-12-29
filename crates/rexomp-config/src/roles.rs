//! The roles settings are given by: the launched ones, plus the child rexompTabs apart.

use std::iter;

use rexomp_domain::naming::{ROLE_CHILD_TAB, ROLE_MASTER, ROLE_REXOMP_TAB};

pub const SETTINGS_ROLES: [&str; 7] = [
    ROLE_MASTER,
    ROLE_REXOMP_TAB,
    ROLE_CHILD_TAB,
    "ask",
    "setup",
    "dashboard",
    "trigger",
];

/// The role, then the one whose value it falls back to.
pub(crate) fn chain(role: &str) -> impl Iterator<Item = &str> {
    iter::once(role).chain((role == ROLE_CHILD_TAB).then_some(ROLE_REXOMP_TAB))
}

pub(crate) fn unknown() -> String {
    format!(
        "unknown role; expected one of {}",
        SETTINGS_ROLES.join(", ")
    )
}

pub(crate) fn expected() -> String {
    format!(
        "expected a list of roles among {}",
        SETTINGS_ROLES.join(", ")
    )
}

/// Checks a list of roles; the error says what was expected.
pub(crate) fn check(roles: &[&str]) -> Result<(), String> {
    if roles.is_empty() {
        return Err(
            "expected at least one role (to turn the subagent off, use `enabled = false`)"
                .to_owned(),
        );
    }
    if roles.iter().all(|role| SETTINGS_ROLES.contains(role)) {
        Ok(())
    } else {
        Err(expected())
    }
}
