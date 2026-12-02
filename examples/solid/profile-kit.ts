// Shared by the scroll profiles of examples/solid (mailbox-scroll-hover, plain-scroll): the instruction counter, the counter
// snapshots, one tick of the display link (input, clock, draw) with its measurements, and the report of a list of ticks.
import { dlopen, ptr } from "bun:ffi"
import { writeFileSync } from "node:fs"
import type { createTestRoot } from "@ghia/solid/testing"

export type TestRenderer = ReturnType<typeof createTestRoot>["renderer"]
export type Numbers = Record<string, number>

// <sys/resource.h>: offsetof(struct rusage_info_v4, ri_instructions) = 248, sizeof = 296.
const RUSAGE_INFO_V4 = 4
const RI_INSTRUCTIONS = 248
const libSystem = dlopen("/usr/lib/libSystem.B.dylib", {
  proc_pid_rusage: { args: ["i32", "i32", "ptr"], returns: "i32" },
})
const rusageBuffer = new BigUint64Array(296 / 8)
const rusageView = new DataView(rusageBuffer.buffer)
const rusageAddress = ptr(rusageBuffer)
export function readInstructions(): number {
  const status = libSystem.symbols.proc_pid_rusage(process.pid, RUSAGE_INFO_V4, rusageAddress)
  if (status !== 0) throw new Error(`proc_pid_rusage failed: ${status}`)
  return Number(rusageView.getBigUint64(RI_INSTRUCTIONS, true))
}

export const median = (values: number[]) => {
  if (values.length === 0) return 0
  const sorted = [...values].sort((a, b) => a - b)
  const middle = sorted.length >> 1
  return sorted.length % 2 ? sorted[middle]! : (sorted[middle - 1]! + sorted[middle]!) / 2
}
export const sum = (values: number[]) => values.reduce((a, b) => a + b, 0)
export const mean = (values: number[]) => (values.length ? sum(values) / values.length : 0)
export const percentile = (values: number[], fraction: number) =>
  values.length === 0 ? 0 : [...values].sort((a, b) => a - b)[Math.min(values.length - 1, Math.floor(values.length * fraction))]!

// Two reads in a row measure what a stage's own pair of reads adds to it.
export const readOverhead = (() => {
  const deltas: number[] = []
  for (let i = 0; i < 200; i++) {
    const a = readInstructions()
    const b = readInstructions()
    deltas.push(b - a)
  }
  return median(deltas)
})()

function flatten(prefix: string, value: unknown, out: Numbers) {
  if (typeof value === "number") out[prefix] = value
  else if (typeof value === "string" && value !== "") {
    let parsed: unknown
    try {
      parsed = JSON.parse(value)
    } catch {
      return
    }
    if (parsed && typeof parsed === "object") {
      for (const [key, inner] of Object.entries(parsed)) flatten(`${prefix}.${key}`, inner, out)
    } else if (typeof parsed === "number") out[prefix] = parsed
  } else if (value && typeof value === "object") {
    for (const [key, inner] of Object.entries(value)) flatten(`${prefix}.${key}`, inner, out)
  }
}

/** Every counter group of the test renderer as flat `group.name` numbers; JSON-valued counters (reasons) flatten to `group.name.reason`. */
export function snapshotCounters(renderer: TestRenderer): Numbers {
  const out: Numbers = {}
  flatten("build", renderer.getBuildCounters(), out)
  flatten("retained", renderer.getRetainedCounters(), out)
  flatten("frameWork", renderer.getFrameWorkCounters(), out)
  flatten("layout", renderer.getLayoutCounters(), out)
  flatten("patch", renderer.getPatchCounters(), out)
  out["layoutPasses"] = renderer.getLayoutPassCount()
  return out
}

export function diffCounters(before: Numbers, after: Numbers): Numbers {
  const delta: Numbers = {}
  for (const key of new Set([...Object.keys(before), ...Object.keys(after)])) {
    const change = (after[key] ?? 0) - (before[key] ?? 0)
    if (change !== 0) delta[key] = change
  }
  return delta
}

export interface Tick {
  label: string
  category: string
  inputInstr: number
  /** SPLIT=1 only: the native simulate call, of which the rest of `inputInstr` is the JS dispatch. */
  nativeInstr: number
  clockInstr: number
  drawInstr: number
  paintedInput: number
  paintedClock: number
  paintedDraw: number
  passesInput: number
  passesClock: number
  passesDraw: number
  counters: Numbers
  emitted: Numbers
  batchCalls: number
  batchBytes: number
}

export interface Step {
  label: string
  category: (tick: Tick) => string
  input: (() => void) | null
  /** Replaces the whole input stage (SPLIT=1 times the native call apart). */
  nativeInput?: () => void
}

