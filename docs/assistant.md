# Assistant

Optional: the preview watches for new work and hands it to the director.

```toml
[assistant]
notion = {}                                       # new tickets of the [notion] sources
slack = { token = "xoxp-…", user = "U…" }         # messages that mention you
```

- **Watches:** new Notion tickets and Slack mentions, every `assistant.notion_seconds` and `assistant.slack_seconds` (see the [settings reference](configuration.md#settings-reference)). Items already there when a source is enabled are not reported.
- **Does by itself:** types each new item into the director pane, which starts a prepared worktree (tab `⚗ [fix] <name>`) for a ticket or a bug report, or summarizes other Slack messages. The prepared tab's agent investigates, writes the fix and runs the checks, then reports "fix ready for review". At most `assistant.max_prepared` prepared worktrees exist at once; past that, new items are listed as pending. When a prepared tab's agent waits `assistant.stuck_minutes` without reporting, the director is told and either answers it or tells you what it needs.
- **Never does:** commit, push, open a pull request, write to Notion or reply on Slack. A prepared worktree applies no ticket workflow; you review and take it from there.

## Slack setup

Slack needs a user token with the `search:read` scope. Run `rexomp setup slack`: an agent creates a Slack app in your workspace with your signed-in browser, asks before anything it writes in Slack, and adds the token and your member id to the config (mode 0600). It never prints the whole token.
