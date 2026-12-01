# CI manual only

Decided: CI (`.github/workflows/ci.yml`) runs only by hand (`workflow_dispatch`, from the Actions tab or `gh workflow run ci.yml`), never on push or pull request, because GitHub's free macOS runners keep timing out or getting cancelled and each failure emails the maintainer. Releases are already built locally ([`distribution.md`](distribution.md)). The checks (`cargo fmt --check`, clippy, tests, the extension's bun build and tests, `cargo deny`) run locally before merging.
