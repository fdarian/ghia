// @ts-nocheck
/**
 * A page that sets `color` and holds a column of rows that fade it (`transition: color`, a hover `color`), with text beside a
 * span of a colour of its own. While a row's run goes on, a frame built whole records it with the colour it declares, so the
 * record reads none of the colour around it and the root is recorded under the fixed text colour (`ignoring_text_color`, magenta).
 * The run ends in a patch, which clears it from what runs; the frame after has to build the row, or it skips the row by that record
 * and a late build of it takes the colour around it under the fixed one (`Retain::land_patch`). The page shows what patching off and
 * retention off draw at every instant of the hover and of the leave and after a commit, and no pixel of it is the fixed colour.
 * Run with GPUIX_RETAIN_VERIFY=1 too: its frame built whole after each patch is the one that skips the row.
 */

import fs from "fs"
import React from "react"
import { expect, it } from "vitest"
import { createTestRoot } from "../testing"
import { describeNative } from "./retained-harness.js"
import { readLogicalPixels, SHOTS_DIR } from "./test-utils.js"

const ROW = 40
const COUNT = 6
const DURATION = 160
const FRAME = 16
/** Over the row 1, and outside every row. */
const ON = [20, 60] as const
const OFF = [250, 230] as const
const STEPS = DURATION / FRAME + 3

function Page({ n = 0 }: { n?: number }) {
  return (
    <div testId="page" style={{ width: 300, height: 260, color: "#224466" }}>
      <div testId="column" style={{ width: 200, height: ROW * COUNT, flexDirection: "column" }}>
        {Array.from({ length: COUNT }, (_, index) => (
          <div
            key={index}
            style={{
              width: 150,
              height: ROW,
              flexShrink: 0,
              transition: `color ${DURATION}ms linear`,
              hover: { color: "#bb2200" },
            }}
          >
            {`row ${index} `}
            <span style={{ color: "#006600" }}>span</span>
            {" tail"}
          </div>
        ))}
      </div>
      <div testId="counter" style={{ height: 14 }}>{`n ${n}`}</div>
    </div>
  )
}

type Mode = { patch: boolean; retain: boolean }
type Shown = { bytes: string; magenta: number }

function move(renderer, x: number, y: number) {
  renderer.nativeSimulateMouseMove(x, y)
  renderer.dispatchNativeEvents()
  renderer.drawFrame()
}

function tick(renderer) {
  renderer.clockAdvance(FRAME)
  renderer.drawFrame()
}

function ticks(renderer, count: number) {
  for (let at = 0; at < count; at++) tick(renderer)
}

function mount(mode: Mode) {
  const root = createTestRoot({ width: 300, height: 260 })
  const renderer = root.renderer
  renderer.clockPause()
  root.render(<Page />)
  renderer.dispatchNativeEvents()
  renderer.flush()
  renderer.setA11yActive(false)
  renderer.setPatchEnabled(mode.patch)
  renderer.setRetainEnabled(mode.retain)
  return root
}

/** The frame drawn last as it is: `captureScreenshot` would refresh the window and capture a frame built whole. */
function shown(renderer, name: string): Shown {
  const file = `${SHOTS_DIR}/hover-colour-fade-${process.pid}-${name}.png`
  fs.rmSync(file, { force: true })
  renderer.captureShownFrame(file)
  const pixels = readLogicalPixels(file, renderer)
  const bytes = fs.readFileSync(file).toString("base64")
  fs.rmSync(file, { force: true })
  let magenta = 0
  for (let y = 0; y < ROW * COUNT; y++) {
    for (let x = 0; x < 150; x++) {
      const [r, g, b] = pixels.at(x, y)
      if (r > 200 && g < 60 && b > 200) magenta++
    }
  }
  return { bytes, magenta }
}

/** What the window shows after each tick of a hover and of the leave, from a page that has run both once. */
function everyTick(mode: Mode) {
  const root = mount(mode)
  const renderer = root.renderer
  try {
    move(renderer, ...ON)
    ticks(renderer, STEPS)
    move(renderer, ...OFF)
    ticks(renderer, STEPS)
    const frames: Shown[] = []
    for (const at of [ON, OFF]) {
      move(renderer, ...at)
      for (let step = 0; step < STEPS; step++) {
        frames.push(shown(renderer, `tick-${at === ON ? "enter" : "leave"}-${step}`))
        tick(renderer)
      }
    }
    return frames
  } finally {
    root.unmount()
  }
}

/** What the window shows after each commit of `n`, between the steps: a hover, a leave, `half` a run, or all of it (`run`). */
function afterCommits(mode: Mode, steps: string[]) {
  const root = mount(mode)
  const renderer = root.renderer
  try {
    const frames: Shown[] = []
    for (const step of steps) {
      if (step === "enter") move(renderer, ...ON)
      if (step === "leave") move(renderer, ...OFF)
      if (step === "half") ticks(renderer, 4)
      if (step === "run") ticks(renderer, STEPS)
      if (step === "commit") {
        root.render(<Page n={frames.length + 1} />)
        renderer.flush()
        renderer.drawFrame()
        frames.push(shown(renderer, `commit-${frames.length}`))
      }
    }
    return frames
  } finally {
    root.unmount()
  }
}

const CASES = [
  "commit,commit",
  "enter,run,commit,commit",
  "enter,run,leave,run,commit,commit",
  "enter,half,commit,run,commit,commit",
  "enter,run,leave,half,commit,run,commit,commit",
  "enter,half,commit,half,commit,run,commit",
  "enter,run,leave,run,commit,enter,run,commit,leave,run,commit",
]

describeNative("a column of rows that fade the colour a page hands down", { timeout: 120_000 }, () => {
  it("shows what patching off and retention off show at every tick of a hover and of the leave", () => {
    const patched = everyTick({ patch: true, retain: true })
    const unpatched = everyTick({ patch: false, retain: true })
    const unretained = everyTick({ patch: false, retain: false })
    unretained.forEach((frame, at) => {
      expect(frame.magenta, `tick ${at} without retention`).toBe(0)
      expect(unpatched[at].magenta, `tick ${at} with patching off`).toBe(0)
      expect(patched[at].magenta, `tick ${at} patched`).toBe(0)
      expect(unpatched[at].bytes === frame.bytes, `tick ${at} with patching off`).toBe(true)
      expect(patched[at].bytes === frame.bytes, `tick ${at} patched`).toBe(true)
    })
  })

  for (const steps of CASES) {
    it(`shows what retention off shows after each commit: ${steps}`, () => {
      const patched = afterCommits({ patch: true, retain: true }, steps.split(","))
      const unretained = afterCommits({ patch: false, retain: false }, steps.split(","))
      patched.forEach((frame, at) => {
        expect(frame.magenta, `commit ${at}`).toBe(0)
        expect(frame.bytes === unretained[at].bytes, `commit ${at} against retention off`).toBe(true)
      })
    })
  }
})
