//! Spawn rules (§7.2): what is checked before anything is created. Every refusal exits 1 and
//! leaves no trace.

use crate::naming::Naming;
use crate::state::{RexompTabStatus, State};

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SpawnInput<'a> {
    pub slug: &'a str,
    pub branch: Option<&'a str>,
    pub kind: Option<&'a str>,
    pub title: Option<&'a str>,
    pub branch_template: &'a str,
}

/// A request that passed the local rules.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SpawnPlan {
    pub slug: String,
    pub branch: String,
    pub kind: String,
    pub title: String,
}

#[derive(Clone, PartialEq, Eq, Debug, thiserror::Error)]
pub enum SpawnRefusal {
    #[error(
        "invalid slug {0:?}: use lower-case letters, digits, '.', '_' and '-', starting with a letter or digit"
    )]
    Slug(String),
    #[error("brief {0} is missing or empty")]
    Brief(String),
    #[error("invalid type {0:?}: use one of Feat, Fix, Chore, Refactor, Docs, Test, Perf")]
    Type(String),
    #[error("invalid branch name {0:?}")]
    Branch(String),
    #[error("rexompTab {0} is already active")]
    Active(String),
    #[error("worktree path {0} already exists")]
    WorktreeExists(String),
    #[error("branch {branch} is already checked out in {worktree}")]
    BranchCheckedOut { branch: String, worktree: String },
    #[error("no master here: run spawn inside a Rex pane")]
    NoMaster,
    #[error("not inside a git repository")]
    NoProject,
}

pub struct Spawn;

impl Spawn {
    /// Slug, type, branch and title rules, and the registry check on the overlay.
    pub fn plan(input: &SpawnInput<'_>, state: &State) -> Result<SpawnPlan, SpawnRefusal> {
        if !Naming::slug_valid(input.slug) {
            return Err(SpawnRefusal::Slug(input.slug.to_owned()));
        }
        let given = match input.kind {
            Some(kind) => Some(
                Naming::canonical_type(kind).ok_or_else(|| SpawnRefusal::Type(kind.to_owned()))?,
            ),
            None => None,
        };
        let branch = match input.branch.map(str::trim).filter(|b| !b.is_empty()) {
            Some(branch) => branch.to_owned(),
            None => Naming::branch(input.branch_template, input.slug, given),
        };
        let kind = given.unwrap_or_else(|| Naming::type_from_branch(&branch));
        let active = state
            .rexomp_tabs
            .iter()
            .any(|w| w.slug == input.slug && w.status != RexompTabStatus::Wrapped);
        if active {
            return Err(SpawnRefusal::Active(input.slug.to_owned()));
        }
        Ok(SpawnPlan {
            slug: input.slug.to_owned(),
            title: Naming::title(input.title, input.slug),
            kind: kind.to_owned(),
            branch,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Spawn, SpawnInput, SpawnRefusal};
    use crate::state::{RexompTab, RexompTabStatus, State};

    fn input(slug: &str) -> SpawnInput<'_> {
        SpawnInput {
            slug,
            branch: None,
            kind: None,
            title: None,
            branch_template: "{slug}",
        }
    }

    fn rexomp_tab(slug: &str, status: RexompTabStatus) -> RexompTab {
        RexompTab {
            slug: slug.to_owned(),
            kind: "Fix".to_owned(),
            title: "T".to_owned(),
            branch: slug.to_owned(),
            base: "origin/main".to_owned(),
            worktree: format!("/p/{slug}"),
            location_policy: "sibling".to_owned(),
            rex_session: None,
            block: None,
            window: None,
            tab: None,
            status,
            model: None,
            prepared: false,
            links: Vec::new(),
            omp_session_file: None,
            created_at: 0,
            wrapped_at: None,
            result: None,
            spawned_by: None,
            wrap: None,
            branch_preexisting: false,
        }
    }

    #[test]
    fn defaults_follow_eclips() {
        let plan = Spawn::plan(&input("add-export"), &State::default()).unwrap();
        assert_eq!(
            (
                plan.branch.as_str(),
                plan.kind.as_str(),
                plan.title.as_str()
            ),
            ("add-export", "Chore", "Add export")
        );
        let with_prefix = SpawnInput {
            branch: Some("fix/login"),
            ..input("login")
        };
        assert_eq!(
            Spawn::plan(&with_prefix, &State::default()).unwrap().kind,
            "Fix"
        );
        let typed = SpawnInput {
            kind: Some("perf"),
            branch_template: "{type}/{slug}",
            title: Some("faster startup"),
            ..input("fast")
        };
        let plan = Spawn::plan(&typed, &State::default()).unwrap();
        assert_eq!(
            (plan.branch.as_str(), plan.kind.as_str()),
            ("perf/fast", "Perf")
        );
        assert_eq!(plan.title, "Faster startup");
    }

    #[test]
    fn refusals() {
        let state = State {
            rexomp_tabs: vec![
                rexomp_tab("busy", RexompTabStatus::Active),
                rexomp_tab("closing", RexompTabStatus::Wrapping),
                rexomp_tab("done", RexompTabStatus::Wrapped),
            ],
            ..State::default()
        };
        assert_eq!(
            Spawn::plan(&input("Bad"), &state),
            Err(SpawnRefusal::Slug("Bad".to_owned()))
        );
        let typed = SpawnInput {
            kind: Some("feature"),
            ..input("x")
        };
        assert_eq!(
            Spawn::plan(&typed, &state),
            Err(SpawnRefusal::Type("feature".to_owned()))
        );
        assert_eq!(
            Spawn::plan(&input("busy"), &state),
            Err(SpawnRefusal::Active("busy".to_owned()))
        );
        assert!(Spawn::plan(&input("closing"), &state).is_err());
        assert!(Spawn::plan(&input("done"), &state).is_ok());
    }
}
