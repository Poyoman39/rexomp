# eclips support removed

Decided: rexomp no longer imports eclips state (no `rexomp import eclips`, no import on a project's first launch), `rexomp setup detect` no longer reports eclips settings or scripts, and project scripts get only `REXOMP_*` variables (no `ECLIPS_ROOT_PATH`, `ECLIPS_WORKTREE_PATH` or `ECLIPS_SLUG`). Why: eclips is archived and its only user has migrated to rexomp.