export const tickTotal = (tick: Tick) => tick.inputInstr + tick.clockInstr + tick.drawInstr
export const paintedOf = (tick: Tick) => tick.paintedInput + tick.paintedClock + tick.paintedDraw

type TickRunnerOptions = {
  tickMs: number
  /** Moves the executor's clock (timers of the page) with each tick; the test clock alone does not. */
  advanceExecutor: boolean
  split: boolean
  /** No counting wrappers on events and batches: the loops only. */
  raw: boolean
}

/** Wraps the renderer's event drain and batch apply to count them, so build the runner right after `root.render` and before the settle. */
export function createTickRunner(renderer: TestRenderer, options: TickRunnerOptions) {
  const emitted = new Map<string, number>()
  const batches = { calls: 0, bytes: 0 }
  if (!options.raw) {
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    const native = (renderer as any).native as { drainEvents(): Array<{ eventType: string }> }
    const drain = native.drainEvents.bind(native)
    native.drainEvents = () => {
      const events = drain()
      for (const event of events) emitted.set(event.eventType, (emitted.get(event.eventType) ?? 0) + 1)
      return events
    }
    const target = renderer as unknown as { applyBatch: (bytes: Uint8Array) => number[] }
    const apply = target.applyBatch
    target.applyBatch = (bytes) => {
      batches.calls++
      batches.bytes += bytes.length
      return apply(bytes)
    }
  }

  const advanceExecutor = (ms: number) => {
    if (options.advanceExecutor) renderer.advanceTime(ms)
  }

  function frameStep(ms: number) {
    renderer.clockAdvance(ms)
    advanceExecutor(ms)
    renderer.dispatchNativeEvents()
    renderer.drawFrame()
  }

  /** A few frames, the clock advanced past startup work (timers, animations, scrollbar fades), then frames until nothing paints for a second of ticks. */
  function settle(lax: boolean) {
    for (let i = 0; i < 5; i++) frameStep(options.tickMs)
    renderer.clockAdvance(3000)
    renderer.dispatchNativeEvents()
    for (let i = 0; i < 5; i++) frameStep(options.tickMs)
    let quiet = 0
    for (let i = 0; i < 600 && quiet < 120; i++) {
      const before = renderer.getPaintedFrameCount()
      frameStep(options.tickMs)
      quiet = renderer.getPaintedFrameCount() === before ? quiet + 1 : 0
    }
    if (quiet < 120 && !lax) throw new Error("the window still paints after 600 ticks of settling")
  }

  function runTick(step: Step): Tick {
    const tick: Tick = {
      label: step.label,
      category: "",
      inputInstr: 0,
      nativeInstr: 0,
      clockInstr: 0,
      drawInstr: 0,
      paintedInput: 0,
      paintedClock: 0,
      paintedDraw: 0,
      passesInput: 0,
      passesClock: 0,
      passesDraw: 0,
      counters: {},
      emitted: {},
      batchCalls: 0,
      batchBytes: 0,
    }
    const paintedBefore = renderer.getPaintedFrameCount()
    const passesBefore = renderer.getLayoutPassCount()
    const countersBefore = snapshotCounters(renderer)
    emitted.clear()
    batches.calls = 0
    batches.bytes = 0

    if (step.input) {
      if (options.split && step.nativeInput) {
        const a = readInstructions()
        step.nativeInput()
        const b = readInstructions()
        renderer.dispatchNativeEvents()
        const c = readInstructions()
        tick.nativeInstr = b - a - readOverhead
        tick.inputInstr = c - a - 2 * readOverhead
      } else {
        const a = readInstructions()
        step.input()
        const b = readInstructions()
        tick.inputInstr = b - a - readOverhead
      }
    }
    const paintedInput = renderer.getPaintedFrameCount()
    const passesInput = renderer.getLayoutPassCount()

    const c0 = readInstructions()
    renderer.clockAdvance(options.tickMs)
    advanceExecutor(options.tickMs)
    renderer.dispatchNativeEvents()
    const c1 = readInstructions()
    tick.clockInstr = c1 - c0 - readOverhead
    const paintedClock = renderer.getPaintedFrameCount()
    const passesClock = renderer.getLayoutPassCount()

    const d0 = readInstructions()
    renderer.drawFrame()
    const d1 = readInstructions()
    tick.drawInstr = d1 - d0 - readOverhead

    tick.paintedInput = paintedInput - paintedBefore
    tick.paintedClock = paintedClock - paintedInput
    tick.paintedDraw = renderer.getPaintedFrameCount() - paintedClock
    tick.passesInput = passesInput - passesBefore
    tick.passesClock = passesClock - passesInput
    tick.passesDraw = renderer.getLayoutPassCount() - passesClock
    tick.counters = diffCounters(countersBefore, snapshotCounters(renderer))
    tick.emitted = Object.fromEntries(emitted)
    tick.batchCalls = batches.calls
    tick.batchBytes = batches.bytes
    tick.category = step.category(tick)
    return tick
  }

  return { frameStep, settle, runTick }
}

