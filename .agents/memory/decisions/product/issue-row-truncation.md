# Issue row truncation

Status: stale (rexomp 0.x only, compatibility removed 2026-12-15).

Status in rexomp 1.0: 0.x only, replaced by the dashboard's width rules: a table cell is cut to its display width and ends with `…` (`rexomp-tui/src/text.rs`).

Decided: an Issues panel row wider than the panel ends with `…` instead of being cut at the border. Widths are display widths. The linked pull request summary of a ticket and the author of a review request stay whole: only the title is shortened.
