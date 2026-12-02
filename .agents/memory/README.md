# rexomp — project memory

Decisions and context gathered while designing the project. One idea per file.

rexomp 1.0's architecture is described in [`docs/architecture.md`](../../docs/architecture.md). A decision 1.0 changed states the 1.0 rule first and keeps the rule rexomp 0.x follows under a `Superseded: rexomp 0.x` heading; a decision about a 0.x-only feature starts with a `Status in rexomp 1.0:` line naming what replaces it.

## Goal

A lightweight workflow hub written in Rust. It runs inside [Rex](https://www.superlogical.com/rex/docs) and drives [omp](https://github.com/can1357/oh-my-pi) agents. It is the entry point for new worktrees, quick tasks and fixes. The text editor stays the place for complex work.

## Layout

- [`requirements.md`](requirements.md): what the tool must do.
- [`startup.md`](startup.md): what happens when rexomp starts.
- [`decisions/product/`](decisions/product/): product decisions, one per file.
  - [`name.md`](decisions/product/name.md)
  - [`license.md`](decisions/product/license.md)
  - [`preview-rendering.md`](decisions/product/preview-rendering.md)
  - [`one-session-per-project.md`](decisions/product/one-session-per-project.md)
  - [`one-tab-per-worktree.md`](decisions/product/one-tab-per-worktree.md)
  - [`worktree-location.md`](decisions/product/worktree-location.md)
  - [`relaunch-guard.md`](decisions/product/relaunch-guard.md)
  - [`mascot.md`](decisions/product/mascot.md)
  - [`browser.md`](decisions/product/browser.md)
  - [`notion-setup.md`](decisions/product/notion-setup.md)
  - [`worktree-init.md`](decisions/product/worktree-init.md)
  - [`personas.md`](decisions/product/personas.md)
  - [`worktree-work-summary.md`](decisions/product/worktree-work-summary.md)
  - [`ticket-workflow.md`](decisions/product/ticket-workflow.md)
  - [`whats-new.md`](decisions/product/whats-new.md)
  - [`worktree-tasks.md`](decisions/product/worktree-tasks.md)
  - [`assistant.md`](decisions/product/assistant.md)
  - [`screensaver.md`](decisions/product/screensaver.md)
  - [`button-style.md`](decisions/product/button-style.md)
  - [`governance.md`](decisions/product/governance.md)
  - [`versioning.md`](decisions/product/versioning.md)
  - [`issue-sources.md`](decisions/product/issue-sources.md)
  - [`project-run.md`](decisions/product/project-run.md)
  - [`review-requests.md`](decisions/product/review-requests.md)
  - [`linked-pr.md`](decisions/product/linked-pr.md)
  - [`issue-row-truncation.md`](decisions/product/issue-row-truncation.md)
  - [`report-screenshots.md`](decisions/product/report-screenshots.md)
  - [`quick-task-templates.md`](decisions/product/quick-task-templates.md)
  - [`address-review.md`](decisions/product/address-review.md)
  - [`stuck-prepared-worktree.md`](decisions/product/stuck-prepared-worktree.md)
  - [`worktree-token-cost.md`](decisions/product/worktree-token-cost.md)
  - [`worktree-behind-main.md`](decisions/product/worktree-behind-main.md)
  - [`clean-merged-worktrees.md`](decisions/product/clean-merged-worktrees.md)
  - [`loading-spinner.md`](decisions/product/loading-spinner.md)
  - [`worktree-current-task.md`](decisions/product/worktree-current-task.md)
  - [`worktree-existing-branch.md`](decisions/product/worktree-existing-branch.md)
  - [`worktree-groups.md`](decisions/product/worktree-groups.md)
  - [`work-pane-wrap-buttons.md`](decisions/product/work-pane-wrap-buttons.md)
  - [`preview-cache.md`](decisions/product/preview-cache.md)
  - [`dashboard-templates.md`](decisions/product/dashboard-templates.md)
  - [`dashboard-template-upgrade.md`](decisions/product/dashboard-template-upgrade.md)
  - [`onboarding-first-run.md`](decisions/product/onboarding-first-run.md)
  - [`onboarding-updates.md`](decisions/product/onboarding-updates.md)
  - [`dashboard-command-buttons.md`](decisions/product/dashboard-command-buttons.md)
  - [`ask-optional.md`](decisions/product/ask-optional.md)
  - [`wrap-delivery-agnostic.md`](decisions/product/wrap-delivery-agnostic.md)
  - [`master-role.md`](decisions/product/master-role.md)
  - [`fresh-master-session.md`](decisions/product/fresh-master-session.md)
  - [`eclips-removed.md`](decisions/product/eclips-removed.md)
  - [`wrap-always-pings.md`](decisions/product/wrap-always-pings.md)
  - [`rexomp-tab-naming.md`](decisions/product/rexomp-tab-naming.md)
  - [`settings-simple-mode.md`](decisions/product/settings-simple-mode.md)
  - [`triggers.md`](decisions/product/triggers.md)
- [`decisions/tech/`](decisions/tech/): technical decisions, one per file.
  - [`language.md`](decisions/tech/language.md)
  - [`preview-library.md`](decisions/tech/preview-library.md)
  - [`director-reports.md`](decisions/tech/director-reports.md)
  - [`distribution.md`](decisions/tech/distribution.md)
  - [`auto-update.md`](decisions/tech/auto-update.md)
  - [`notion-token.md`](decisions/tech/notion-token.md)
  - [`director-prompt.md`](decisions/tech/director-prompt.md)
  - [`config-file.md`](decisions/tech/config-file.md)
  - [`modular-architecture.md`](decisions/tech/modular-architecture.md)
  - [`per-project-settings.md`](decisions/tech/per-project-settings.md)
  - [`repo-script-trust.md`](decisions/tech/repo-script-trust.md)
  - [`omp-plugin.md`](decisions/tech/omp-plugin.md)
  - [`responsive-ui.md`](decisions/tech/responsive-ui.md)
  - [`configurable-values.md`](decisions/tech/configurable-values.md)
  - [`command-prompts.md`](decisions/tech/command-prompts.md)
  - [`subagent-panes.md`](decisions/tech/subagent-panes.md)
  - [`rexomp-config-skill.md`](decisions/tech/rexomp-config-skill.md)
  - [`feature-since-versions.md`](decisions/tech/feature-since-versions.md)
  - [`ci-manual-only.md`](decisions/tech/ci-manual-only.md)
  - [`test-suite-scope.md`](decisions/tech/test-suite-scope.md)
  - [`config-versioning.md`](decisions/tech/config-versioning.md)
- [`knowledge/`](knowledge/): facts about the tools rexomp builds on.
  - [`rex-omp.md`](knowledge/rex-omp.md)
  - [`notion-tickets.md`](knowledge/notion-tickets.md)
- [`open-questions.md`](open-questions.md): questions not settled yet.
