#!/usr/bin/env bash
# A/B of ghia-bench's Mailbox apps on the bench's input phases, with counters per thread and per CPU tier (live-phase.ts).
#   examples/solid/mailbox-scroll-hover/live-ab-tiers.sh [--pairs N] [--smoke] [--env-check]
# Per pair, one launch of each arm (default: Mailbox-Ghia, then Mailbox-GPUI, and a third arm, "ghia-env", when GHIA_ENV is set),
# each in its own process, run through the bench's order in that one process:
#   idle scroll hover type@first navigate@first type@2 navigate@2 type@steady navigate@steady
# Each launch + its phases runs under `lockf -k /tmp/ghia-bench-screen.lock`, so sibling sessions never share the screen, and
# the driver refuses to start while a `bench.ts` is running. The screen must be unlocked with the display awake (aborts otherwise)
# and the app must be active and uncovered after launch (benchhelper window, the harness's own check).
# Apps are copied once to /tmp/ghia-cpu-ab/apps (never rebuilt there; delete the dir to refresh) because other sessions rebuild
# ghia-bench/dist. Output: /tmp/ghia-cpu-ab/<timestamp>/runs.jsonl (one raw record per phase), <arm>-<pair>.txt (tables) and
# summary.txt (medians across pairs).
#   PAIRS=3            number of pairs (--pairs overrides)
#   ARMS="ghia gpui"   the arms, in launch order. ghia = ghia-bench's Mailbox-Ghia, gpui = Mailbox-GPUI, ghia-env = Mailbox-Ghia with
#                      GHIA_ENV, ghia-wt = /tmp/ghia-cpu-ab/<worktree-basename>/apps/Mailbox-Ghia-wt.app, the bench app built from THIS
#                      worktree's JS by build-wt-app.sh (never copied or rebuilt here; its wt-build.json, the worktree path,
#                      git HEAD and dirty flag, goes into the run's RUN_META as "wt"), e.g. ARMS="ghia ghia-wt". The summary's ratio column is
#                      the first arm over the second. Unset: "ghia gpui", plus ghia-env when GHIA_ENV is set.
#   GHIA_ENV="K=V ..." environment for the third arm, e.g. GHIA_ENV="BUN_JSC_useFTLJIT=0". LaunchServices does not pass the
#                      caller's environment, so that arm is launched with `open -n --env K=V` and its pid found by bundle path
#   POLL_MS, IDLE_SECONDS  passed to live-phase.ts (defaults 50 ms, 10 s)
#   SAMPLE=1           also run `sample` (1 ms) on the app pid during type@steady and navigate@steady, plus an extra idle@post (the idle
#                      baseline), writing <arm>-<pair>.<phase@label>.txt next to the tables (live-phase.ts SAMPLE_PHASES)
#   SAMPLE_REPS=1      with SAMPLE=1, how many sampled repetitions of type@steady, navigate@steady (the extra ones are type@steady2, ...)
#   XCTRACE_PHASES="type@steady:9,navigate@steady:8"  record an xctrace trace of the app around those phases (live-phase.ts XCTRACE_PHASES), written to
#                      ${XCTRACE_DIR:-<output dir>}/<arm>-<pair>.<phase>.trace; XCTRACE_TEMPLATE ("CPU Counters", "CPU Profiler") and XCTRACE_OPTIONS
#                      (a --recording-options JSON file) pick what is recorded. xctrace-report.py reads the traces.
#   --smoke            one Ghia launch with idle (3 s) and type only; prints the tables, no summary
#   --env-check        one launch of the ghia-env arm that only checks GHIA_ENV reaches the process (ps eww), then quits
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# ps reports the resolved path (/private/tmp), which is what is_our_process compares against.
base="$(cd /tmp && pwd -P)/ghia-cpu-ab"
apps="$base/apps"
wt_apps="$base/$(basename "$(cd "$here/../../.." && pwd -P)")/apps"
dist="${GHIA_BENCH_DIST:-$HOME/code/fdarian/ghia-bench/dist}"
helper="${GHIA_BENCH_HELPER:-$HOME/code/fdarian/ghia-bench/harness/bin/benchhelper}"
lock=/tmp/ghia-bench-screen.lock
all_phases="idle scroll hover type@first navigate@first type@2 navigate@2 type@steady navigate@steady"

die() { echo "live-ab-tiers: $*" >&2; exit 1; }

