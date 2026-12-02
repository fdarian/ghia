// Profiling proxy for ghia-bench's Scroll and Hover phases on the test renderer, in the way of the profile-*.tsx files of
// examples/. App.tsx and types.ts are the bench app's mailbox, verbatim, and the messages are the bench's data.
//
// Run, from examples/ (Solid's JSX is compiled by the Vite config there, so `bun` on this file alone does not run it):
//   cd examples && GHIA_BENCH_MESSAGES=/path/to/ghia-bench/data/messages.json PHASE=scroll|hover|idle bun run profile-mailbox
// Use a release addon (`bun run build` in packages/native). A tick is 1000/120 ms: one input (none in idle), then clockAdvance +
// dispatchNativeEvents + drawFrame, the way a display link ends a frame (inline draws are off; drawFrame paints only a dirty
// window). Instructions are the process's ri_instructions, which include native threads.
//
// Env of the profile:
//   APP=stack     measures ghia-bench's "Solid stack" app (../mailbox-stack: StyleX and @tanstack/solid-virtual, a div scroller rather
//                 than <virtual-list>) with its StyleX stylesheet (StyleX's dev runtime writes it to the head under `ghia dev`), instead of the plain
//                 mailbox of ./App.tsx (APP=plain, the default). The scroll point, the hover column and the row height are the
//                 bench's for both. The list is then found as the scrolling ancestor of the element at the scroll point, and the
//                 `visibleRange` event, which only <virtual-list> emits, stays at 0. SCROLLBAR, NO_ROW_HOVER, NO_FOLDER_HOVER and
//                 ROW_BG are env of ./App.tsx and do nothing for the stack app (the run prints a note if one is set)
//   GHIA_BENCH_MESSAGES  path of ghia-bench's data/messages.json (required: there is no default, the run stops without it)
//   PHASE=scroll  360 wheel events of +30 (DOM sign; the harness posts CG dy=-30) down, then 360 of -30 up, at (430,442)
//   PHASE=hover   240 moves along x=430 from y=84 to 799 and 240 back, with movement deltas
//   PHASE=idle    TICKS (default 720) ticks with no input
//   EVENTS=n      events per direction (scroll 360, hover 240)
//   LOOPS=n       runs the steps n times in one measurement (1)
//   AFTER_SCROLL=1  PHASE=hover only: first the bench's scroll phase (360 wheel events down, 360 up, one tick each) in the same window, as a bench
//                 session runs hover after scroll; the list is back at scrollTop 0 when the hover starts
//   SCROLL_DELTA  pixels of a wheel event (30)
//   SCROLL_X / SCROLL_Y   where the wheel and the pointer are (430, 442)
//   TAIL_MS=500   ticks without input after the last event, reported separately (0 turns it off)
//   WHEEL_PHASE=moved  gesture phase of each wheel; AppKit reports a phaseless wheel to GPUI as "moved", a bare simulate call is "started"
//   RAW=1         only the loops: no counters, no event wrappers, no per-stage reads (for `sample` and `bun --cpu-prof`)
//   SPLIT=1       times the native simulate call and the JS dispatch of its events apart (the input stage otherwise is one call)
//   LOOP_LOG=1    RAW only: reads the counter around each tick and prints, per loop, its instructions and the median of its row crossings (a flat series is a regime that does not drift)
//   HOLD_MS=0     waits before the loop (time to attach `sample`)
//   JSON=1        also prints the aggregates as JSON
//   DUMP_TICKS=file   the scrollPatch counters of each tick, as JSON lines (DUMP_ALL=1: every counter, and the instructions of each stage)
//   HOVER_RESYNC=live  resyncs the hover from the draw that moved the rows under the pointer, as a live window does, so the hover tick of a
//                 wheel event is still pending when the next one arrives; the test window's default waits for the next frame callback
//   A11Y=0        takes the pretend screen reader the test window starts with away (as a bench run has none)
//   ACTIVE=1      the window is key and the search input is focused, so its caret blinks (the executor's clock moves with each tick);
//                 DEBUG_BLINK=1 prints the patch counters across six blinks
//   EXECUTOR_CLOCK=1  moves the executor's clock with each tick, as a live window's runs, so the timers of the page fire: the hover that follows a
//                 scroll 500 ms after its last wheel event (the TAIL_MS ticks), and the end of a scrollbar's hold. Without it they never do
//   SETTLE_LAX=1  the settling step (600 ticks until 120 in a row paint nothing) no longer stops the run when the window keeps painting, as with an
//                 app whose caret blink paints whole frames; the measurement then includes those frames
// Env of App.tsx, which change the app being measured:
//   SCROLLBAR=none  the list has no scrollbar (scrollbarWidth: 'none'), so a frame is not a `Thumb`
//   NO_ROW_HOVER=1  the message rows have no hover style; NO_FOLDER_HOVER=1  the folders have none; ROW_BG=1  rows have a white background
import { existsSync, readFileSync } from "node:fs"
import { createTestRoot, type TestElement } from "@ghia/solid/testing"
import {
  createTickRunner,
  dumpTicks,
  median,
  paintedOf,
  readInstructions,
  readOverhead,
  reportPatchedFrames,
  reportScrollPatch,
  sum,
  summarize,
  type Step,
  type Tick,
} from "../profile-kit"
import type { Message } from "./types"

