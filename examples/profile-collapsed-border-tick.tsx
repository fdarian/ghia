/**
 * The ticks of a `border-color` transition on a row of a small table with collapsed borders (the shape of
 * `collapsed-border-transition.test.tsx`: three rows, 60 siblings beside the table), as the process's `ri_instructions` read around
 * each tick, and how each was drawn (patched or whole).
 *
 *   bun profile-collapsed-border-tick.tsx     # REPS=5 SIBLINGS=60
 */

import { dlopen, ptr } from 'bun:ffi'
import React from 'react'
import { createTestRoot } from '@ghia/react/testing'

const REPS = Number(process.env.REPS ?? '5')
const SIBLINGS = Number(process.env.SIBLINGS ?? '60')
const WIDTH = 400
const ROW = 36
const ROWS = 3
const FRAME_MS = 8
const TICKS = 14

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

const fade = { transitionProperty: 'border-color', transitionDuration: '80ms', transitionTimingFunction: 'linear' }

function Page(props: { lit: number }) {
  return (
    <div style={{ width: WIDTH, flexDirection: 'column', backgroundColor: '#ffffff' }}>
      <div style={{ display: 'table', borderCollapse: 'collapse', width: WIDTH }}>
        <div style={{ display: 'table-row-group' }}>
          {Array.from({ length: ROWS }, (_, index) => (
            <div
              key={index}
              style={{
                display: 'table-row',
                height: ROW,
                borderBottomStyle: 'solid',
                borderBottomWidth: 1,
                borderBottomColor: index === props.lit || index === props.lit - 1 ? '#0000dd' : '#dd0000',
                ...fade,
              }}
            >
              {['Name', 'Role', 'Status'].map((label) => (
                <div key={label} style={{ display: 'table-cell', verticalAlign: 'middle', padding: 8 }}>
                  <div style={{ fontSize: 14, color: '#222222' }}>{label}</div>
                </div>
              ))}
            </div>
          ))}
        </div>
      </div>
      {Array.from({ length: SIBLINGS }, (_, index) => (
        <div key={index} style={{ height: 24, padding: 4 }}>
          <div style={{ fontSize: 14, color: '#555555' }}>{`Sibling row ${index}`}</div>
        </div>
      ))}
    </div>
  )
}

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))

async function run() {
  const costs: number[][] = Array.from({ length: TICKS }, () => [])
  const kinds: string[][] = Array.from({ length: TICKS }, () => [])
  for (let rep = 0; rep < REPS; rep++) {
    const root = createTestRoot({ width: WIDTH, height: ROW * ROWS + SIBLINGS * 24 + 40 })
    const renderer: any = root.renderer
    renderer.clockPause()
    root.render(<Page lit={0} />)
    for (let frame = 0; frame < 20; frame++) {
      renderer.flush()
      renderer.dispatchNativeEvents()
      await sleep(8)
    }
    renderer.setInlineDraws(false)
    for (let frame = 0; frame < 10; frame++) {
      renderer.clockAdvance(FRAME_MS)
      renderer.drawFrame()
      renderer.dispatchNativeEvents()
    }
    root.render(<Page lit={2} />)
    for (let tick = 0; tick < TICKS; tick++) {
      const patchedBefore = renderer.getPatchCounters().patchedFrames
      const wholeBefore = renderer.getPaintedFrameCount()
      const before = instructions()
      renderer.clockAdvance(tick === 0 ? 0 : FRAME_MS)
      renderer.drawFrame()
      renderer.dispatchNativeEvents()
      const cost = instructions() - before
      const patched = renderer.getPatchCounters().patchedFrames - patchedBefore
      const whole = renderer.getPaintedFrameCount() - wholeBefore
      costs[tick]!.push(cost)
      kinds[tick]!.push(patched > 0 ? 'patched' : whole > 0 ? 'whole' : 'none')
    }
    root.unmount()
  }
  console.log(`border-color run, ${ROWS} rows, ${SIBLINGS} siblings, mean of ${REPS} reps (instructions per frame)`)
  const drawn: number[] = []
  costs.forEach((values, tick) => {
    const kind = [...new Set(kinds[tick])].join('/')
    console.log(`  frame ${String(tick).padStart(2)}  ${(mean(values) / 1e6).toFixed(3)}M  ${kind}`)
    if (tick >= 2 && tick <= 9) drawn.push(mean(values))
  })
  console.log(`  ticks 2..9 (the run, after the frame that commits and the one that makes the unit): mean ${(mean(drawn) / 1e6).toFixed(3)}M`)
}

await run()
process.exit(0)
