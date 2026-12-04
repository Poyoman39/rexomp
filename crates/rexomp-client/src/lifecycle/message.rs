//! `report` and `tell` (§7.7): a child writes to its parent's inbox, a parent to its child's.

use rexomp_domain::ids::OpId;
use rexomp_domain::inbox::{InboxMessage, MessageKind};
use rexomp_domain::state::{RexompTab, RexompTabStatus};
use rexomp_store::inbox::{Inbox, InboxTarget};

use super::{Console, Ctx, Failure};

pub struct MessageCommand;

impl MessageCommand {
    /// From a child: posts `text` to its parent's inbox.
    pub fn report(ctx: &Ctx<'_>, text: &str, console: &mut dyn Console) -> Result<(), Failure> {
        let caller = Self::caller(ctx, "report")?;
        let Some(parent) = caller.parent.as_deref() else {
            return Err(Failure::new(
                1,
                "report runs in a child rexompTab: only a tab spawned by another tab has a parent to report to",
            ));
        };
        Self::post(ctx, parent, MessageKind::Report, caller.slug.clone(), text)?;
        console.out(&format!("reported to {parent}"));
        Ok(())
    }

    /// From a parent: posts `text` to its child `child`'s inbox.
    pub fn tell(
        ctx: &Ctx<'_>,
        child: &str,
        text: &str,
        console: &mut dyn Console,
    ) -> Result<(), Failure> {
        let caller = Self::caller(ctx, "tell")?;
        let target = ctx.rexomp_tab(&ctx.state()?, child)?;
        if target.parent.as_deref() != Some(caller.slug.as_str()) {
            return Err(Failure::new(
                1,
                format!(
                    "{child} is not a child of {}: only its parent may tell it",
                    caller.slug
                ),
            ));
        }
        if target.status == RexompTabStatus::Wrapped {
            return Err(Failure::new(1, format!("{child} is already wrapped")));
        }
        Self::post(
            ctx,
            child,
            MessageKind::Tell,
            format!("parent:{}", caller.slug),
            text,
        )?;
        console.out(&format!("told {child}"));
        Ok(())
    }

    /// The calling rexompTab, which must be active.
    fn caller(ctx: &Ctx<'_>, command: &str) -> Result<RexompTab, Failure> {
        let (Some("rexomp_tab"), Some(slug)) = (ctx.env.role.as_deref(), ctx.env.slug.as_deref())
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

    /// Into `to`'s inbox, which keeps it until its tab delivers it, even while that tab is closed.
    fn post(
        ctx: &Ctx<'_>,
        to: &str,
        kind: MessageKind,
        from: String,
        text: &str,
    ) -> Result<(), Failure> {
        let text = text.trim();
        if text.is_empty() {
            return Err(Failure::new(1, "nothing to send: pass the text"));
        }
        let now = ctx.now();
        let random = text
            .bytes()
            .chain(from.bytes())
            .fold(u128::from(now) ^ 0xcbf2_9ce4_8422_2325, |hash, byte| {
                (hash ^ u128::from(byte)).wrapping_mul(0x0100_0000_01b3)
            });
        let message = InboxMessage {
            id: OpId::next(now, random, None).to_string(),
            kind,
            from,
            text: text.to_owned(),
            reference: None,
        };
        Inbox::post_to(ctx.dir, &InboxTarget::Tab(to.to_owned()), &message)?;
        Ok(())
    }
}
