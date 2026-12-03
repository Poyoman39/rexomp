<p align="center"><img src="assets/icon.png" alt="dinoculus" width="128"></p>
# dinoculus

A small native code review window, built with [GPUI](https://gpui.rs), the UI framework of Zed.

dinoculus is a pure viewer: it shows a diff in a GitHub-style view (dark or light, following macOS) and collects review comments. It knows nothing of git, GitHub or rexomp. An adapter gives it two shell commands: one that loads the review, one that receives the comments (see [Adapter contract](#adapter-contract)). rexomp is that adapter.

Version 0.1.0. It is its own Cargo workspace and depends on no rexomp crate.

## Build and install

```sh
cargo build --release --manifest-path dinoculus/Cargo.toml
cargo install --path dinoculus --locked
```

GPUI's shaders are compiled at runtime (`runtime_shaders` feature), so no Metal shader compiler is needed.

## Usage

Open it through rexomp:

```sh
rexomp review [slug | worktree path | https://github.com/<owner>/<repo>/pull/<n>]
```

A rexompTab or worktree opens in agent mode (comments go as one prompt to the agent that owns the worktree); a pull request URL opens in GitHub mode (comments become one GitHub review). The mode pill in the top strip and the accent color show where comments go.

- The file tree on the left lists the changed files (click one to jump to it); the button next to the window controls hides or shows it.
- Changed files are syntax highlighted in the background. Image files show a Before/After preview under their header.
- Click a line to comment: Enter saves, Esc cancels. A saved comment shows under its line and as a card in the side panel (Edit, Delete); click either to edit or jump. Comments are drafts kept in memory until you submit them.
- The comment editor offers [conventional comment](https://conventionalcomments.org) badges (label, then optional decoration), written in the pullpo extension's markdown; comments and replies starting with such a badge show it as a colored pill.
- Review threads appear under their lines and in the panel's Threads section. Enter in a thread's Reply box saves a draft reply; drafts and replies go out together with the submit button. Refresh reloads everything; drafts stay on their lines, and a draft whose line left the diff is dropped with a notice in the footer.

## Adapter contract

dinoculus only shows a diff and collects comments. An adapter gives it two shell commands.

### Launch

```
dinoculus --load '<shell cmd>' --submit '<shell cmd>'
```

Both run with `sh -c`, cwd = dinoculus's cwd, env inherited, timeout 60 s, off the UI thread.
Missing `--load` or `--submit` → usage on stderr, exit 2.

### `--load`

Run at startup (before the window opens; failure → `dinoculus: <stderr first line>` on stderr, exit 1) and on the Refresh button (failure → shown in the panel footer, previous content kept).
Exit 0, stdout = one JSON object:

```json
{
  "title": "review-tool",
  "mode": {
    "label": "🦖 Agent · review-tool",
    "accent": "violet",
    "empty_hint": "Click a line to comment. Feedback goes to review-tool.",
    "submit_label": "Send feedback",
    "events": []
  },
  "refs": { "head": "review-tool", "base": "origin/main" },
  "link": { "label": "#21815", "url": "https://github.com/o/r/pull/21815" },
  "diff": "<unified diff text, git diff format, may contain several files>",
  "threads": [
    {
      "id": "PRRT_xxx",
      "path": "src/a.rs",
      "line": 12,
      "side": "RIGHT",
      "resolved": false,
      "comments": [
        { "author": "oziks", "body": "Why?", "created_at": "2026-12-03T10:00:00Z" }
      ]
    }
  ],
  "images": [
    { "path": "assets/icon-16.png", "old": "/abs/path/or/null", "new": "/abs/path/or/null" }
  ]
}
```

- `title`: window title is `dinoculus — <title>`; also shown in the top strip after the mode pill.
- `mode.accent`: `"violet"` or `"green"` (dinoculus maps to its theme colors; unknown → violet).
- `mode.events`: empty → no event choice; else the event pills shown above the submit button, first one selected by default. GitHub mode sends `["COMMENT", "REQUEST_CHANGES"]`; pill labels: `COMMENT` → "Comment", `REQUEST_CHANGES` → "Request changes", other values shown as-is.
- `mode.submit_label`: the submit button reads `<submit_label>` with a count badge N = drafts + draft replies.
- `link`: optional (null/absent → no link pill).
- `threads[].line`: null → thread listed under its file in the panel, with no jump. `side`: `RIGHT` = new line number, `LEFT` = old line number.
- `threads[].comments[].created_at`: ISO 8601, shown as its date.
- `threads[].id` is opaque to dinoculus.
- `images`: optional. Absolute local files the adapter prepared; `old`/`new` null = the file did not exist on that side. A file listed here gets a preview under its header: Before/After side by side, or a single Added/Deleted pane. Text hunks (e.g. SVG) still show below it.

### `--submit`

Run on the submit button. stdin = one JSON object, stdout/stderr captured:

```json
{
  "event": "COMMENT",
  "comments": [
    { "path": "src/a.rs", "line": 12, "side": "RIGHT", "quote": "let x = 1;", "body": "use a const" }
  ],
  "replies": [
    { "thread": "PRRT_xxx", "body": "Fixed in abc123" }
  ]
}
```

- `event`: the selected event, or null when `mode.events` is empty.
- `comments[].side`/`line`: RIGHT + new line for added/context lines, LEFT + old line for removed lines. `quote` = the line's text as shown (tabs expanded to four spaces, not collapsed). `body` raw.
- `replies`: thread replies typed in the thread cards (Enter in a reply box saves a draft reply, shown under the thread with Edit/Delete).
- Exit 0 → first non-empty stdout line shown as status in the footer, all sent drafts and replies cleared, then `--load` is rerun.
- Exit ≠ 0 → first non-empty stderr line shown in the footer, drafts kept.

## Credits

The comment text input is adapted from GPUI's `examples/input.rs` (Zed Industries, Apache-2.0).

## License

LGPL-3.0-only, like rexomp.
