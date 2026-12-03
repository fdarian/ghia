// What a plain scrolling page costs per tick: a div with `overflow: auto` and a fixed height, its content in normal flow, written as a
// web page would write it (./App.tsx: feed, settings, chat). Drives the test renderer the way a display link does (one input, then
// clockAdvance + dispatchNativeEvents + drawFrame per tick; inline draws off) and counts the instructions of the process
// (ri_instructions, native threads included) and the counters of each tick, grouped by what the tick did.
//
// Run, from examples/ (its Vite config compiles the Solid files), with a release addon, one run per hold of the screen lock:
//   cd examples && lockf -k /tmp/ghia-bench-screen.lock env PAGE=feed PHASE=wheel A11Y=0 bun --bun run profile-plain-scroll
//
// Env:
//   PAGE=feed|settings|chat   the page (required)
//   PHASE=wheel               EVENTS wheel events (360, fewer when the page has less to scroll) of 30 px away from the start (down from the top;
//                             up from the bottom for chat), then as many back, one tick each. All pages
//   PHASE=stream              chat, scrolled to the bottom: each tick appends 4 characters to the text signal of the last message (TICKS=300)
//   PHASE=stream-wheel        chat, reader in the middle: each tick appends to the last message and sends one 30 px wheel (down 40 ticks,
//                             then back and forth over 80) (TICKS=300)
//   PHASE=stick-js            as stream, and `el.scrollTop = el.scrollHeight` after each append
//   PHASE=append              chat, at the bottom: each tick appends a new short message, then the same JS stick (TICKS=300)
//   A11Y=0                    required: the pretend screen reader of the test window would be measured too
//   FEED_FLAGS=divider,wrapper,tall,code,sticky   feed only, any of them:
//                             divider  a 1 px childless div between cards; wrapper  the cards sit in a content div with a background;
//                             tall     one card in 10 is 1500 px (> 2 viewports) with a background; code  every 5th card has a
//                             <pre style="overflow-x:auto"> of long lines; sticky  sticky section headers every 10 cards
//   DOCUMENT=1               the page is the document's: its content is a child of <body> with no scroller, and `<html>` scrolls
//   CHAT_MESSAGES=50          messages of the chat page
//   EVENTS, TICKS             override the counts above
//   OUT=file                  also writes the numbers of the run as JSON
//   DUMP_TICKS=file           the scrollPatch counters of each tick as JSON lines (DUMP_ALL=1: every counter and the stages' instructions)
//   VERBOSE=1                 also the full per-category report of examples/solid/profile-kit.ts
//   SETTLE_LAX=1              the settle no longer stops the run when the window keeps painting
//
// Tick categories: `commit` (a mutation batch was applied: the page changed), `entered` (no commit, but a card or row was built:
// `NotRelocatable.entered` held, or elements or scrollPatch rows were built), `pure` (the rest: a wheel that only moved what was drawn).
import { writeFileSync } from "node:fs"
import { createTestRoot } from "@ghia/solid/testing"
import { App, FEED_FLAGS, WINDOW, type FeedFlag, type PageHandle } from "./App"
import {
  M,
  createTickRunner,
  dumpTicks,
  mean,
  median,
  percentile,
  reportPatchedFrames,
  reportScrollPatch,
  snapshotCounters,
  sum,
  summarize,
  sumByPrefix,
  tickTotal,
  totalOf,
  type Step,
  type Tick,
} from "../profile-kit"

const PAGES = ["feed", "settings", "chat"] as const
type Page = (typeof PAGES)[number]
const CHAT_PHASES = ["stream", "stream-wheel", "stick-js", "append"]

