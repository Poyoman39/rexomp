# Review requests

Status in rexomp 1.0: 0.x only, replaced by the `issues_reviews` section of the `issues` dashboard template, fed by a command source ([`dashboard-templates.md`](dashboard-templates.md)).

Decided: the Issues panel ends with a "Review requests" section listing the open pull requests of the project's GitHub repository where the user's review is requested, one row each: `#12 Title · @author`. The repository is the configured `[github] repo`, or else the one of the git `origin` remote when it points to github.com. The list comes from `gh pr list --repo owner/name --search "review-requested:@me" --state open`, which also returns the head branch (`gh search prs` does not).

The section is absent when the project has no GitHub repository or when `gh` fails (not installed, not logged in); a configured repository already shows `gh` errors in its own GitHub section.

A review request offers Open in browser and Start work. Start work fetches the pull request's branch from `origin` and creates a worktree on that existing branch, with a task asking to review the pull request. Pull requests from forks are not handled: their branch is not on `origin`.
