//! `rename [--type] [--title]` (§9, E-W2): from a worker's pane, rename its tab and entry.

use rexomp_domain::naming::Naming;
use rexomp_domain::ops::Op;
use rexomp_domain::state::WorkerStatus;

use super::{Console, Ctx, Failure};

pub struct RenameCommand;

impl RenameCommand {
    pub fn run(
        ctx: &Ctx<'_>,
        kind: Option<&str>,
        title: Option<&str>,
        console: &mut dyn Console,
    ) -> Result<(), Failure> {
        let (Some(slug), Some("worker")) = (ctx.env.slug.as_deref(), ctx.env.role.as_deref())
        else {
            return Err(Failure::new(
                1,
                "rename runs in a worker's pane; the master tab keeps its name",
            ));
        };
        if kind.is_none() && title.is_none() {
            return Err(Failure::new(1, "pass --type, --title or both"));
        }
        let state = ctx.state()?;
        let worker = ctx.worker(&state, slug)?;
        if worker.status != WorkerStatus::Active {
            return Err(Failure::new(1, format!("worker {slug} is not active")));
        }
        let kind = match kind {
            Some(kind) => Naming::canonical_type(kind)
                .ok_or_else(|| Failure::new(1, format!("invalid type {kind:?}")))?
                .to_owned(),
            None => worker.kind.clone(),
        };
        let title = match title {
            Some(title) => Naming::title(Some(title), slug),
            None => worker.title.clone(),
        };
        let label = Naming::tab(&kind, &title);
        if let (Some(block), Some(window)) =
            (ctx.env.rex_block.as_deref(), worker.window.as_deref())
        {
            let session = ctx.session_of(block)?;
            ctx.rex.window_rename(&session, window, &label)?;
        }
        ctx.queue(Op::WorkerRenamed {
            slug: slug.to_owned(),
            kind,
            title,
        })?;
        console.out(&format!("renamed to {label}"));
        Ok(())
    }
}
