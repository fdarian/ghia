/**
 * Hover and wheel over a data table the way a web app writes it (shadcn's Table: Tailwind preflight, `<table class="w-full">`,
 * `thead` + `tbody`, rows `border-b transition-colors hover:bg-muted/50`) inside a fixed-height `overflow: auto` div: how the
 * frames are drawn (patched, translated, whole), what the exclusions and declines say, and the instructions of each step, as the
 * process's `ri_instructions` read around the input (the simulated event, which can draw a pointer frame itself) and the frame of a
 * display-link tick.
 *
 *   bun profile-table-hover.tsx            # ROWS=200 REPS=5 VARIANT=A,B,C
 *
 * Variants: `A` border-collapse: collapse + transition-colors, `B` collapse, no transition, `C` border-collapse: separate, no
 * transition. Steps, each from a fresh page: `enter` (the pointer enters a row), `run tick` (the ticks of its colour run, A only),
 * `wheel` (a wheel step on the scroller, nothing running), `crossings` (24 row crossings with two ticks between, as
 * profile-list-hover's sweep, without wheel steps; `crossing` is the move itself, and the sequence's total is printed per rep).
 * `LOOP=n` runs n wheel steps and nothing else, to `sample` the process. `NATIVE_COUNTS=1` prints the retained, patch and scroll counters of each phase (first decline reasons, exclusions).
 */

import { dlopen, ptr } from 'bun:ffi'
import React from 'react'
import { getComputedStyle } from '@ghia/native/host'
import { createTestRoot } from '@ghia/react/testing'

const ROWS = Number(process.env.ROWS ?? '200')
const REPS = Number(process.env.REPS ?? '5')
const VARIANTS = (process.env.VARIANT ?? 'A,B,C').split(',')
const COUNTS = process.env.NATIVE_COUNTS === '1'
const VSYNC = 16
const WIDTH = 720
const VIEWPORT = 400
const COLUMNS = 5

// <sys/resource.h>: offsetof(struct rusage_info_v4, ri_instructions) = 248, sizeof = 296.
const libSystem = dlopen('/usr/lib/libSystem.B.dylib', { proc_pid_rusage: { args: ['i32', 'i32', 'ptr'], returns: 'i32' } })
const rusageBuffer = new BigUint64Array(296 / 8)
const rusageView = new DataView(rusageBuffer.buffer)
const rusageAddress = ptr(rusageBuffer)
function instructions(): number {
  const status = libSystem.symbols.proc_pid_rusage(process.pid, 4, rusageAddress)
  if (status !== 0) throw new Error(`proc_pid_rusage failed: ${status}`)
  return Number(rusageView.getBigUint64(248, true))
}
const mean = (values: number[]) => values.reduce((a, b) => a + b, 0) / values.length

const TRANSITION_COLORS =
  'color, background-color, border-color, outline-color, text-decoration-color, fill, stroke, --tw-gradient-from, --tw-gradient-via, --tw-gradient-to'

// Tailwind v4's preflight (the parts that reach a table) and the utilities shadcn's Table names, as Tailwind emits them.
function sheet(variant: string): string {
  return `
  :root { --default-transition-duration: 150ms; --default-transition-timing-function: cubic-bezier(0.4, 0, 0.2, 1); --muted: #f4f4f5; --muted-foreground: #71717a; --border: #e4e4e7 }
  *, ::before, ::after { box-sizing: border-box; margin: 0; padding: 0; border: 0 solid var(--border) }
  html, :host { line-height: 1.5; font-family: ui-sans-serif, system-ui, sans-serif }
  table { text-indent: 0; border-color: inherit; border-collapse: ${variant === 'C' ? 'separate' : 'collapse'}; border-spacing: 0 }
  .relative { position: relative }
  .w-full { width: 100% }
  .overflow-auto { overflow: auto }
  .caption-bottom { caption-side: bottom }
  .text-sm { font-size: 14px; line-height: 20px }
  .border-b { border-bottom-width: 1px }
  .h-12 { height: 48px }
  .px-4 { padding-left: 16px; padding-right: 16px }
  .p-4 { padding: 16px }
  .text-left { text-align: left }
  .align-middle { vertical-align: middle }
  .font-medium { font-weight: 500 }
  .text-muted-foreground { color: var(--muted-foreground) }
  .transition-colors { transition-property: ${TRANSITION_COLORS}; transition-timing-function: var(--tw-ease, var(--default-transition-timing-function)); transition-duration: var(--tw-duration, var(--default-transition-duration)) }
  @media (hover: hover) {
    .hover-bg-muted-50:hover { background-color: color-mix(in oklab, var(--muted) 50%, transparent) }
  }
`
}