refuse_if_bench_running() {
  local running
  running="$(pgrep -fl 'bench\.ts' || true)"
  [ -z "$running" ] || die "a bench is running, not starting:
$running"
}

check_screen() {
  local locked asleep
  locked="$(ioreg -n Root -d1 -a | plutil -extract IOConsoleLocked raw -)"
  [ "$locked" = false ] || die "the screen is locked (IOConsoleLocked=$locked): unlock it first, a locked screen stops the display link"
  asleep="$(bun -e 'import { dlopen } from "bun:ffi"; const cg = dlopen("/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics", { CGMainDisplayID: { args: [], returns: "u32" }, CGDisplayIsAsleep: { args: ["u32"], returns: "u32" } }); console.log(cg.symbols.CGDisplayIsAsleep(cg.symbols.CGMainDisplayID()))')"
  [ "$asleep" = 0 ] || die "the display is asleep: wake it first"
}

bundle_of() {
  case "$1" in
    ghia | ghia-env) echo "$apps/Mailbox-Ghia.app" ;;
    ghia-wt) echo "$wt_apps/Mailbox-Ghia-wt.app" ;;
    gpui) echo "$apps/Mailbox-GPUI.app" ;;
    *) die "unknown arm $1" ;;
  esac
}

# The pid of the one process running a private copy of the bundle; the copies' paths are ours alone.
pid_of_bundle() {
  pgrep -f "$1/Contents/MacOS/" | head -1 || true
}

is_our_process() {
  local pid="$1" bundle="$2"
  [[ "$pid" =~ ^[1-9][0-9]*$ ]] || return 1
  [[ "$(ps -p "$pid" -o comm= 2>/dev/null)" == "$bundle/Contents/MacOS/"* ]]
}

quit_app() {
  local pid="$1" bundle="$2"
  kill -0 "$pid" 2>/dev/null || return 0
  is_our_process "$pid" "$bundle" || { echo "live-ab-tiers: pid $pid is not a process of $bundle, not signalling it" >&2; return 0; }
  kill -TERM "$pid"
  for _ in $(seq 1 60); do kill -0 "$pid" 2>/dev/null || return 0; sleep 0.25; done
  if is_our_process "$pid" "$bundle"; then
    kill -KILL "$pid"
    echo "live-ab-tiers: pid $pid did not quit on SIGTERM, sent SIGKILL" >&2
  else
    echo "live-ab-tiers: pid $pid did not quit on SIGTERM and is no longer a process of $bundle, no SIGKILL sent" >&2
  fi
}

launch_app() {
  local arm="$1" bundle="$2"
  [ -z "$(pid_of_bundle "$bundle")" ] || die "$bundle is already running"
  if [ "$arm" = ghia-env ]; then
    local args=()
    for pair in $GHIA_ENV; do args+=(--env "$pair"); done
    open -n "${args[@]}" "$bundle"
    local pid=""
    for _ in $(seq 1 80); do
      pid="$(pid_of_bundle "$bundle")"
      [ -n "$pid" ] && "$helper" window --pid "$pid" >/dev/null 2>&1 && break
      sleep 0.25
    done
    [ -n "$pid" ] || die "$arm did not start"
    echo "$pid"
  else
    "$helper" launch --app "$bundle" | jq -r .pid
  fi
}

# type@steady:6,navigate@steady:5,type@steady2:6,... idle@post:11 (name:seconds the sampler runs)
sample_phases() {
  local list="type@steady:6,navigate@steady:5" n
  for n in $(seq 2 "${SAMPLE_REPS:-1}"); do list="$list,type@steady$n:6,navigate@steady$n:5"; done
  echo "$list,idle@post:11"
}