const PAGE = process.env.PAGE as Page | undefined
if (!PAGE || !PAGES.includes(PAGE)) throw new Error(`PAGE must be one of ${PAGES.join(", ")}, got ${PAGE}`)
const PHASE = process.env.PHASE ?? "wheel"
if (PHASE !== "wheel" && !CHAT_PHASES.includes(PHASE)) throw new Error(`PHASE must be wheel, ${CHAT_PHASES.join(", ")}, got ${PHASE}`)
if (PHASE !== "wheel" && PAGE !== "chat") throw new Error(`PHASE=${PHASE} is for PAGE=chat`)
if (process.env.A11Y !== "0") throw new Error("A11Y=0 is required")
const flagNames = (process.env.FEED_FLAGS ?? "").split(",").filter((name) => name !== "")
const feedFlags = new Set<FeedFlag>(
  flagNames.map((name) => {
    const flag = FEED_FLAGS.find((known) => known === name)
    if (!flag) throw new Error(`FEED_FLAGS: unknown flag ${name}, known: ${FEED_FLAGS.join(", ")}`)
    return flag
  }),
)
if (feedFlags.size > 0 && PAGE !== "feed") throw new Error("FEED_FLAGS is for PAGE=feed")
const DOCUMENT = process.env.DOCUMENT === "1"
const CHAT_MESSAGES = Number(process.env.CHAT_MESSAGES ?? "50")
const TICKS = Number(process.env.TICKS ?? "300")
const TICK_MS = 1000 / 120
const WHEEL_AT = { x: WINDOW.width / 2, y: WINDOW.height / 2 }
const WHEEL_DELTA = 30
const WHEEL_PHASE = "moved"

const root = createTestRoot({ ...WINDOW, appearance: "light" })
const renderer = root.renderer
renderer.setA11yActive(false)
let handleOf: (() => PageHandle) | undefined
root.render(() => <App page={PAGE} feedFlags={feedFlags} document={DOCUMENT} chatMessages={CHAT_MESSAGES} onReady={(handle) => (handleOf = handle)} />)
renderer.clockPause()
renderer.setInlineDraws(false)
const runner = createTickRunner(renderer, { tickMs: TICK_MS, advanceExecutor: process.env.EXECUTOR_CLOCK === "1", split: false, raw: false })
runner.settle(process.env.SETTLE_LAX === "1")

if (!handleOf) throw new Error("the page did not call onReady")
const page = handleOf()
const scrollerElement = DOCUMENT ? undefined : renderer.findByTestId("scroller")
if (!DOCUMENT && !scrollerElement) throw new Error("no element with testId scroller")
const scrollerId = DOCUMENT ? page.scroller.nativeId : (scrollerElement as NonNullable<typeof scrollerElement>).id
/** [scrollLeft, scrollTop, scrollWidth, scrollHeight, clientWidth, clientHeight] */
const metrics = () => {
  const read = renderer.getScrollMetrics(scrollerId)
  if (!read) throw new Error("the scroller has no scroll metrics")
  return read
}
const scrollTop = () => metrics()[1] as number
const maxScroll = () => (metrics()[3] as number) - (metrics()[5] as number)

// Counters this script reports, checked once so a renamed or removed one stops the run instead of reading as zero.
const REQUIRED_COUNTERS = [
  "patch.scrollPatch.frames",
  "patch.scrollPatch.eligible",
  "patch.scrollPatch.patched",
  "patch.scrollPatch.rowsBuilt",
  "patch.scrollPatch.runsRebuilt",
  "patch.scrollPatch.runsUncovered",
  "patch.scrollPatch.runsApart",
  "patch.patchedFrames",
  "patch.relayoutPatches",
  "build.elementsBuilt",
  "retained.relocations",
  "retained.lazyBuilds",
  "layoutPasses",
]
{
  const present = snapshotCounters(renderer)
  const missing = REQUIRED_COUNTERS.filter((name) => !(name in present))
  if (missing.length > 0) throw new Error(`counters that do not exist: ${missing.join(", ")}`)
}

function scrollTo(top: number) {
  renderer.scrollTo(scrollerId, 0, top)
  for (let i = 0; i < 60; i++) runner.frameStep(TICK_MS)
}

