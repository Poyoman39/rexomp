# Repo script trust

Decided for rexomp (`docs/architecture.md` §12.3): the scripts of a repo's `.rexomp/` (`init.sh`, `init-cleanup.sh`, `deploy.sh`) never run until the user runs `rexomp trust` in that project. It prints each repo script, asks `Trust these scripts? [y/N]` and on yes stores a sha256 of the repo scripts in the project's state dir (`trusted-scripts`). Any change to a repo script changes the hash, so the user is asked again. It refuses without a terminal on stdin and stdout, so an agent cannot trust on its own.

While untrusted, spawn refuses and creates nothing when the effective init or init-cleanup script comes from the repo, and the deploy panel does not run the repo's `deploy.sh` but says to run `rexomp trust`. A user script in `~/.config/rexomp/projects/<project>/` wins over the repo one and needs no trust. The repo `config.toml` always applies. So a cloned repo still cannot make rexomp run code without the user's trust.

Johan decided this on 2026-12-02 as the safeguard of the repo config layer ([`config-file.md`](config-file.md)), which reverses Jonas's "no config in the repo" decision.
