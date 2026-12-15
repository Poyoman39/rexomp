//! `report` and `tell` (§7.7): a child writes to its parent's inbox, an ask agent to the masters',
//! a parent to its child's.

use rexomp_domain::ids::OpId;
use rexomp_domain::inbox::{InboxMessage, MessageKind};
use rexomp_domain::naming::{ROLE_MASTER, ROLE_REXOMP_TAB};
use rexomp_domain::state::{RexompTab, RexompTabStatus};
use rexomp_store::inbox::{Inbox, InboxTarget};
use rexomp_store::paths::StateDir;

use super::{Console, Ctx, Failure, hash_bytes};

pub struct MessageCommand;

impl MessageCommand {
    /// To whoever is above the caller: a child's parent, or the master for an ask or trigger agent.
    pub fn report(ctx: &Ctx<'_>, text: &str, console: &mut dyn Console) -> Result<(), Failure> {
        match ctx.env.role.as_deref() {
            Some(role @ ("ask" | "trigger")) => {
                let id = if role == "ask" {
                    &ctx.env.ask
                } else {
                    &ctx.env.trigger
                };
                let from = id
                    .as_deref()
                    .map_or_else(|| role.to_owned(), |id| format!("{role}:{id}"));
                Self::post(
                    ctx.dir,
                    ctx.now(),
                    &InboxTarget::Masters,
                    MessageKind::Report,
                    from,
                    text,
                )?;
                console.out("reported to the master");
                Ok(())
            }
            Some(ROLE_REXOMP_TAB) => {
                let caller = Self::caller(ctx, "report")?;
                let Some(parent) = caller.parent.as_deref() else {
                    return Err(Failure::new(
                        1,
                        "report runs in a child rexompTab: only a tab spawned by another tab has a parent to report to",
                    ));
                };
                let target = InboxTarget::Tab(parent.to_owned());
                Self::post(
                    ctx.dir,
                    ctx.now(),
                    &target,
                    MessageKind::Report,
                    caller.slug.clone(),
                    text,
                )?;
                console.out(&format!("reported to {parent}"));
                Ok(())
            }
            _ => Err(Failure::new(
                1,
                "report runs in a child rexompTab (to its parent), an ask agent or a trigger agent (to the master)",
            )),
        }
    }

    /// From a parent: posts `text` to its child `child`'s inbox; from the master, to any active rexompTab's.
    pub fn tell(
        ctx: &Ctx<'_>,
        child: &str,
        text: &str,
        console: &mut dyn Console,
    ) -> Result<(), Failure> {
        let target = ctx.rexomp_tab(&ctx.state()?, child)?;
        let from = match ctx.env.role.as_deref() {
            Some(ROLE_MASTER) => ROLE_MASTER.to_owned(),
            Some(ROLE_REXOMP_TAB) => {
                let caller = Self::caller(ctx, "tell")?;
                if target.parent.as_deref() != Some(caller.slug.as_str()) {
                    return Err(Failure::new(
                        1,
                        format!(
                            "{child} is not a child of {}: only its parent or the master may tell it",
                            caller.slug
                        ),
                    ));
                }
                format!("parent:{}", caller.slug)
            }
            _ => {
                return Err(Failure::new(
                    1,
                    "tell runs in a parent rexompTab (to its child) or the master (to any active rexompTab)",
                ));
            }
        };
        if target.status == RexompTabStatus::Wrapped {
            return Err(Failure::new(1, format!("{child} is already wrapped")));
        }
        Self::post(
            ctx.dir,
            ctx.now(),
            &InboxTarget::Tab(child.to_owned()),
            MessageKind::Tell,
            from,
            text,
        )?;
        console.out(&format!("told {child}"));
        Ok(())
    }

    /// The calling rexompTab, which must be active.
    fn caller(ctx: &Ctx<'_>, command: &str) -> Result<RexompTab, Failure> {
        let (Some(ROLE_REXOMP_TAB), Some(slug)) =
            (ctx.env.role.as_deref(), ctx.env.slug.as_deref())
        else {
            return Err(Failure::new(
                1,
                format!("{command} runs in a rexompTab's pane"),
            ));
        };
        let caller = ctx.rexomp_tab(&ctx.state()?, slug)?;
        if caller.status != RexompTabStatus::Active {
            return Err(Failure::new(1, format!("rexompTab {slug} is not active")));
        }
        Ok(caller)
    }

    /// Into `to`, which keeps it until an agent there delivers it, even while that agent is closed.
    pub fn post(
        dir: &StateDir,
        now: u64,
        to: &InboxTarget,
        kind: MessageKind,
        from: String,
        text: &str,
    ) -> Result<(), Failure> {
        let text = text.trim();
        if text.is_empty() {
            return Err(Failure::new(1, "nothing to send: pass the text"));
        }
        let random = hash_bytes(u128::from(now), text.bytes().chain(from.bytes()));
        let message = InboxMessage {
            id: OpId::next(now, random, None).to_string(),
            kind,
            from,
            text: text.to_owned(),
            reference: None,
        };
        Inbox::post_to(dir, to, &message)?;
        Ok(())
    }
}
