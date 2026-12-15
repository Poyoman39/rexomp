//! `rename [--type] [--title]` (§9, E-W2): from a rexompTab's pane, rename its tab and entry.

use rexomp_domain::naming::{Naming, ROLE_REXOMP_TAB};
use rexomp_domain::ops::Op;
use rexomp_domain::state::RexompTabStatus;

use super::{Console, Ctx, Failure, TabFiles};

pub struct RenameCommand;

impl RenameCommand {
    pub fn run(
        ctx: &Ctx<'_>,
        kind: Option<&str>,
        title: Option<&str>,
        console: &mut dyn Console,
    ) -> Result<(), Failure> {
        let (Some(slug), Some(ROLE_REXOMP_TAB)) =
            (ctx.env.slug.as_deref(), ctx.env.role.as_deref())
        else {
            return Err(Failure::new(
                1,
                "rename runs in a rexompTab's pane; the master tab keeps its name",
            ));
        };
        if kind.is_none() && title.is_none() {
            return Err(Failure::new(1, "pass --type, --title or both"));
        }
        let state = ctx.state()?;
        let rexomp_tab = ctx.rexomp_tab(&state, slug)?;
        if rexomp_tab.status != RexompTabStatus::Active {
            return Err(Failure::new(1, format!("rexompTab {slug} is not active")));
        }
        let kind = match kind {
            Some(kind) => Naming::canonical_type(kind)
                .ok_or_else(|| Failure::new(1, format!("invalid type {kind:?}")))?
                .to_owned(),
            None => rexomp_tab.kind.clone(),
        };
        let title = match title {
            Some(title) => Naming::title(Some(title), slug),
            None => rexomp_tab.title.clone(),
        };
        let label = TabFiles::label(&kind, &title, rexomp_tab.parent.is_some(), None);
        if let (Some(block), Some(window)) =
            (ctx.env.rex_block.as_deref(), rexomp_tab.window.as_deref())
        {
            let session = ctx.session_of(block)?;
            ctx.rex.window_rename(&session, window, &label)?;
        }
        ctx.queue(Op::RexompTabRenamed {
            slug: slug.to_owned(),
            kind,
            title,
        })?;
        console.out(&format!("renamed to {label}"));
        Ok(())
    }
}
