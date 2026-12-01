# Issue sources

Status in rexomp 1.0: 0.x only. `[notion]` and `[github]` are ignored with a note; the `issues` dashboard template reads tickets and review requests from command sources ([`dashboard-templates.md`](dashboard-templates.md)), and a built-in Notion source is deferred to a Notion plugin.

Decided: the preview's issue panel is named "Issues". Each project picks its issue source in its own entry: Notion (`[notion]`) and/or GitHub (`[github]` with `repo = "owner/name"`). GitHub issues are read with the `gh` CLI: the open issues of the repo assigned to the current user, listed under a "GitHub · owner/name" heading.

```toml
[projects."/path/to/project"]
notion = {}
github = { repo = "owner/name" }
```

First iteration: a GitHub issue offers only Open in browser and Start work. The Notion ticket workflow (`on_start`/`on_finish`) does not apply to GitHub issues.

After the ticket sources, the panel lists the pull requests waiting for the user's review (see [`review-requests.md`](review-requests.md)), and ticket rows show their linked pull request (see [`linked-pr.md`](linked-pr.md)).