// ── Steps ───────────────────────────────────────────────────────

const enteredHeld = (tick: Tick) => Object.keys(tick.counters).some((key) => key.startsWith("patch.scrollPatch.held.NotRelocatable.entered") && (tick.counters[key] ?? 0) > 0)
const category = (tick: Tick) => {
  if (tick.batchCalls > 0) return "commit"
  if (enteredHeld(tick) || (tick.counters["build.elementsBuilt"] ?? 0) > 0 || (tick.counters["patch.scrollPatch.rowsBuilt"] ?? 0) > 0) return "entered"
  return "pure"
}

const STREAM_TEXT = "lorem ipsum dolor sit amet "
const chunk = (index: number) => Array.from({ length: 4 }, (_, offset) => STREAM_TEXT.charAt((index * 4 + offset) % STREAM_TEXT.length)).join("")
const SHORT_MESSAGES = ["ok", "sounds good", "on my way, back in ten minutes", "thanks", "can you send the file again?", "done"]
const wheel = (dy: number) => () => renderer.dispatchScrollWheel(WHEEL_AT.x, WHEEL_AT.y, 0, dy, undefined, WHEEL_PHASE)
const stick = () => {
  page.scroller.scrollTop = page.scroller.scrollHeight
}

// The Solid root's own flushSync, as layout-scale/profile.tsx commits. The test root's `flushSync` also calls `renderer.flush()`
// (flush_for(Dirty::Layout)), which notifies the view and turns every commit into a PendingView whole frame: an artefact a live
// window, whose commits come from a mailbox turn, does not have.
const commit = (fn: () => void) => root.root.flushSync(fn)

const steps: Step[] = []
let startTop = 0
let eventsPerDirection = 0
if (PHASE === "wheel") {
  const fromBottom = PAGE === "chat"
  if (fromBottom) scrollTo(maxScroll())
  startTop = scrollTop()
  eventsPerDirection = Math.min(Number(process.env.EVENTS ?? "360"), Math.floor(maxScroll() / WHEEL_DELTA))
  const away = fromBottom ? -WHEEL_DELTA : WHEEL_DELTA
  for (let i = 0; i < eventsPerDirection; i++) steps.push({ label: `away ${i}`, category, input: wheel(away) })
  for (let i = 0; i < eventsPerDirection; i++) steps.push({ label: `back ${i}`, category, input: wheel(-away) })
} else if (PHASE === "stream" || PHASE === "stick-js") {
  scrollTo(maxScroll())
  startTop = scrollTop()
  for (let i = 0; i < TICKS; i++) {
    steps.push({
      label: `${PHASE} ${i}`,
      category,
      input: () => {
        commit(() => page.appendToLast(chunk(i)))
        if (PHASE === "stick-js") stick()
      },
    })
  }
} else if (PHASE === "stream-wheel") {
  scrollTo(Math.floor(maxScroll() / 2))
  startTop = scrollTop()
  for (let i = 0; i < TICKS; i++) {
    const direction = i < 40 ? 1 : Math.floor((i - 40) / 80) % 2 === 0 ? -1 : 1
    steps.push({
      label: `stream-wheel ${i}`,
      category,
      input: () => {
        commit(() => page.appendToLast(chunk(i)))
        renderer.dispatchScrollWheel(WHEEL_AT.x, WHEEL_AT.y, 0, direction * WHEEL_DELTA, undefined, WHEEL_PHASE)
      },
    })
  }
} else {
  scrollTo(maxScroll())
  startTop = scrollTop()
  for (let i = 0; i < TICKS; i++) {
    steps.push({
      label: `append ${i}`,
      category,
      input: () => {
        commit(() => page.appendMessage(SHORT_MESSAGES[i % SHORT_MESSAGES.length] as string))
        stick()
      },
    })
  }
}

