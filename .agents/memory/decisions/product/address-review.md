# Address review

Decided for rexomp 1.0: the Work pane shows `Address review` (`r`) when the rexompTab's pull request has unresolved review threads, and sends them to the rexompTab's agent as one message. Dashboard rows have no such button.

## Superseded: rexomp 0.x

Still how rexomp 0.x works.

Decided: a worktree whose pull request has unresolved review threads gets an "Address review" button (`r`) in the Worktrees panel, right after Open PR. It sends those comments to the worktree's omp agent so it fixes them. No options, no configuration.

- The threads come from `gh api graphql` (`repository.pullRequest.reviewThreads`, first 100 threads and 100 comments per thread), keeping those where `isResolved` is false. They are read with the worktree's pull request, by the same background lookup and cache (`preview.pr_cache_seconds`). When `gh` fails, there are no threads and no button.
- The message is one line: a short instruction, then each comment as `path:line: text` (just `path` when GitHub gives no line), comments separated by ` · `, whitespace inside a comment collapsed. It is one line because `rex send` documents nothing about newlines, and a newline could submit the message early.
- The message is typed with `rex send` into the omp pane of the worktree's tab (see [`../tech/director-reports.md`](../tech/director-reports.md)). The omp pane is the block of the tab whose foreground process is `omp` (`rex block call -b <block> process`), so the text is never typed into a shell. No tab open: the status says "Open the tab first". No block running omp: "No omp agent in the tab".