const rowClass = (variant: string) => (variant === 'A' ? 'border-b transition-colors hover-bg-muted-50' : 'border-b hover-bg-muted-50')

function Page(props: { variant: string; rows: number; refs: HTMLElement[] }) {
  return (
    <div style={{ width: WIDTH, height: VIEWPORT + 40, backgroundColor: '#ffffff' }}>
      <style>{sheet(props.variant)}</style>
      <div testId="scroller" className="relative w-full overflow-auto" style={{ height: VIEWPORT }}>
        <table className="w-full caption-bottom text-sm">
          <thead>
            <tr className="border-b">
              {Array.from({ length: COLUMNS }, (_, column) => (
                <th key={column} className="h-12 px-4 text-left align-middle font-medium text-muted-foreground">{`Column ${column}`}</th>
              ))}
            </tr>
          </thead>
          <tbody>
            {Array.from({ length: props.rows }, (_, index) => (
              <tr key={index} ref={(node: any) => { props.refs[index] = node }} className={rowClass(props.variant)}>
                {Array.from({ length: COLUMNS }, (_, column) => (
                  <td key={column} className="p-4 align-middle">{`r${index} c${column} text`}</td>
                ))}
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </div>
  )
}

function open(variant: string, rows: number) {
  const root = createTestRoot({ width: WIDTH, height: VIEWPORT + 40 })
  const renderer = root.renderer
  const refs: HTMLElement[] = []
  renderer.clockPause()
  root.render(<Page variant={variant} rows={rows} refs={refs} />)
  for (let frame = 0; frame < 3; frame++) {
    renderer.flush()
    renderer.dispatchNativeEvents()
  }
  renderer.setA11yActive(false)
  renderer.setInlineDraws(false)
  renderer.drawFrame()
  renderer.drawFrame()
  const tick = (by?: number) => {
    renderer.clockAdvance(VSYNC)
    renderer.advanceTime(VSYNC)
    const before = instructions()
    if (by !== undefined) renderer.nativeSimulateScrollWheel(100, 100, 0, by)
    renderer.dispatchNativeEvents()
    renderer.drawFrame()
    return instructions() - before
  }
  const move = (row: number) => {
    const box = refs[row]!.getBoundingClientRect()
    const before = instructions()
    renderer.nativeSimulateMouseMove(50, box.top + box.height / 2)
    renderer.dispatchNativeEvents()
    renderer.drawFrame()
    return instructions() - before
  }
  tick(4)
  tick(-4)
  tick(1)
  tick()
  return { root, renderer, tick, move, refs }
}

type Frames = { whole: number; patched: number; translated: number }
function frameCounts(renderer: any): Frames {
  const counters = renderer.getPatchCounters()
  return { whole: renderer.getPaintedFrameCount(), patched: counters.patchedFrames, translated: counters.scrollPatch.patched }
}
const minus = (a: Frames, b: Frames): Frames => ({ whole: a.whole - b.whole, patched: a.patched - b.patched, translated: a.translated - b.translated })
const kind = (frames: Frames) => (frames.translated > 0 ? 'translated' : frames.patched > 0 ? 'patched' : frames.whole > 0 ? 'whole' : 'none')

type Step = { cost: number; frames: Frames }
type Recorder = (label: string, step: () => number) => void

/** The nodes the last recorded frame built, and the slots (reasons) that named them; needs GPUIX_RETAIN_DEBUG=1. */
function retainSummary(json: string): string {
  if (json === '') return 'no debug (GPUIX_RETAIN_DEBUG=1)'
  const debug = JSON.parse(json)
  const slots = Object.entries(debug.slots as Record<string, { nodes: number }>).map(([name, slot]) => `${name}:${slot.nodes}`)
  return `nodes ${debug.nodes} built ${debug.builtNodes} skippedRoots ${debug.skippedRoots} slots ${slots.join(' ')}`
}

function parse(json: string): Record<string, number> {
  return JSON.parse(json)
}
function diffCounts(after: Record<string, number>, before: Record<string, number>): Record<string, number> {
  const out: Record<string, number> = {}
  for (const key of Object.keys(after)) if (after[key]! - (before[key] ?? 0) !== 0) out[key] = after[key]! - (before[key] ?? 0)
  return out
}

function phase(variant: string, rows: number, name: string, run: (session: ReturnType<typeof open>, record: Recorder) => void) {
  const costs = new Map<string, number[]>()
  const kinds = new Map<string, Map<string, number>>()
  const repTotals: number[] = []
  let notes = ''
  for (let rep = 0; rep < REPS; rep++) {
    const session = open(variant, rows)
    const renderer: any = session.renderer
    const startPatch = renderer.getPatchCounters()
    const startRetained = renderer.getRetainedCounters()
    const record: Recorder = (label, step) => {
      const before = frameCounts(renderer)
      const cost = step()
      const frames = minus(frameCounts(renderer), before)
      if (!costs.has(label)) costs.set(label, [])
      if (!kinds.has(label)) kinds.set(label, new Map())
      const byKind = kinds.get(label)!
      byKind.set(kind(frames), (byKind.get(kind(frames)) ?? 0) + 1)
      // A tick that drew nothing (the run ended) is counted as 'none' and left out of the mean.
      if (kind(frames) !== 'none') costs.get(label)!.push(cost)
    }
    const totalBefore = [...costs.values()].flat().reduce((a, b) => a + b, 0)
    run(session, record)
    repTotals.push([...costs.values()].flat().reduce((a, b) => a + b, 0) - totalBefore)
    if (rep === REPS - 1 && COUNTS) {
      const patch = renderer.getPatchCounters()
      const retained = renderer.getRetainedCounters()
      notes =
        `    declines ${JSON.stringify(diffCounts(parse(patch.declines), parse(startPatch.declines)))}\n` +
        `    unpatchable ${JSON.stringify(diffCounts(parse(patch.unpatchable), parse(startPatch.unpatchable)))}\n` +
        `    scrollPatch reasons ${JSON.stringify(patch.scrollPatch.reasons)} apply ${JSON.stringify(patch.scrollPatch.applyDeclines)} frames ${patch.scrollPatch.frames} eligible ${patch.scrollPatch.eligible} patched ${patch.scrollPatch.patched}\n` +
        `    scrollPatch held ${JSON.stringify(Object.fromEntries(Object.entries(patch.scrollPatch.held as Record<string, number>).filter(([, n]) => n > 0)))}\n` +
        `    retained ${retainSummary(renderer.native.getRetainDebug())}\n` +
        `    retained hits ${retained.hits - startRetained.hits} builds ${retained.builds - startRetained.builds} nonReusable ${retained.nonReusable} nonRelocatable ${retained.nonRelocatable}\n`
    }
    session.root.unmount()
  }
  console.log(`[${variant}] ${rows} rows, ${name}`)
  for (const [label, values] of costs) {
    const byKind = [...kinds.get(label)!].map(([k, n]) => `${k} ${n}`).join(', ')
    console.log(`  ${label.padEnd(12)} mean ${(mean(values) / 1e6).toFixed(3)}M  (${values.length} drawn; frames: ${byKind})`)
  }
  console.log(`  per rep, every drawn step: mean ${(mean(repTotals) / 1e6).toFixed(2)}M`)
  if (notes) process.stdout.write(notes)
}

/** The hover has to land on the row and paint it: print what the row says at rest, under the pointer and after the run. */
function sanity(variant: string) {
  const session = open(variant, 20)
  const row = session.refs[3]!
  const background = () => getComputedStyle(row).backgroundColor
  const rest = background()
  session.move(3)
  const entered = `${row.matches(':hover')} ${background()}`
  for (let index = 0; index < 13; index++) session.tick()
  console.log(`[${variant}] sanity: rest ${rest}; entered :hover ${entered}; after 13 ticks ${background()}`)
  session.root.unmount()
}

/** `LOOP=n`: n steps on one page and nothing else, to `sample` the process (`sample <pid> 5` from another shell); `LOOP_STEP=wheel|cross`. */
const LOOP = Number(process.env.LOOP ?? '0')
if (LOOP > 0) {
  const session = open(VARIANTS[0]!, ROWS)
  console.log(`looping pid ${process.pid}`)
  const cross = process.env.LOOP_STEP === 'cross'
  for (let index = 0; index < LOOP; index++) {
    if (cross) {
      session.move(1 + (index % 8))
      session.tick()
    } else session.tick(index % 2 === 0 ? 2 : -2)
  }
  process.exit(0)
}

for (const variant of VARIANTS) {
  sanity(variant)
  for (const rows of [ROWS, 20]) {
    phase(variant, rows, 'enter and run', ({ tick, move }, record) => {
      record('enter', () => move(3))
      for (let index = 0; index < 13; index++) record('run tick', () => tick())
    })
    phase(variant, rows, 'wheel', ({ tick }, record) => {
      for (let index = 0; index < 6; index++) record('wheel', () => tick(2))
    })
    phase(variant, rows, 'crossings', ({ tick, move }, record) => {
      for (let step = 0; step < 24; step++) {
        record('crossing', () => move(1 + (step % 8)))
        for (let index = 0; index < 2; index++) record('tick after', () => tick())
      }
    })
  }
}