renderer.dispatchMouseMove(WHEEL_AT.x, WHEEL_AT.y)
for (let i = 0; i < 3; i++) runner.frameStep(TICK_MS)
for (let i = 0; i < 60; i++) runner.frameStep(TICK_MS)
if (scrollTop() !== startTop) throw new Error(`the scroller moved from ${startTop} to ${scrollTop()} before the run`)
const scrollHeightStart = metrics()[3] as number
console.error(`page ${PAGE}, phase ${PHASE}, scrollHeight ${scrollHeightStart}, start scrollTop ${startTop}, ${steps.length} ticks, pid ${process.pid}`)

// ── Measured run ────────────────────────────────────────────────

const ticks: Tick[] = []
let scrollTopMiddle = 0
steps.forEach((step, index) => {
  ticks.push(runner.runTick(step))
  if (PHASE === "wheel" && index === eventsPerDirection - 1) scrollTopMiddle = scrollTop()
})
const scrollTopEnd = scrollTop()
const scrollHeightEnd = metrics()[3] as number
if (process.env.DUMP_TICKS) dumpTicks(process.env.DUMP_TICKS, ticks, process.env.DUMP_ALL === "1")

// ── Report ──────────────────────────────────────────────────────

function describe(list: Tick[]) {
  const instructions = list.map(tickTotal)
  return {
    ticks: list.length,
    instructions: {
      mean: mean(instructions),
      median: median(instructions),
      p95: percentile(instructions, 0.95),
      max: instructions.length === 0 ? 0 : Math.max(...instructions),
    },
    scrollPatch: {
      frames: totalOf(list, "patch.scrollPatch.frames"),
      eligible: totalOf(list, "patch.scrollPatch.eligible"),
      patched: totalOf(list, "patch.scrollPatch.patched"),
      rowsBuilt: totalOf(list, "patch.scrollPatch.rowsBuilt"),
      runsRebuilt: totalOf(list, "patch.scrollPatch.runsRebuilt"),
      runsUncovered: totalOf(list, "patch.scrollPatch.runsUncovered"),
      runsApart: totalOf(list, "patch.scrollPatch.runsApart"),
      applyDeclines: sumByPrefix(list, "patch.scrollPatch.applyDeclines."),
      reasons: sumByPrefix(list, "patch.scrollPatch.reasons."),
      held: sumByPrefix(list, "patch.scrollPatch.held."),
    },
    patch: {
      patchedFrames: totalOf(list, "patch.patchedFrames"),
      relayoutPatches: totalOf(list, "patch.relayoutPatches"),
      unpatchable: sumByPrefix(list, "patch.unpatchable."),
      declines: sumByPrefix(list, "patch.declines."),
    },
    build: { elementsBuilt: totalOf(list, "build.elementsBuilt") },
    retained: {
      relocations: totalOf(list, "retained.relocations"),
      lazyBuilds: totalOf(list, "retained.lazyBuilds"),
      relocationMisses: sumByPrefix(list, "retained.relocationMisses."),
    },
    layoutPasses: totalOf(list, "layoutPasses"),
  }
}
type Described = ReturnType<typeof describe>

const names = ["commit", "entered", "pure"]
const groups: Record<string, Described> = { all: describe(ticks) }
for (const name of names) groups[name] = describe(ticks.filter((tick) => tick.category === name))
const columns = ["all", ...names]

