use std::path::{Path, PathBuf};

use rexomp_agent::subagents::{CALLER_ENV, SUB_ENV};
use rexomp_client::lifecycle::{Ctx, Failure};
use rexomp_domain::naming::{ROLE_CHILD_TAB, ROLE_MASTER, ROLE_REXOMP_TAB, ROLE_SUB};
use rexomp_domain::state::{RexompTabStatus, State, SubCaller};
use rexomp_store::paths::Project;

/// The agent that hands work over, as its records say; its environment only names a role that
/// has no record.
pub(super) struct Caller {
    pub(super) block: String,
    role: String,
    is_child: bool,
    slug: Option<String>,
    /// The folder it works in, its subagents' too.
    pub(super) cwd: PathBuf,
}

impl Caller {
    pub(super) fn of(ctx: &Ctx<'_>, state: &State) -> Result<Caller, Failure> {
        Self::refuse_sub(ctx)?;
        let block = ctx.env.rex_block.clone().ok_or_else(|| {
            Failure::new(
                1,
                "subagents run in Rex: run this inside a Rex pane (no REX_BLOCK)",
            )
        })?;
        if state
            .subs
            .values()
            .any(|sub| sub.block.as_ref() == Some(&block))
        {
            return Err(Self::nested());
        }
        let tab = state.rexomp_tabs.iter().find(|tab| {
            tab.block.as_ref() == Some(&block) && tab.status != RexompTabStatus::Wrapped
        });
        if let Some(tab) = tab {
            return Ok(Caller {
                block,
                role: ROLE_REXOMP_TAB.to_owned(),
                is_child: tab.parent.is_some(),
                slug: Some(tab.slug.clone()),
                cwd: PathBuf::from(&tab.worktree),
            });
        }
        let is_master = state.masters.iter().any(|master| master.block == block);
        let role = match ctx.env.role.as_deref() {
            _ if is_master => ROLE_MASTER,
            Some(ROLE_REXOMP_TAB) => {
                return Err(Failure::new(1, "this rexompTab is no longer active"));
            }
            role => role.unwrap_or_default(),
        };
        let cwd = (role == "trigger")
            .then(|| Self::worktree(&ctx.root))
            .flatten()
            .unwrap_or_else(|| ctx.root.clone());
        Ok(Caller {
            block,
            role: role.to_owned(),
            is_child: false,
            slug: None,
            cwd,
        })
    }

    /// A trigger's agent may run in a worktree, which no record names.
    fn worktree(root: &Path) -> Option<PathBuf> {
        let cwd = std::env::current_dir().ok()?;
        let top = cwd.ancestors().find(|dir| dir.join(".git").exists())?;
        (Project::root(top)? == root).then(|| top.to_owned())
    }

    pub(super) fn refuse_sub(ctx: &Ctx<'_>) -> Result<(), Failure> {
        let is_sub =
            std::env::var_os(SUB_ENV).is_some() || ctx.env.role.as_deref() == Some(ROLE_SUB);
        if is_sub { Err(Self::nested()) } else { Ok(()) }
    }

    fn nested() -> Failure {
        Failure::new(
            1,
            "a subagent has no subagents: do the work yourself, then answer",
        )
    }

    /// The role its settings go by; none for a shell, which is the user's.
    pub(super) fn settings_role(&self) -> Option<&str> {
        match self.role.as_str() {
            "" => None,
            ROLE_REXOMP_TAB if self.is_child => Some(ROLE_CHILD_TAB),
            role => Some(role),
        }
    }

    pub(super) fn record(&self) -> SubCaller {
        SubCaller {
            block: self.block.clone(),
            role: self.role.clone(),
            slug: self.slug.clone(),
        }
    }

    /// Any other agent reads the inbox of its block only if it was told of subagents when it
    /// started, and a shell never does.
    pub(super) fn gets_pings(&self) -> bool {
        self.role == ROLE_REXOMP_TAB || std::env::var_os(CALLER_ENV).is_some()
    }
}
