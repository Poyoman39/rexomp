# Quick task templates

Status: stale (rexomp 0.x only, compatibility removed 2026-12-15).

Status in rexomp 1.0: removed with the 0.x code; work starts from the master (`/rx-spawn`), with no template list yet.

Decided: rexomp 0.x reads a `[[templates]]` list in the config, each entry a `label` and a `task` text. A project's `[[projects."<folder>".templates]]` list replaces the global one, like other per-project tables, and an empty list turns it off. The preview's Worktrees panel shows one button per template, up to nine, with number keys 1–9; pressing one creates a worktree through the usual new-worktree flow, on a branch named from the label using the same slug as ticket branches, and the task text becomes the worktree's task given to its agent. No confirmation step.
