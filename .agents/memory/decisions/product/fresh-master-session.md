# Fresh master session

Decided for rexomp (`docs/architecture.md` §5.4): `rexomp` and `rexomp master` start a fresh master omp session by default, like omp; `rexomp resume` resumes the latest master session no live process holds. `rexomp master --new` is gone.

Why: the master's prompt is rebuilt at each launch, but a resumed session keeps its old chat history, including expanded `/rx-…` commands, so after an update the master kept working from stale instructions.
