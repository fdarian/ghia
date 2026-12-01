#!/bin/sh
# Compiles ../App.tsx with the Solid universal preset against ./stub-renderer.ts and runs stub-run.ts on it (see its header). Needs GHIA_BENCH_MESSAGES.
#   PHASE=type|navigate LOOPS=10 WARM=6 sh run-stub.sh
set -eu
here=$(cd "$(dirname "$0")" && pwd)
trap 'rm -f "$here/App.stub.ts"' EXIT
bun "$here/../../mount-cost/compile.ts" "$here/../App.tsx" | sed -e 's#"@ghia/solid"#"./stub-renderer"#' -e '/^import type/d' > "$here/App.stub.ts"
cd "$here"
NODE_ENV=production bun --conditions=browser stub-run.ts