/** The scrollPatch counters of each tick as JSON lines (`all`: every counter, and the instructions of each stage). */
export function dumpTicks(path: string, ticks: Tick[], all: boolean) {
  writeFileSync(
    path,
    ticks
      .map((tick) =>
        JSON.stringify({
          ...Object.fromEntries(Object.entries(tick.counters).filter(([key]) => all || key.startsWith("patch.scrollPatch"))),
          ...(all ? { inputInstr: tick.inputInstr, clockInstr: tick.clockInstr, drawInstr: tick.drawInstr, batchCalls: tick.batchCalls, batchBytes: tick.batchBytes } : {}),
        }),
      )
      .join("\n"),
  )
}

export const M = (value: number, digits = 3) => (value / 1e6).toFixed(digits)
const pad = (text: string, width: number) => text.padEnd(width)
const num = (value: number) => (Number.isInteger(value) ? String(value) : value.toFixed(2))

export function summarize(name: string, list: Tick[], split: boolean) {
  if (list.length === 0) return
  const totals = list.map(tickTotal)
  console.log(`\n[${name}] ${list.length} ticks`)
  console.log(
    `  instructions: total ${M(sum(totals), 1)}M  per tick mean ${M(mean(totals))}M  median ${M(median(totals))}M  p95 ${M(percentile(totals, 0.95))}M`,
  )
  const stage = (label: string, pick: (tick: Tick) => number) =>
    `${label} ${M(mean(list.map(pick)))}M (median ${M(median(list.map(pick)))}M)`
  console.log(`  split per tick: ${stage("input", (t) => t.inputInstr)}  ${stage("clock+dispatch", (t) => t.clockInstr)}  ${stage("drawFrame", (t) => t.drawInstr)}`)
  if (split && list[0]!.nativeInstr > 0) {
    console.log(`  input stage: ${stage("native simulate", (t) => t.nativeInstr)}  ${stage("JS dispatch+Solid", (t) => t.inputInstr - t.nativeInstr)}`)
  }
  const painted = list.map(paintedOf)
  const histogram = new Map<number, number>()
  for (const count of painted) histogram.set(count, (histogram.get(count) ?? 0) + 1)
  console.log(
    `  frames painted: ${sum(painted)} (${(sum(painted) / list.length).toFixed(3)} per tick; in input ${sum(list.map((t) => t.paintedInput))}, in clock ${sum(list.map((t) => t.paintedClock))}, in drawFrame ${sum(list.map((t) => t.paintedDraw))})  ticks by frames painted: ${[...histogram].sort((a, b) => a[0] - b[0]).map(([n, c]) => `${n}:${c}`).join(" ")}`,
  )
  console.log(
    `  layout-only passes: ${sum(list.map((t) => t.passesInput + t.passesClock + t.passesDraw))} (${(sum(list.map((t) => t.passesInput + t.passesClock + t.passesDraw)) / list.length).toFixed(3)} per tick; in input ${sum(list.map((t) => t.passesInput))}, in clock ${sum(list.map((t) => t.passesClock))}, in drawFrame ${sum(list.map((t) => t.passesDraw))})`,
  )
  const types = new Set<string>()
  for (const tick of list) for (const type of Object.keys(tick.emitted)) types.add(type)
  const emittedLine = [...types].sort().map((type) => `${type} ${(sum(list.map((t) => t.emitted[type] ?? 0)) / list.length).toFixed(3)}`)
  console.log(`  native->JS events per tick: ${emittedLine.join("  ") || "none"}  (total ${sum(list.map((t) => sum(Object.values(t.emitted))))}; visibleRange total ${sum(list.map((t) => t.emitted["visibleRange"] ?? 0))})`)
  console.log(`  applyBatch per tick: ${(sum(list.map((t) => t.batchCalls)) / list.length).toFixed(3)} calls, ${(sum(list.map((t) => t.batchBytes)) / list.length).toFixed(0)} bytes`)
  const counterNames = new Set<string>()
  for (const tick of list) for (const key of Object.keys(tick.counters)) counterNames.add(key)
  if (counterNames.size === 0) console.log("  counters: no change on any tick")
  else {
    const retainKeys = [...counterNames].filter((key) => /retain/i.test(key)).sort()
    console.log("  retain reasons and retained counters per tick (mean / median / min..max):")
    if (retainKeys.length === 0) console.log("    none changed")
    for (const key of retainKeys) {
      const values = list.map((t) => t.counters[key] ?? 0)
      console.log(`    ${pad(key, 44)} ${num(mean(values)).padStart(10)} ${num(median(values)).padStart(8)}  ${Math.min(...values)}..${Math.max(...values)}`)
    }
    console.log("  all counter deltas per tick (mean / median / min..max), nonzero only:")
    for (const key of [...counterNames].sort()) {
      const values = list.map((t) => t.counters[key] ?? 0)
      console.log(`    ${pad(key, 44)} ${num(mean(values)).padStart(10)} ${num(median(values)).padStart(8)}  ${Math.min(...values)}..${Math.max(...values)}`)
    }
  }
}