session() {
  local arm="$1" pair="$2" out="$3" phases="$4"
  refuse_if_bench_running
  check_screen
  # Not local: the EXIT trap runs after this function has returned.
  bundle="$(bundle_of "$arm")"
  pid="$(launch_app "$arm" "$bundle")"
  [[ "$pid" =~ ^[1-9][0-9]*$ ]] || die "launch of $arm returned pid '$pid'"
  trap 'quit_app "$pid" "$bundle"' EXIT
  echo "== $arm pair $pair pid $pid load $(sysctl -n vm.loadavg)"
  if [ "${ENV_CHECK:-0}" = 1 ]; then
    if ps eww -p "$pid" | tr ' ' '\n' | grep -q "^${GHIA_ENV%% *}\$"; then
      echo "env check: ${GHIA_ENV%% *} IS in the environment of pid $pid"
    else
      echo "env check: ${GHIA_ENV%% *} is NOT visible in the environment of pid $pid (ps eww)"
    fi
    return 0
  fi
  sleep 3.5
  local window
  window="$("$helper" window --pid "$pid")"
  echo "$window" | jq -c '{appActive, frontmost, coveredFraction}'
  [ "$(echo "$window" | jq -r '.appActive and .coveredFraction == 0')" = true ] || die "$arm is not the active, uncovered app: $window"
  local meta wt=null
  if [ "$arm" = ghia-wt ]; then
    [ -f "$bundle/Contents/Resources/wt-build.json" ] || die "$bundle has no wt-build.json: rebuild it with build-wt-app.sh"
    wt="$(jq -c . "$bundle/Contents/Resources/wt-build.json")"
  fi
  meta="$(jq -cn --arg arm "$arm" --argjson pair "$pair" --arg env "${GHIA_ENV:-}" --argjson wt "$wt" \
    '{arm: $arm, pair: $pair, env: (if $arm == "ghia-env" then $env else "" end)} + (if $wt == null then {} else {wt: $wt} end)')"
  if [ "${SAMPLE:-0}" = 1 ]; then
    export SAMPLE_PREFIX="$out/$arm-$pair" SAMPLE_PHASES="$(sample_phases)"
  fi
  if [ -n "${XCTRACE_PHASES:-}" ]; then
    export XCTRACE_PREFIX="${XCTRACE_DIR:-$out}/$arm-$pair"
  fi
  RUN_META="$meta" JSONL="$out/runs.jsonl" bun "$here/live-phase.ts" "$pid" $phases | tee "$out/$arm-$pair.txt"
}

if [ "${1:-}" = --session ]; then
  # Re-entered under lockf: the screen is ours.
  shift
  session "$@"
  exit 0
fi

pairs="${PAIRS:-3}"
phases="$all_phases"
smoke=0
env_check=0
while [ $# -gt 0 ]; do
  case "$1" in
    --pairs) pairs="$2"; shift 2 ;;
    --smoke) smoke=1; pairs=1; phases="idle type@first"; export IDLE_SECONDS="${IDLE_SECONDS:-3}"; shift ;;
    --env-check) env_check=1; pairs=1; shift ;;
    *) die "unknown argument $1" ;;
  esac
done

refuse_if_bench_running
mkdir -p "$apps"
out="$base/$(date +%Y%m%d-%H%M%S)"
mkdir -p "$out"
: > "$out/runs.jsonl"
echo "output: $out"

if [ "${SAMPLE:-0}" = 1 ] && [ "$smoke" = 0 ]; then
  for n in $(seq 2 "${SAMPLE_REPS:-1}"); do phases="$phases type@steady$n navigate@steady$n"; done
  phases="$phases idle@post"
fi
if [ -n "${ARMS:-}" ]; then
  read -r -a arms <<< "$ARMS"
else
  arms=(ghia gpui)
  [ -z "${GHIA_ENV:-}" ] || arms+=(ghia-env)
fi
if [ "$smoke" = 1 ] && [ -z "${ARMS:-}" ]; then arms=(ghia); fi
[ "${#arms[@]}" -gt 0 ] || die "no arms"
for arm in "${arms[@]}"; do
  [ "$arm" != ghia-env ] || [ -n "${GHIA_ENV:-}" ] || die "the ghia-env arm needs GHIA_ENV"
  bundle="$(bundle_of "$arm")"
  if [ ! -d "$bundle" ]; then
    [ "$arm" != ghia-wt ] || die "$bundle is missing: run $here/build-wt-app.sh"
    ditto "$dist/$(basename "$bundle")" "$bundle"
  fi
done
if [ "$env_check" = 1 ]; then
  [ -n "${GHIA_ENV:-}" ] || die "--env-check needs GHIA_ENV"
  arms=(ghia-env)
  export ENV_CHECK=1
fi

for pair in $(seq 1 "$pairs"); do
  for arm in "${arms[@]}"; do
    echo "waiting for the screen lock ($arm, pair $pair)"
    lockf -k -t 7200 "$lock" bash "${BASH_SOURCE[0]}" --session "$arm" "$pair" "$out" "$phases"
  done
done

if [ "$smoke" = 0 ] && [ "$env_check" = 0 ]; then
  bun "$here/live-ab-summary.ts" "$out" | tee "$out/summary.txt"
fi