const MESSAGES_PATH = process.env.GHIA_BENCH_MESSAGES
if (!MESSAGES_PATH) throw new Error("GHIA_BENCH_MESSAGES must be the path of ghia-bench's data/messages.json")
if (!existsSync(MESSAGES_PATH)) throw new Error(`GHIA_BENCH_MESSAGES is ${MESSAGES_PATH}, which does not exist`)
const APP = process.env.APP ?? "plain"
if (APP !== "plain" && APP !== "stack") throw new Error(`APP must be plain or stack, got ${APP}`)
const PHASE = process.env.PHASE ?? "scroll"
if (PHASE !== "scroll" && PHASE !== "hover" && PHASE !== "idle") throw new Error(`PHASE must be scroll, hover or idle, got ${PHASE}`)
const RAW = process.env.RAW === "1"
const SPLIT = process.env.SPLIT === "1"
const HOLD_MS = Number(process.env.HOLD_MS ?? "0")
const TAIL_MS = Number(process.env.TAIL_MS ?? "500")
const WHEEL_PHASE = (process.env.WHEEL_PHASE ?? "moved") as "started" | "moved" | "ended" | "cancelled"
const EVENTS = Number(process.env.EVENTS ?? (PHASE === "hover" ? "240" : "360"))
const TICKS = Number(process.env.TICKS ?? String(360 * 2))
const TICK_MS = 1000 / 120
const WINDOW = { width: 1280, height: 800 }
const SCROLL_AT = { x: Number(process.env.SCROLL_X ?? "430"), y: Number(process.env.SCROLL_Y ?? "442") }
const SCROLL_DELTA = Number(process.env.SCROLL_DELTA ?? "30")
const HOVER_X = 430
const HOVER_FROM = 84
const HOVER_TO = 799
const ROW_HEIGHT = 72


// Imported by the app chosen only: the stack app's StyleX files are not transformed in a plain run.
const Mailbox =
  APP === "stack" ? (await import("../mailbox-stack/stack")).StackApp : (await import("./App")).App
if (APP === "stack") {
  const ignored = ["SCROLLBAR", "NO_ROW_HOVER", "NO_FOLDER_HOVER", "ROW_BG"].filter((name) => process.env[name] !== undefined)
  if (ignored.length > 0) console.error(`note: ${ignored.join(", ")} is env of the plain App.tsx and does nothing for APP=stack`)
}

const messages = JSON.parse(readFileSync(MESSAGES_PATH, "utf8")) as Message[]
const root = createTestRoot({ ...WINDOW, appearance: "light" })
const renderer = root.renderer
// eslint-disable-next-line @typescript-eslint/no-explicit-any
const native = (renderer as any).native as {
  drainEvents(): Array<{ eventType: string }>
  simulateScrollWheel(x: number, y: number, dx: number, dy: number, modifiers?: string, phase?: string): void
  simulateMouseMove(x: number, y: number, modifiers?: string, movementX?: number, movementY?: number): void
}

if (process.env.A11Y === "0") renderer.setA11yActive(false)
const mountStart = performance.now()
root.render(() => <Mailbox messages={messages} />)
const mountMs = performance.now() - mountStart
renderer.clockPause()
renderer.setInlineDraws(false)
if (process.env.HOVER_RESYNC === "live") renderer.setHoverResyncByFrame(false)

const runner = createTickRunner(renderer, {
  tickMs: TICK_MS,
  advanceExecutor: process.env.ACTIVE === "1" || process.env.EXECUTOR_CLOCK === "1",
  split: SPLIT,
  raw: RAW,
})
const frameStep = runner.frameStep
const runTick = runner.runTick


runner.settle(process.env.SETTLE_LAX === "1")

if (process.env.ACTIVE === "1") {
  // The caret of the autofocused search input blinks only while the window is key.
  renderer.setWindowActive(true)
  const input = renderer.findByType("input")[0]
  if (!input) throw new Error("no <input> in the app")
  renderer.focusElement(input.id)
  for (let i = 0; i < 20; i++) frameStep(TICK_MS)
  if (process.env.DEBUG_BLINK === "1") {
    console.error("focused", JSON.stringify(renderer.getFocusedElementId()), "input", input.id)
    const before = renderer.getPatchCounters()
    for (let i = 0; i < 6; i++) { renderer.advanceTime(500) }
    console.error("blink", JSON.stringify(before), JSON.stringify(renderer.getPatchCounters()))
  }
}

