#!/bin/sh
# Build rexomp from this checkout and install it as ~/.local/bin/rexomp, to try a branch.
# Usage: scripts/install-dev.sh [--uninstall]
set -eu

repo=$(cd "$(dirname "$0")/.." && pwd)
bin="$HOME/.local/bin/rexomp"

case "${1:-}" in
--uninstall)
	cargo uninstall --root "$HOME/.local" rexomp 2>/dev/null || true
	echo "rexomp uninstalled from $bin"
	exit 0
	;;
"") ;;
*)
	echo "usage: $0 [--uninstall]" >&2
	exit 2
	;;
esac

release_bin="${CARGO_HOME:-$HOME/.cargo}/bin/rexomp"
# The `rexomp` PATH resolves to once this build is in ~/.local/bin.
first_on_path() (
	set -f
	IFS=:
	for dir in $PATH; do
		if [ "$dir" = "$HOME/.local/bin" ] || [ -x "$dir/rexomp" ]; then
			echo "$dir/rexomp"
			return
		fi
	done
)
if [ -x "$release_bin" ] && [ "$(first_on_path)" = "$bin" ]; then
	echo "warning: \`rexomp\` will run this dev build ($bin), not the release install ($release_bin): $HOME/.local/bin comes first in PATH. Go back to the release with scripts/install-dev.sh --uninstall."
fi

cargo install --path "$repo" --root "$HOME/.local" --target-dir "$repo/target" --locked --force --quiet

commit=$(git -C "$repo" rev-parse --short HEAD)
if [ -n "$(git -C "$repo" status --porcelain)" ]; then commit="$commit (with uncommitted changes)"; fi
echo "rexomp $("$bin" --version | head -n 1 | cut -d' ' -f2) installed at $bin from $(git -C "$repo" rev-parse --abbrev-ref HEAD) $commit"
case ":$PATH:" in
*":$HOME/.local/bin:"*)
	first=$(command -v rexomp || true)
	if [ "$first" != "$bin" ]; then echo "warning: \`rexomp\` runs $first, not this dev build: put $HOME/.local/bin before $(dirname "$first") in PATH, or run $bin"; fi
	;;
*) echo "note: $HOME/.local/bin is not on PATH" ;;
esac