export const totalOf = (ticks: Tick[], key: string) => sum(ticks.map((t) => t.counters[key] ?? 0))

/** The sums of the counters under `prefix`, by the rest of the name. */
export function sumByPrefix(ticks: Tick[], prefix: string): Record<string, number> {
  const keys = new Set(ticks.flatMap((t) => Object.keys(t.counters)))
  return Object.fromEntries([...keys].filter((key) => key.startsWith(prefix)).map((key) => [key.slice(prefix.length), totalOf(ticks, key)]))
}

/** The scrollPatch lines of the report: reasons, holds, membership translates, declines. */
export function reportScrollPatch(ticks: Tick[]) {
  const frames = totalOf(ticks, "patch.scrollPatch.frames")
  const eligible = totalOf(ticks, "patch.scrollPatch.eligible")
  const reasons = sumByPrefix(ticks, "patch.scrollPatch.reasons.")
  const held = sumByPrefix(ticks, "patch.scrollPatch.held.")
  console.log(`scrollPatch held (every reason that held, first or not): ${JSON.stringify(held)}`)
  console.log(
    `\nscrollPatch: ${frames} classified of ${ticks.length} ticks, eligible ${eligible} (${((100 * eligible) / Math.max(frames, 1)).toFixed(1)}%), mispredicted ${totalOf(ticks, "patch.scrollPatch.mispredicted")}, hover-only ${totalOf(ticks, "patch.scrollPatch.hoverOnly")} (eligible with the pointer elsewhere ${(((eligible + totalOf(ticks, "patch.scrollPatch.hoverOnly")) * 100) / Math.max(frames, 1)).toFixed(1)}%), reasons ${JSON.stringify(reasons)}`,
  )
  const patchedTicks = ticks.filter((t) => (t.counters["patch.scrollPatch.patched"] ?? 0) > 0)
  const wholeTicks = ticks.filter((t) => (t.counters["patch.scrollPatch.patched"] ?? 0) === 0)
  const declines = sumByPrefix(ticks, "patch.scrollPatch.applyDeclines.")
  const membershipTicks = ticks.filter((t) => (t.counters["patch.scrollPatch.membershipFrames"] ?? 0) > 0)
  console.log(
    `scrollPatch membership translates ${membershipTicks.length} of ${ticks.length} ticks (rows built ${totalOf(ticks, "patch.scrollPatch.rowsBuilt")}, rows removed ${totalOf(ticks, "patch.scrollPatch.rowsRemoved")}), median ${M(median(membershipTicks.map(tickTotal)))}M, the other patched ticks ${M(mean(patchedTicks.filter((t) => !membershipTicks.includes(t)).map(tickTotal)))}M`,
  )
  console.log(
    `scrollPatch patched ${patchedTicks.length} of ${ticks.length} ticks, applyDeclines ${JSON.stringify(declines)}; instructions per tick: mean ${M(mean(ticks.map(tickTotal)))}M, patched ticks ${M(mean(patchedTicks.map(tickTotal)))}M, other ticks ${M(mean(wholeTicks.map(tickTotal)))}M`,
  )
}

export function reportPatchedFrames(ticks: Tick[]) {
  const patched = ticks.filter((t) => (t.counters["patch.patchedFrames"] ?? 0) > 0)
  const rest = ticks.filter((t) => (t.counters["patch.patchedFrames"] ?? 0) === 0)
  console.log(
    `patchedFrames ${patched.length} of ${ticks.length} ticks: ${M(mean(patched.map(tickTotal)))}M per patched tick (drawFrame ${M(mean(patched.map((t) => t.drawInstr)))}M), other ticks ${M(mean(rest.map(tickTotal)))}M, total ${M(sum(ticks.map(tickTotal)), 2)}M; sceneRebuilds ${totalOf(ticks, "patch.sceneRebuilds")} inPlacePrimitives ${totalOf(ticks, "patch.inPlacePrimitives")}`,
  )
}