// The message list: the plain app's <virtual-list>, and for the stack app the nearest scrolling ancestor of what is at the scroll
// point (the list is a div with overflow-y: auto, so its type says nothing).
function findList(): TestElement {
  if (APP === "plain") {
    const virtualList = renderer.findByType("virtual-list")[0]
    if (!virtualList) throw new Error("no <virtual-list> in the app")
    return virtualList
  }
  for (const hit of renderer.getElementsAt(SCROLL_AT.x, SCROLL_AT.y)) {
    for (let element = renderer.getElement(hit); element; element = element.parentId === null ? undefined : renderer.getElement(element.parentId)) {
      const metrics = renderer.getScrollMetrics(element.id)
      // [scrollLeft, scrollTop, scrollWidth, scrollHeight, clientWidth, clientHeight]
      if (metrics && metrics[3]! > metrics[5]!) return element
    }
  }
  throw new Error(`no scrolling element at (${SCROLL_AT.x}, ${SCROLL_AT.y}), so no message list for APP=stack`)
}
const list = findList()
const scrollTop = () => renderer.getScrollMetrics(list.id)![1]!


// ── Steps ───────────────────────────────────────────────────────

const none = () => "tick"
const steps: Step[] = []
let scrollTopAfterDown: number | null = null
let scrollTopAfterUp: number | null = null

if (PHASE === "scroll") {
  const wheel = (dy: number) => () => renderer.dispatchScrollWheel(SCROLL_AT.x, SCROLL_AT.y, 0, dy, undefined, WHEEL_PHASE)
  const nativeWheel = (dy: number) => () => native.simulateScrollWheel(SCROLL_AT.x, SCROLL_AT.y, 0, dy, undefined, WHEEL_PHASE)
  const category = (tick: Tick) => (tick.batchCalls > 0 ? "mutation batch applied (window moved)" : "no mutation batch")
  for (let i = 0; i < EVENTS; i++) steps.push({ label: `down ${i}`, category, input: wheel(SCROLL_DELTA), nativeInput: nativeWheel(SCROLL_DELTA) })
  for (let i = 0; i < EVENTS; i++) steps.push({ label: `up ${i}`, category, input: wheel(-SCROLL_DELTA), nativeInput: nativeWheel(-SCROLL_DELTA) })
} else if (PHASE === "hover") {
  const stepY = (HOVER_TO - HOVER_FROM) / (EVENTS - 1)
  const category = (tick: Tick) => {
    const [from, to] = tick.label.split(" ")[1]!.split(">").map(Number) as [number, number]
    return Math.floor((from - HOVER_FROM) / ROW_HEIGHT) === Math.floor((to - HOVER_FROM) / ROW_HEIGHT) ? "same row" : "row crossing"
  }
  let previous = HOVER_FROM
  const move = (y: number) => {
    const from = previous
    previous = y
    return { label: `${from > y ? "up" : "down"} ${from.toFixed(1)}>${y.toFixed(1)}`, y, dy: y - from }
  }
  const moves = []
  for (let i = 0; i < EVENTS; i++) moves.push(move(HOVER_FROM + i * stepY))
  for (let i = 1; i <= EVENTS; i++) moves.push(move(Math.max(HOVER_FROM, HOVER_TO - i * stepY)))
  for (const m of moves) {
    steps.push({
      label: m.label,
      category,
      input: () => renderer.dispatchMouseMove(HOVER_X, m.y, undefined, { x: 0, y: m.dy }),
      nativeInput: () => native.simulateMouseMove(HOVER_X, m.y, undefined, 0, m.dy),
    })
  }
} else {
  for (let i = 0; i < TICKS; i++) steps.push({ label: `idle ${i}`, category: none, input: null })
}
const tailSteps: Step[] = []
for (let i = 0; i < Math.round(TAIL_MS / TICK_MS); i++) tailSteps.push({ label: `tail ${i}`, category: none, input: null })

// ── Pointer and starting state ──────────────────────────────────

if (PHASE === "hover" && process.env.AFTER_SCROLL === "1") {
  renderer.dispatchMouseMove(SCROLL_AT.x, SCROLL_AT.y)
  for (const dy of [SCROLL_DELTA, -SCROLL_DELTA]) {
    for (let i = 0; i < 360; i++) {
      renderer.dispatchScrollWheel(SCROLL_AT.x, SCROLL_AT.y, 0, dy, undefined, WHEEL_PHASE)
      frameStep(TICK_MS)
    }
  }
}
if (PHASE === "scroll") {
  renderer.dispatchMouseMove(SCROLL_AT.x, SCROLL_AT.y)
  for (let i = 0; i < 3; i++) frameStep(TICK_MS)
} else if (PHASE === "hover") {
  renderer.dispatchMouseMove(HOVER_X, HOVER_FROM)
  for (let i = 0; i < 3; i++) frameStep(TICK_MS)
}
for (let i = 0; i < 60; i++) frameStep(TICK_MS)
if (scrollTop() !== 0) throw new Error(`list starts at scrollTop ${scrollTop()}`)

