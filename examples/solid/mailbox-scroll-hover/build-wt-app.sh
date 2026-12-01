#!/usr/bin/env bash
# Builds /tmp/ghia-cpu-ab/apps/Mailbox-Ghia-wt.app: ghia-bench's Mailbox-Ghia, built the way apps/ghia/build.sh builds it
# (bun run ghia build, then build.ts's Info.plist, then an ad-hoc codesign), but with @ghia/native and @ghia/solid linked from
# THIS worktree instead of ghia-bench/vendor/ghia. Run it again after every JS change in packages/native/js or packages/solid/src.
#   examples/solid/mailbox-scroll-hover/build-wt-app.sh
# The shared ghia-bench checkout is only read: apps/ghia is copied to /tmp/ghia-cpu-ab/build-src/apps/ghia, whose ../../vendor/ghia
# is a symlink to this worktree, so its `link:` dependencies resolve here. The native Rust is not rebuilt: the worktree's
# packages/native/gpuix-native.darwin-arm64.node must be the addon the bench's vendor/ghia has (checked below).
# Bundle id, executable name and Info.plist match the bench's Mailbox-Ghia.app; no bench-build.json is stamped (build-stamp.ts
# would record the bench's vendor/ghia, not this tree), so the harness's stamp reader is not used on this bundle.
#   GHIA_BENCH=~/code/fdarian/ghia-bench   the checkout read for apps/ghia, data/ and the addon to compare
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
worktree="$(cd "$here/../../.." && pwd -P)"
bench="${GHIA_BENCH:-$HOME/code/fdarian/ghia-bench}"
base="$(cd /tmp && pwd -P)/ghia-cpu-ab"
src="$base/build-src"
out="$base/apps/Mailbox-Ghia-wt.app"
addon=packages/native/gpuix-native.darwin-arm64.node

die() { echo "build-wt-app: $*" >&2; exit 1; }

[ -f "$bench/apps/ghia/build.ts" ] || die "no ghia-bench at $bench"
[ -f "$worktree/$addon" ] || die "$worktree/$addon is missing"
[ -f "$bench/vendor/ghia/$addon" ] || die "$bench/vendor/ghia/$addon is missing"
cmp -s "$worktree/$addon" "$bench/vendor/ghia/$addon" \
  || die "the worktree's addon differs from the bench's (the Rust changed?): rebuild it or point this at the right pair"
echo "bun $(bun --version)"

# The JS halves. tsdown's `clean` empties dist/ only, so the addon beside index.cjs stays.
(cd "$worktree/packages/native" && bun run build:js)
(cd "$worktree/packages/solid" && bun run build)
[ -f "$worktree/$addon" ] || die "the addon vanished from $worktree/packages/native during the JS build"

# A private copy of the app: build.ts finds data/ and dist/ two levels up, and its link: dependencies find vendor/ghia there.
mkdir -p "$src/apps" "$src/data"
rm -rf "$src/apps/ghia" "$src/dist"
rsync -a --exclude node_modules --exclude dist "$bench/apps/ghia/" "$src/apps/ghia/"
cp "$bench/data/messages.json" "$src/data/messages.json"
mkdir -p "$src/vendor"
ln -sfn "$worktree" "$src/vendor/ghia"

cd "$src/apps/ghia"
bun install --frozen-lockfile
NODE_ENV=production bun run ghia build
bun build.ts
codesign --force --sign - "$src/dist/Mailbox-Ghia.app"

mkdir -p "$base/apps"
rm -rf "$out"
ditto "$src/dist/Mailbox-Ghia.app" "$out"
codesign --verify --strict "$out"
echo "$out"
