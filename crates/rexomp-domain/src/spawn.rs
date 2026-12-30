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
    /// The rexompTab spawning this one as its child (`--parent`).
    pub parent: Option<&'a str>,
    /// `spawn.worktree = false`: no branch, the rexompTab works in the main checkout.
    pub in_place: bool,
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
    #[error("parent rexompTab {0} does not exist")]
    ParentUnknown(String),
    #[error("parent rexompTab {0} is not active")]
    ParentNotActive(String),
    #[error(
        "{0} is a child: only a tab spawned by the master can have children; ask your parent with rexomp report"
    )]
    ParentIsChild(String),
    #[error("the parent already has {0} active children, the most allowed; wrap one first")]
    TooManyChildren(usize),
    #[error("spawning a child needs --yes: ask the user to approve it first")]
    ParentNeedsYes,
    #[error(
        "{0} needs a worktree: with spawn.worktree = false the rexompTab works in the main checkout, with no branch"
    )]
    InPlace(&'static str),
}

pub struct Spawn;

impl Spawn {
    /// Active children one parent may have.
    pub const MAX_CHILDREN: usize = 6;

    /// Slug, type, branch and title rules, the registry check on the overlay, and the parent rules.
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
            Some(_) if input.in_place => return Err(SpawnRefusal::InPlace("--branch")),
            Some(branch) => branch.to_owned(),
            None if input.in_place => String::new(),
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
        if let Some(parent) = input.parent {
            Self::check_parent(parent, state)?;
        }
        Ok(SpawnPlan {
            slug: input.slug.to_owned(),
            title: Naming::title(input.title, input.slug),
            kind: kind.to_owned(),
            branch,
        })
    }

    fn check_parent(slug: &str, state: &State) -> Result<(), SpawnRefusal> {
        let parent = state
            .rexomp_tabs
            .iter()
            .find(|tab| tab.slug == slug)
            .ok_or_else(|| SpawnRefusal::ParentUnknown(slug.to_owned()))?;
        if parent.parent.is_some() {
            return Err(SpawnRefusal::ParentIsChild(slug.to_owned()));
        }
        if parent.status != RexompTabStatus::Active {
            return Err(SpawnRefusal::ParentNotActive(slug.to_owned()));
        }
        if state.active_children(slug).count() >= Self::MAX_CHILDREN {
            return Err(SpawnRefusal::TooManyChildren(Self::MAX_CHILDREN));
        }
        Ok(())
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
            parent: None,
            in_place: false,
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
            effort: None,
            defaults: None,
            prepared: false,
            links: Vec::new(),
            session_file: None,
            agent: None,
            agent_process: None,
            created_at: 0,
            wrapped_at: None,
            result: None,
            spawned_by: None,
            wrap: None,
            branch_preexisting: false,
            parent: None,
            pr: None,
            in_place: false,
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
    fn an_in_place_plan_has_no_branch_and_refuses_one() {
        let in_place = SpawnInput {
            kind: Some("fix"),
            branch_template: "{type}/{slug}",
            in_place: true,
            ..input("login")
        };
        let plan = Spawn::plan(&in_place, &State::default()).unwrap();
        assert_eq!((plan.branch.as_str(), plan.kind.as_str()), ("", "Fix"));
        let branched = SpawnInput {
            branch: Some("fix/login"),
            ..in_place
        };
        assert_eq!(
            Spawn::plan(&branched, &State::default()),
            Err(SpawnRefusal::InPlace("--branch"))
        );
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

    #[test]
    fn a_child_needs_an_active_parent_spawned_by_the_master_with_room_left() {
        let child_of = |slug: &str, parent: &str, status| RexompTab {
            parent: Some(parent.to_owned()),
            ..rexomp_tab(slug, status)
        };
        let mut state = State {
            rexomp_tabs: vec![
                rexomp_tab("p", RexompTabStatus::Active),
                rexomp_tab("closing", RexompTabStatus::Wrapping),
                child_of("c0", "p", RexompTabStatus::Active),
                child_of("old", "p", RexompTabStatus::Wrapped),
            ],
            ..State::default()
        };
        let under = |parent| SpawnInput {
            parent: Some(parent),
            ..input("new")
        };
        assert!(Spawn::plan(&under("p"), &state).is_ok());
        assert_eq!(
            Spawn::plan(&under("nope"), &state),
            Err(SpawnRefusal::ParentUnknown("nope".to_owned()))
        );
        assert_eq!(
            Spawn::plan(&under("closing"), &state),
            Err(SpawnRefusal::ParentNotActive("closing".to_owned()))
        );
        assert_eq!(
            Spawn::plan(&under("c0"), &state),
            Err(SpawnRefusal::ParentIsChild("c0".to_owned()))
        );
        for n in 1..Spawn::MAX_CHILDREN {
            state
                .rexomp_tabs
                .push(child_of(&format!("c{n}"), "p", RexompTabStatus::Wrapping));
        }
        assert_eq!(
            Spawn::plan(&under("p"), &state),
            Err(SpawnRefusal::TooManyChildren(Spawn::MAX_CHILDREN))
        );
    }
}
