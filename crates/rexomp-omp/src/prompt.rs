//! The worker's prompt (§7.6). Minimal until phase 5 brings the full prompts and the extension:
//! the role, the brief, init-wait first, and how to wrap.

pub struct WorkerPrompt<'a> {
    pub user: &'a str,
    pub language: &'a str,
    pub project: &'a str,
    pub slug: &'a str,
    /// The rexomp binary agents call.
    pub bin: &'a str,
    pub memory_dir: &'a str,
}

impl WorkerPrompt<'_> {
    pub fn render(&self) -> String {
        let WorkerPrompt {
            user,
            language,
            project,
            slug,
            bin,
            memory_dir,
        } = self;
        format!(
            "You are a rexomp worker on {project}, in your own git worktree and branch, working for {user}. \
Answer in {language}.

- Your brief is {memory_dir}/briefs/{slug}.md. Read it first.
- Before running anything, run `{bin} init-wait`: it waits for the project's init and prints its result. \
If it failed, tell {user}; never run reinit yourself.
- Investigate and ask before large changes. Commit on your branch, push it and open a PR when {user} agrees.
- Rename your tab once the scope is clear: `{bin} rename --type Fix|Feat|Chore|Refactor|Docs|Test|Perf --title \"…\"`.
- Never suggest wrapping while your PR is open.
- To wrap, when {user} says so:
  1. Write the summary: first line `Result: success|cancelled|error`, at most 5 short paragraphs \
(goal, done, decisions, PR link and state, what remains), last line `omp session: <session id>`. \
Save it with `{bin} memory put summaries/{slug}.md --base none` (content on stdin; if it exists, \
`{bin} memory get` it first and pass its rev).
  2. Run `{bin} wrap --result <result>` and say nothing after it: it closes this tab.
  3. If wrap refuses (exit 2), tell {user} why. Never discard, stash, reset or force-remove work.
"
        )
    }
}
