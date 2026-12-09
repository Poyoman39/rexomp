# Updates

rexomp updates itself when it was installed with the official installer. It never makes you wait: the update runs in the background, and the new version runs from the next launch.

## How it works

- When you launch `rexomp` (or `rexomp master`, `rexomp resume`) yourself, it checks for a new release in the background, at most once every 24 hours; while a check still runs, the next launch does not start another. Commands run by agents never check.
- A release candidate (`1.0.0-rc.N`) follows the next candidates, then the final release. A release follows releases only. rexomp never installs an older version.
- After an update that brings something new, the dashboard's Overview shows a `✦ What's new` line. `f` opens it full screen: the new settings and dashboard templates, and the installed templates upgraded to a new revision (under Upgraded templates); `o` goes through them, `x` dismisses, `q` closes it. The master shows a dim line while the Overview line is there. `rexomp whats-new` prints the same in a terminal.
- Installed dashboard templates upgrade themselves: when a built-in template changed since you installed it, the next master launch opens the dashboard agent in its own tab, in the background, which merges the new version into your panel keeping your customizations, checks and applies it without asking anything, then closes its tab. `rexomp dashboard undo` restores the previous one. If it cannot, your panel stays as it was, the tab stays open, an item in the master's inbox says why, and the next launch tries again.
- The background check writes to `~/.local/state/rexomp/updates/update.log` (`$XDG_STATE_HOME`), emptied once it passes 256 KB. The time of the last check is in `updates/last-check` there, and the latest version it saw in `updates/latest`.
- The dashboard Overview shows the running version. When the last check saw a newer one, it shows `New rexomp version: v<running> → ` and a `v<latest>` button: clicking it runs `rexomp restart`, which updates rexomp and restarts everything. While agents are still working, the line reads `Restarting: waiting for N rexomps to finish` with a `Restart anyway` button.

## Commands

- `rexomp update`: update now (the 0.x name `rexomp upgrade` works too).
- `rexomp restart`: update now, then, once the working agents have finished, restart the core, the masters with their dashboards and the active rexompTabs, each resuming its conversation. `rexomp restart --now` does not wait, or ends the wait of a restart already waiting. Its log is in `~/.local/state/rexomp/<project id>/logs/restart.log`.
- `rexomp whats-new`: what changed in this version; `--pane` opens it full screen beside the master.

## Turning it off

- `/rx-config`, or `rexomp config set update.auto false`.
- `REXOMP_NO_UPDATE=1` in the environment.

`rexomp update` still works when automatic updates are off.

## Installs that cannot update

- **No install receipt** (installed with `cargo install`, or a dev build): rexomp does not update itself, and `rexomp update` prints the installer line to reinstall.
- **The receipt belongs to another copy** of rexomp: rexomp says so once and does not update. Reinstall with the line it prints.
- **Installed with Homebrew**: rexomp does not update itself; update it with `brew upgrade poyoman39/tap/rexomp`.

A release candidate's installer line names its own release, because GitHub's "latest" never points at a pre-release:

```sh
curl --proto '=https' --tlsv1.2 -LsSf https://github.com/Poyoman39/rexomp/releases/download/v<version>/rexomp-installer.sh | sh
```

## Coming from rexomp 0.x

rexomp 0.16 installs 1.0 like any other update. Afterwards:

- the first 1.0 launch opens on defaults and, as for a fresh install, shows one line offering onboarding (`rexomp onboard`: settings, dashboard templates and theme);
- 0.x commands keep working where 1.0 has an equivalent (`doctor`, `setup`, `view`, `update` run the same command, `repair` runs `rexomp`); the others print one line saying what replaces them;
- 0.x's files (`~/.local/state/rexomp/last-version`, `seen/`, `preview/`) and its tables in `config.toml` are left untouched and ignored.

## For maintainers

What's new comes from the `since` version of each config key and built-in template, plus the templates upgraded by a new `revision` (architecture §19). The policy is described in [architecture §20.3](architecture.md#203-release-and-self-update).
