#!/bin/sh
set -eu

usage() {
  echo "usage: scripts/release.sh <version> --notes-file <file>" >&2
  exit 2
}

[ $# -eq 3 ] && [ "$2" = "--notes-file" ] || usage
version=$1
notes=$3
tag="v$version"
[ -f "$notes" ] || { echo "notes file not found: $notes" >&2; exit 1; }

cd "$(dirname "$0")/.."

name=$(sed -n 's/^REXOMP_RELEASE_NAME = "\(.*\)"$/\1/p' .cargo/config.toml)
[ -n "$name" ] || { echo "REXOMP_RELEASE_NAME is not set in .cargo/config.toml" >&2; exit 1; }

[ -z "$(git status --porcelain)" ] || { echo "the working tree is not clean" >&2; exit 1; }
[ "$(git rev-parse --abbrev-ref HEAD)" = main ] || { echo "not on main" >&2; exit 1; }
current=$(sed -n '/^\[workspace\.package\]/,/^\[/s/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
[ "$current" = "$version" ] || { echo "Cargo.toml is at $current, not $version" >&2; exit 1; }
git fetch -q origin main
[ "$(git rev-parse HEAD)" = "$(git rev-parse origin/main)" ] || { echo "main is not in sync with origin/main" >&2; exit 1; }
! git rev-parse -q --verify "refs/tags/$tag" >/dev/null || { echo "tag $tag already exists" >&2; exit 1; }

cargo clippy --quiet -- -D warnings

rm -rf target/distrib
dist build --artifacts=all --tag="$tag" \
  --target aarch64-apple-darwin --target x86_64-apple-darwin \
  --target aarch64-unknown-linux-gnu --target x86_64-unknown-linux-gnu
cat scripts/install-dependencies.sh >> target/distrib/rexomp-installer.sh
installer_sum=$(cd target/distrib && shasum -a 256 rexomp-installer.sh)
awk -v line="$installer_sum" '$2 == "rexomp-installer.sh" || $2 == "*rexomp-installer.sh" { print line; next } { print }' target/distrib/sha256.sum > target/distrib/sha256.sum.new
mv target/distrib/sha256.sum.new target/distrib/sha256.sum
manifest=$(mktemp)
dist manifest --artifacts=all --output-format=json --no-local-paths --tag="$tag" > "$manifest"
mv "$manifest" target/distrib/dist-manifest.json
chmod 644 target/distrib/dist-manifest.json

assets="dist-manifest.json rexomp-installer.sh sha256.sum source.tar.gz source.tar.gz.sha256"
for target in aarch64-apple-darwin x86_64-apple-darwin aarch64-unknown-linux-gnu x86_64-unknown-linux-gnu; do
  assets="$assets rexomp-$target.tar.xz rexomp-$target.tar.xz.sha256"
done
files=""
for asset in $assets; do
  [ -s "target/distrib/$asset" ] || { echo "missing artifact: $asset" >&2; exit 1; }
  files="$files target/distrib/$asset"
done

body=$(mktemp)
trap 'rm -f "$body"' EXIT
{ cat "$notes"; echo; jq -r .announcement_github_body target/distrib/dist-manifest.json; } > "$body"

# Annotated, so it also works with `tag.gpgsign = true`.
git tag -m "rexomp $version" "$tag"
git push -q origin "$tag"
# A version with a `-` (1.0.0-rc.1) is a pre-release: never "latest", so 0.x users are not moved.
case "$version" in
*-*)
  gh release create "$tag" --title "$tag — $name" --notes-file "$body" --prerelease $files
  installer="https://github.com/Poyoman39/rexomp/releases/download/$tag/rexomp-installer.sh"
  ;;
*)
  gh release create "$tag" --title "$tag — $name" --notes-file "$body" $files
  installer="https://github.com/Poyoman39/rexomp/releases/latest/download/rexomp-installer.sh"
  tap=$(mktemp -d)
  gh repo clone Poyoman39/homebrew-tap "$tap" -- -q
  sha() { cut -d ' ' -f 1 "target/distrib/rexomp-$1.tar.xz.sha256"; }
  base="https://github.com/Poyoman39/rexomp/releases/download/$tag"
  cat > "$tap/Formula/rexomp.rb" <<EOF
class Rexomp < Formula
  desc "Orchestrate oh-my-pi coding agents in Rex terminal panes"
  homepage "https://github.com/Poyoman39/rexomp"
  license "LGPL-3.0-only"

  on_macos do
    on_arm do
      url "$base/rexomp-aarch64-apple-darwin.tar.xz"
      sha256 "$(sha aarch64-apple-darwin)"
    end
    on_intel do
      url "$base/rexomp-x86_64-apple-darwin.tar.xz"
      sha256 "$(sha x86_64-apple-darwin)"
    end
  end

  on_linux do
    on_arm do
      url "$base/rexomp-aarch64-unknown-linux-gnu.tar.xz"
      sha256 "$(sha aarch64-unknown-linux-gnu)"
    end
    on_intel do
      url "$base/rexomp-x86_64-unknown-linux-gnu.tar.xz"
      sha256 "$(sha x86_64-unknown-linux-gnu)"
    end
  end

  def install
    bin.install "rexomp"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/rexomp --version")
  end
end
EOF
  git -C "$tap" commit -qam "rexomp $version"
  git -C "$tap" push -q origin main
  rm -rf "$tap"
  ;;
esac

status=$(curl -sIL -o /dev/null -w '%{http_code}' "$installer")
echo "Released $tag; installer URL status: $status"
[ "$status" = 200 ]