const flagsLabel = [...feedFlags].join(",")
console.log(`\n== page ${PAGE}${PAGE === "feed" ? ` flags [${flagsLabel}]` : ""}${PAGE === "chat" ? ` messages ${CHAT_MESSAGES}` : ""} phase ${PHASE}: ${ticks.length} ticks`)
console.log(`scrollHeight ${scrollHeightStart}${scrollHeightEnd === scrollHeightStart ? "" : ` -> ${scrollHeightEnd}`}, scrollTop ${startTop}${PHASE === "wheel" ? ` -> ${scrollTopMiddle} -> ${scrollTopEnd}` : ` -> ${scrollTopEnd}`}${PHASE === "wheel" ? `, ${eventsPerDirection} events per direction` : ""}`)
const rows: Array<[string, (group: Described) => string]> = [
  ["ticks", (g) => String(g.ticks)],
  ["instr mean (M)", (g) => M(g.instructions.mean)],
  ["instr median (M)", (g) => M(g.instructions.median)],
  ["instr p95 (M)", (g) => M(g.instructions.p95)],
  ["instr max (M)", (g) => M(g.instructions.max)],
  ["scrollPatch frames", (g) => String(g.scrollPatch.frames)],
  ["scrollPatch eligible", (g) => String(g.scrollPatch.eligible)],
  ["scrollPatch patched", (g) => String(g.scrollPatch.patched)],
  ["scrollPatch rowsBuilt", (g) => String(g.scrollPatch.rowsBuilt)],
  ["scrollPatch runsRebuilt", (g) => String(g.scrollPatch.runsRebuilt)],
  ["  of them uncovered", (g) => String(g.scrollPatch.runsUncovered)],
  ["scrollPatch runsApart", (g) => String(g.scrollPatch.runsApart)],
  ["patch patchedFrames", (g) => String(g.patch.patchedFrames)],
  ["patch relayoutPatches", (g) => String(g.patch.relayoutPatches)],
  ["build elementsBuilt", (g) => String(g.build.elementsBuilt)],
  ["retained relocations", (g) => String(g.retained.relocations)],
  ["retained lazyBuilds", (g) => String(g.retained.lazyBuilds)],
  ["layoutPasses", (g) => String(g.layoutPasses)],
]
console.log(`${"".padEnd(24)}${columns.map((name) => name.padStart(10)).join("")}`)
for (const row of rows) console.log(`${row[0].padEnd(24)}${columns.map((name) => row[1](groups[name] as Described).padStart(10)).join("")}`)
const maps: Array<[string, (group: Described) => Record<string, number>]> = [
  ["scrollPatch reasons (first)", (g) => g.scrollPatch.reasons],
  ["scrollPatch held (all)", (g) => g.scrollPatch.held],
  ["scrollPatch applyDeclines", (g) => g.scrollPatch.applyDeclines],
  ["patch unpatchable", (g) => g.patch.unpatchable],
  ["patch declines", (g) => g.patch.declines],
  ["retained relocationMisses", (g) => g.retained.relocationMisses],
]
for (const map of maps) {
  for (const name of columns) {
    const value = map[1](groups[name] as Described)
    if (Object.keys(value).length > 0) console.log(`${map[0]} [${name}]: ${JSON.stringify(value)}`)
  }
}
const all = groups["all"] as Described
console.log(`patched ${all.scrollPatch.patched} of ${ticks.length} ticks (${((100 * all.scrollPatch.patched) / Math.max(ticks.length, 1)).toFixed(1)}%), eligible ${all.scrollPatch.eligible}, total ${M(sum(ticks.map(tickTotal)), 1)}M instr`)

if (process.env.VERBOSE === "1") {
  summarize(`${PAGE} ${PHASE}`, ticks, false)
  for (const name of names) summarize(`${PHASE}: ${name}`, ticks.filter((tick) => tick.category === name), false)
  reportScrollPatch(ticks)
  reportPatchedFrames(ticks)
}

if (process.env.OUT) {
  writeFileSync(
    process.env.OUT,
    JSON.stringify(
      {
        page: PAGE,
        phase: PHASE,
        feedFlags: [...feedFlags],
        chatMessages: PAGE === "chat" ? CHAT_MESSAGES : undefined,
        scrollHeightStart,
        scrollHeightEnd,
        startScrollTop: startTop,
        endScrollTop: scrollTopEnd,
        groups,
        tickInstructions: ticks.map((tick) => ({ label: tick.label, category: tick.category, instructions: tickTotal(tick) })),
      },
      null,
      2,
    ),
  )
}
root.unmount()
process.exit(0)
