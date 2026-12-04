# Open ticket button

Decided: a rexompTab working on a ticket (Notion ticket or GitHub issue) has an `Open ticket` button (key `o`) in its Work pane that opens the ticket URL in the browser.

- The URL is recorded at spawn with `rexomp spawn --issue <url>`, stored as the rexompTab's single link (`source = "url"`, the same shape the 0.9 import writes from `branch.<branch>.rexomp-ticket`).
- The master passes `--issue` when the goal or trigger event gives a ticket or issue URL.
- Chosen over taking the first URL of the brief, which could be a Figma or pull request link.
- `--link` was rejected as too generic; `--issue` matches the Issues plugin, which covers Notion tickets and GitHub issues.
- rexompTabs spawned before this have no link, so no button.
