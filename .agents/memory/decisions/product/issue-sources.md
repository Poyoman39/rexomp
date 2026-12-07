# Issue sources

Decided for rexomp 1.0: the issue sources are the built-in `issues` plugin, read by the `issues` dashboard template ([`dashboard-templates.md`](dashboard-templates.md)). Its config is `[plugins.issues]`, global or per project like any config: one `[plugins.issues.notion.<id>]` table per Notion source (`database`, `filter`), shown as `plugin:issues/notion.<id>`, and `github = true` for the repo's open GitHub issues assigned to the user, read with `gh` in the project root (the repo comes from the checkout's remote), under a "GitHub · owner/name" heading. A source that is not configured is hidden. `[notion]` and `[github]` are ignored with a note.

## Superseded: rexomp 0.x

 the preview's issue panel is named "Issues". Each project picks its issue source in its own entry: Notion (`[notion]`) and/or GitHub (`[github]` with `repo = "owner/name"`). GitHub issues are read with the `gh` CLI: the open issues of the repo assigned to the current user, listed under a "GitHub · owner/name" heading.

```toml
[projects."/path/to/project"]
notion = {}
github = { repo = "owner/name" }
```

First iteration: a GitHub issue offers only Open in browser and Create tab. The Notion ticket workflow (`on_start`/`on_finish`) does not apply to GitHub issues.

After the ticket sources, the panel lists the pull requests waiting for the user's review (see [`review-requests.md`](review-requests.md)), and ticket rows show their linked pull request (see [`linked-pr.md`](linked-pr.md)).

`[plugins.issues.notion.<id>] hide = [...]`: a row whose value of one of its `fields` equals one of these strings exactly (emoji included) gets the row field `hidden = true`; the panel's `filter = "hidden != true"` hides it and the dashboard action `toggle_filter` (target = panel id) shows it again, in memory only.
