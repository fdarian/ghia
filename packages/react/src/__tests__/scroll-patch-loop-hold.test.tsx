// @ts-nocheck
/**
 * A loop that shows (a keyframes animation with `infinite` iterations) holds the translate of the scroller it is in, a `div` or the document:
 * the frame is built whole at every wheel step (`ScrollPatchReason::Clock`, counted `held.Clock`), since a translate builds nothing and would
 * leave the loop where the last frame put it. That is how a `div` scroller held it before the document was one (the gate is the window's and
 * the document's wheel steps answer to it as a `div`'s do), so it is pinned here, not fixed: a follow-up (the loop's root is built where it
 * is by the translate, as a row with a running transition is). The pictures are what the translate off draws, and a page whose loop is
 * not in the window (it is asleep, `Retain::dormant`) is translated as one without a loop.
 */

import fs from "fs"
import React from "react"
import { describe, expect, it } from "vitest"
import { defineKeyframes } from "../index"
import { createTestRoot, hasNativeTestRenderer } from "../testing"
import { SHOTS_DIR } from "./test-utils.js"

const describeNative = hasNativeTestRenderer ? describe : describe.skip
const verifying = process.env.GPUIX_RETAIN_VERIFY !== undefined
const unverified = it.skipIf(verifying)

const CARD = 40
const CARDS = 24
const VSYNC = 16
const STEPS = 12
const TIMEOUT = 120_000

defineKeyframes("loop-hold-pulse", { "0%": { backgroundColor: "#ff0000" }, "100%": { backgroundColor: "#0000ff" } })

type Where = "div" | "document"

/** Cards of 40, the one at `loop` a loop, and, in a `div`, a scroller of 100 in a window of 200. */
function Page(props: { where: Where; loop: number | null }) {
  const cards = Array.from({ length: CARDS }, (_, index) => (
    <div
      key={index}
      testId={`card-${index}`}
      style={{
        width: 150,
        height: CARD,
        flexShrink: 0,
        backgroundColor: index % 2 === 0 ? "#223344" : "#334455",
        ...(index === props.loop ? { animation: "loop-hold-pulse 1s linear infinite" } : {}),
      }}
    >{`card ${index}`}</div>
  ))
  return props.where === "div" ? (
    <div testId="scroller" style={{ width: 200, height: 100, flexDirection: "column", overflow: "auto", scrollbarWidth: "none" }}>
      {cards}
    </div>
  ) : (
    <>{cards}</>
  )
}

function open(where: Where, loop: number | null, translate: boolean) {
  const root = createTestRoot({ width: 300, height: 200 })
  const renderer = root.renderer
  renderer.clockPause()
  root.render(<Page where={where} loop={loop} />)
  for (let frame = 0; frame < 3; frame++) {
    renderer.flush()
    renderer.dispatchNativeEvents()
  }
  renderer.setA11yActive(false)
  renderer.setInlineDraws(false)
  renderer.drawFrame()
  renderer.drawFrame()
  renderer.setScrollPatchEnabled(translate)
  return { ...root, renderer }
}

let shots = 0
function picture(renderer): string {
  const file = `${SHOTS_DIR}/scroll-patch-loop-hold-${process.pid}-${shots++}.png`
  fs.rmSync(file, { force: true })
  renderer.captureShownFrame(file)
  const bytes = fs.readFileSync(file)
  fs.rmSync(file, { force: true })
  return bytes.toString("base64")
}

function run(where: Where, loop: number | null, translate: boolean, by: number) {
  const opened = open(where, loop, translate)
  const renderer = opened.renderer
  try {
    const scroll = () => renderer.getPatchCounters().scrollPatch
    const wheel = (amount: number) => {
      renderer.clockAdvance(VSYNC)
      renderer.advanceTime(VSYNC)
      renderer.nativeSimulateScrollWheel(20, 60, 0, amount)
      renderer.dispatchNativeEvents()
      renderer.drawFrame()
    }
    // A wheel and its way back record the roots and put them elsewhere.
    wheel(4)
    wheel(-4)
    const before = scroll().patched
    const pictures: string[] = []
    for (let step = 0; step < STEPS; step++) {
      wheel(by)
      pictures.push(picture(renderer))
    }
    const counters = scroll()
    return { patched: counters.patched - before, held: counters.held, pictures, mismatches: renderer.getRetentionMismatches() }
  } finally {
    opened.unmount()
  }
}

describeNative.each([["div"], ["document"]] as const)("a loop that shows in a scroller, %s", { timeout: TIMEOUT }, (where) => {
  // A step of 1 stays in the loop's card: it is at the top of the window all along.
  unverified("holds every wheel step as a frame built whole (a follow-up), and draws what the translate off draws", () => {
    const on = run(where, 0, true, 1)
    const off = run(where, 0, false, 1)
    expect(on.patched, "no step is a translate").toBe(0)
    expect(on.held.Clock, "the loop holds each step").toBeGreaterThanOrEqual(STEPS)
    expect(on.pictures).toEqual(off.pictures)
  })

  unverified("translates every step of the page without the loop", () => {
    const on = run(where, null, true, 1)
    expect(on.patched).toBe(STEPS)
    expect(on.held.Clock ?? 0).toBe(0)
  })

  unverified("translates every step when the loop is a card that is out of the window", () => {
    const on = run(where, CARDS - 1, true, 1)
    expect(on.patched).toBe(STEPS)
    expect(on.held.Clock ?? 0).toBe(0)
  })

  it("draws the same pictures as the build when the verifier compares every step", () => {
    const on = run(where, 0, true, 1)
    const off = run(where, 0, false, 1)
    expect(on.mismatches.join("\n")).toBe("")
    expect(on.pictures).toEqual(off.pictures)
  })
})
