/**
 * Hover and wheel over a `<virtual-list>` of rows with Tailwind's `transition-colors`: how the frames are drawn (built whole,
 * patched, translated) and the instructions of each step, as the process's `ri_instructions` read around the input and the
 * frame of a display-link tick.
 *
 *   bun profile-list-hover.tsx            # ROWS=1000 REPS=5
 *   SCROLLER=div bun profile-list-hover.tsx   # the same rows in the flow of an `overflow: auto` div instead of a list
 *
 * Phases, each from a fresh list: `hover` (the pointer enters a row, then its run's ticks), `wheel in the run` (wheel steps
 * while the run goes on), `sweep across rows` (the pointer crosses a row between wheel steps, the run of each row going on)
 * and, for reference, wheel steps with no run.
 * `NATIVE_COUNTS=1` prints the patch counters of each phase.
 */

import { dlopen, ptr } from 'bun:ffi'
import React from 'react'
import { createTestRoot } from '@ghia/react/testing'

const ROWS = Number(process.env.ROWS ?? '1000')
const REPS = Number(process.env.REPS ?? '5')
const ROW = 40
const VIEWPORT = 400
const VSYNC = 16
const DURATION = 200
const COUNTS = process.env.NATIVE_COUNTS === '1'
const SCROLLER = process.env.SCROLLER ?? 'list'
const COLORS = 'color, background-color, border-color, text-decoration-color, fill, stroke'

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
const median = (values: number[]) => [...values].sort((a, b) => a - b)[Math.floor(values.length / 2)]!
const mean = (values: number[]) => values.reduce((a, b) => a + b, 0) / values.length

const rowStyle = {
  width: 300,
  height: ROW,
  flexShrink: 0,
  color: '#ffffff',
  backgroundColor: '#223344',
  hover: { color: '#ff0000', backgroundColor: '#664422' },
  transitionProperty: COLORS,
  transitionDuration: `${DURATION}ms`,
  transitionTimingFunction: 'cubic-bezier(0.4, 0, 0.2, 1)',
}

function Page() {
  const rows = Array.from({ length: ROWS }, (_, index) => (
    <div key={index} testId={`row-${index}`} style={rowStyle}>{`row-${index} some text`}</div>
  ))
  return (
    <div style={{ width: 400, height: VIEWPORT + 40, display: 'flex', flexDirection: 'column' }}>
      {SCROLLER === 'div' ? (
        <div testId="list" style={{ width: 320, height: VIEWPORT, overflow: 'auto', scrollbarWidth: 'none' }}>{rows}</div>
      ) : (
        <virtual-list testId="list" itemCount={ROWS} estimatedItemHeight={ROW} overdraw={200} style={{ width: 320, height: VIEWPORT, scrollbarWidth: 'none' }}>
          {rows}
        </virtual-list>
      )}
    </div>
  )
}

function open() {
  const root = createTestRoot({ width: 400, height: VIEWPORT + 40 })
  const renderer = root.renderer
  renderer.clockPause()
  root.render(<Page />)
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
    if (by !== undefined) renderer.nativeSimulateScrollWheel(100, 100, 0, by)
    const before = instructions()
    renderer.dispatchNativeEvents()
    renderer.drawFrame()
    return instructions() - before
  }
  const move = (row: number) => {
    renderer.nativeSimulateMouseMove(50, row * ROW + 20)
    const before = instructions()
    renderer.dispatchNativeEvents()
    renderer.drawFrame()
    return instructions() - before
  }
  // A wheel and its way back record the rows.
  tick(4)
  tick(-4)
  tick(1)
  tick()
  return { root, renderer, tick, move }
}

type Frames = { whole: number; patched: number; translated: number }
function frameCounts(renderer: any): Frames {
  const counters = renderer.getPatchCounters()
  return { whole: renderer.getPaintedFrameCount(), patched: counters.patchedFrames, translated: counters.scrollPatch.patched }
}
const minus = (a: Frames, b: Frames): Frames => ({ whole: a.whole - b.whole, patched: a.patched - b.patched, translated: a.translated - b.translated })

function phase(name: string, run: (session: ReturnType<typeof open>, record: (label: string, cost: number) => void) => void) {
  const costs = new Map<string, number[]>()
  let frames: Frames = { whole: 0, patched: 0, translated: 0 }
  let last: any
  for (let rep = 0; rep < REPS; rep++) {
    const session = open()
    const before = frameCounts(session.renderer)
    run(session, (label, cost) => {
      if (!costs.has(label)) costs.set(label, [])
      costs.get(label)!.push(cost)
    })
    frames = minus(frameCounts(session.renderer), before)
    last = session.renderer.getPatchCounters()
    session.root.unmount()
  }
  const all = [...costs.values()].flat()
  console.log(`${name}: frames of the last rep: whole ${frames.whole}, patched ${frames.patched}, translated ${frames.translated}; ${all.length / REPS} steps a rep, mean ${(mean(all) / 1e6).toFixed(3)}M, median ${(median(all) / 1e6).toFixed(3)}M`)
  for (const [label, values] of costs) console.log(`  ${label.padEnd(22)} mean ${(mean(values) / 1e6).toFixed(3)}M  median ${(median(values) / 1e6).toFixed(3)}M  (${values.length})`)
  if (COUNTS) console.log(`  declines ${last.declines} unpatchable ${last.unpatchable} scroll ${JSON.stringify(last.scrollPatch.reasons)} apply ${JSON.stringify(last.scrollPatch.applyDeclines)}`)
}

phase('hover', ({ tick, move }, record) => {
  record('enter', move(3))
  for (let index = 0; index < 13; index++) record('run tick', tick())
  record('leave', move(6))
  for (let index = 0; index < 13; index++) record('run back tick', tick())
})

phase('wheel, nothing runs (for reference)', ({ tick }, record) => {
  for (let index = 0; index < 13; index++) record('wheel tick', tick(2))
})

phase('wheel in the run', ({ tick, move }, record) => {
  move(3)
  for (let index = 0; index < 13; index++) record('wheel tick', tick(2))
  for (let index = 0; index < 3; index++) record('tick after', tick())
})

phase('sweep across rows', ({ tick, move }, record) => {
  for (let step = 0; step < 24; step++) {
    record('move', move(1 + (step % 8)))
    for (let index = 0; index < 2; index++) record('wheel tick', tick(2))
  }
  for (let index = 0; index < 14; index++) record('tick after', tick())
})