console.error(`mounted ${messages.length} messages in ${mountMs.toFixed(0)} ms, app ${APP}, phase ${PHASE}${RAW ? " (raw)" : ""}, pid ${process.pid}, rusage read overhead ${readOverhead} instr`)
if (HOLD_MS > 0) await new Promise((resolve) => setTimeout(resolve, HOLD_MS))

// ── RAW: loops and totals only ──────────────────────────────────

const countedPainted = () => renderer.getPaintedFrameCount()

if (RAW) {
  const perTick = process.env.LOOP_LOG === "1"
  // LOOP_LOG=1 reads the counter around each tick (a read is ~10k instructions, a crossing ~3.6M) and keeps those of the ticks
  // that cross a row, so a loop reports what the normal run reports: the median instructions of a crossing.
  let crossings: number[] = []
  const run = (list: Step[]) => {
    const paintedBefore = countedPainted()
    const before = readInstructions()
    for (const step of list) {
      const tickStart = perTick ? readInstructions() : 0
      if (step.input) step.input()
      renderer.clockAdvance(TICK_MS)
      renderer.dispatchNativeEvents()
      renderer.drawFrame()
      if (perTick && step.category({ label: step.label } as Tick) === "row crossing") crossings.push(readInstructions() - tickStart - readOverhead)
    }
    const after = readInstructions()
    return { instructions: after - before, painted: countedPainted() - paintedBefore }
  }
  const loopLog = (loop: number, result: { instructions: number; painted: number }) => {
    if (!perTick) return
    console.error(`loop ${loop}: ${(result.instructions / 1e6).toFixed(1)}M instr, ${crossings.length} crossings, median crossing ${(median(crossings) / 1e6).toFixed(3)}M`)
    crossings = []
  }
  let input = run(steps)
  loopLog(0, input)
  for (let loop = 1; loop < Number(process.env.LOOPS ?? '1'); loop++) {
    const more = run(steps)
    loopLog(loop, more)
    input = { instructions: input.instructions + more.instructions, painted: input.painted + more.painted }
  }
  const tail = run(tailSteps)
  console.log(
    `${PHASE} raw: ${steps.length} ticks, ${(input.instructions / 1e6).toFixed(1)}M instr (${(input.instructions / steps.length / 1e6).toFixed(3)}M per tick), ${input.painted} frames painted; tail ${tailSteps.length} ticks ${(tail.instructions / 1e6).toFixed(1)}M, ${tail.painted} painted`,
  )
  root.unmount()
  process.exit(0)
}

// ── Measured run ────────────────────────────────────────────────

const ticks: Tick[] = []
const half = PHASE === "idle" ? steps.length : steps.length / 2
steps.forEach((step, index) => {
  ticks.push(runTick(step))
  if (PHASE === "scroll" && index === half - 1) scrollTopAfterDown = scrollTop()
})
if (PHASE === "scroll") scrollTopAfterUp = scrollTop()
if (process.env.DUMP_TICKS) dumpTicks(process.env.DUMP_TICKS, ticks, process.env.DUMP_ALL === "1")
const tail = tailSteps.map(runTick)
const finalTailPainted = sum(tail.map(paintedOf))

// ── Report ──────────────────────────────────────────────────────

console.log(`phase ${PHASE}: ${steps.length} ticks of ${TICK_MS.toFixed(3)} ms${PHASE === "idle" ? "" : `, ${EVENTS} events per direction`}`)
if (PHASE === "scroll") {
  console.log(`scrollTop after down: ${scrollTopAfterDown} (expected ${EVENTS * SCROLL_DELTA}), after up: ${scrollTopAfterUp} (expected 0)`)
}
summarize(PHASE, ticks, SPLIT)
if (PHASE === "scroll") {
  summarize("scroll down", ticks.slice(0, half), SPLIT)
  summarize("scroll up", ticks.slice(half), SPLIT)
}
if (PHASE !== "idle") {
  const categories = [...new Set(ticks.map((t) => t.category))]
  if (categories.length > 1) for (const category of categories) summarize(`${PHASE}: ${category}`, ticks.filter((t) => t.category === category), SPLIT)
}
if (PHASE === "scroll") reportScrollPatch(ticks)
reportPatchedFrames(ticks)
summarize("tail after input", tail, SPLIT)
console.log(`\nframes painted in the tail: ${finalTailPainted}`)

if (process.env.JSON === "1") console.log(JSON.stringify({ phase: PHASE, ticks, tail }))
root.unmount()
process.exit(0)
