#!/bin/sh
# Install rexomp-next from this checkout as ~/.local/bin/rexomp-next, to test a branch before merging.
# Usage: scripts/install-next.sh [--uninstall]
set -eu

root="$HOME/.local/share/rexomp-next"
link="$HOME/.local/bin/rexomp-next"
repo=$(cd "$(dirname "$0")/.." && pwd)

ours() {
	[ -L "$link" ] && [ "$(readlink "$link")" = "$root/bin/rexomp-next" ]
}

case "${1:-}" in
--uninstall)
	if ours; then rm "$link"; fi
	rm -rf "$root"
	echo "rexomp-next uninstalled"
	exit 0
	;;
"") ;;
*)
	echo "usage: $0 [--uninstall]" >&2
	exit 2
	;;
esac

if [ -e "$link" ] || [ -L "$link" ]; then
	if ! ours; then
		echo "install-next: $link exists and is not ours; leaving it alone" >&2
		exit 1
	fi
fi

cargo install --path "$repo/crates/rexomp" --root "$root" --target-dir "$repo/target" --locked --force --quiet
mkdir -p "$(dirname "$link")"
ln -sfn "$root/bin/rexomp-next" "$link"

commit=$(git -C "$repo" rev-parse --short HEAD)
if [ -n "$(git -C "$repo" status --porcelain)" ]; then commit="$commit (with uncommitted changes)"; fi
echo "rexomp-next installed at $link from $(git -C "$repo" rev-parse --abbrev-ref HEAD) $commit"
case ":$PATH:" in
*":$HOME/.local/bin:"*) ;;
*) echo "note: $HOME/.local/bin is not on PATH" ;;
esac
