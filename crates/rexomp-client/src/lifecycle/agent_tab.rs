//! The ask and dashboard agents (§18.6): each runs in its own Rex tab, apart from the caller's
//! grid. Nothing is recorded: the tab is the user's to close.

use rexomp_domain::ports::Terminal;

use super::{Ctx, Failure};

pub struct AgentTab;

impl AgentTab {
    /// Opens a tab labelled `label` at the end of the caller's session, running `<bin> <args…>`
    /// on the main checkout; `focus` makes Rex switch to it.
    pub fn open(
        ctx: &Ctx<'_>,
        label: &str,
        focus: bool,
        extra: &[(&str, String)],
        args: &[&str],
    ) -> Result<(), Failure> {
        let block = ctx
            .env
            .rex_block
            .as_deref()
            .ok_or_else(|| Failure::new(1, "run this inside a Rex pane (no REX_BLOCK)"))?;
        let session = ctx.session_of(block)?;
        let terminal = Terminal {
            label: label.to_owned(),
            cwd: ctx.root.clone(),
            argv: ctx.pane_argv(extra, args),
            focus,
        };
        ctx.rex.window_new(&session, &terminal)?;
        Ok(())
    }
}
