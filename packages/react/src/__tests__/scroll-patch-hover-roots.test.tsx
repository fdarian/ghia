// @ts-nocheck
/**
 * Rows that a hover repaints, in a box that a scroller records to move. gpui records no root inside a recording that is moved, so a box
 * that holds a hover patch root is not a root of its scroller when it paints no layer of its own (no clip, no context, no lift): it is the
 * spine of the rows, which are the roots the scroller moves (`Retain::spine_of_hover_roots`). A hover over a row is then a patch of the row, and
 * a wheel is a translate. A box that clips (`overflow: hidden` with a radius) stays the root it is: the wheel is still a translate, and a
 * hover over its rows is drawn whole, as before.
 *
 * Sidebar rows of 8 in a box of 320 inside a wrapper, beside a tall box, in a window of 300 by 200: once in the document (which the tall
 * box makes scroll) and once in a `div` scroller.
 */

import React from "react"
import { describe, expect, it } from "vitest"
import { createTestRoot, hasNativeTestRenderer } from "../testing"

const describeNative = hasNativeTestRenderer ? describe : describe.skip
// Under the retention verifier a frame that replays roots is built a second time and that build is the frame shown: the cases that count
// patches and translates skip there, and every case checks `mismatches`.
const verifying = process.env.GPUIX_RETAIN_VERIFY !== undefined
const unverified = it.skipIf(verifying)

const ROW = 8
const ROWS = 40
/** The rows the pointer goes over. */
const HOVERED = 12
const TIMEOUT = 120_000
const VSYNC = 16

type Where = "document" | "div"

/**
 * The wrapper is the box between the scroller and the sidebar, and the sidebar holds more than the 64 elements a patch root may, so each
 * row is a patch root of its own (the sidebar and the wrapper are none). The wrapper is 320 high and fits a scroller of 200 (a root is at
 * most two viewports); the pad after it makes the document or the scroller scroll.
 */
function Content({ clipped }: { clipped: boolean }) {
  return (
    <div testId="shell" style={{ flexDirection: "column" }}>
      <div
        testId="wrapper"
        style={{ width: 160, height: ROW * ROWS, flexShrink: 0, flexDirection: "column", ...(clipped ? { overflow: "clip", borderRadius: 6 } : {}) }}
      >
        <div testId="sidebar" style={{ width: 120, height: ROW * ROWS, flexShrink: 0, flexDirection: "column" }}>
          {Array.from({ length: ROWS }, (_, index) => (
            <div
              key={index}
              testId={`row-${index}`}
              style={{ height: ROW, flexShrink: 0, backgroundColor: "#223344", hover: { backgroundColor: "#664422" } }}
            >
              <div style={{ fontSize: 6, color: "#ffffff" }}>{`Row ${index}`}</div>
            </div>
          ))}
        </div>
      </div>
      <div testId="pad" style={{ width: 160, height: 800, flexShrink: 0, backgroundColor: "#556677" }} />
    </div>
  )
}

function open(where: Where, clipped: boolean) {
  const root = createTestRoot({ width: 300, height: 200 })
  const renderer = root.renderer
  renderer.clockPause()
  root.render(
    where === "div" ? (
      <div testId="scroller" style={{ width: 300, height: 200, overflow: "auto" }}>
        <Content clipped={clipped} />
      </div>
    ) : (
      <Content clipped={clipped} />
    ),
  )
  for (let frame = 0; frame < 3; frame++) {
    renderer.flush()
    renderer.dispatchNativeEvents()
  }
  renderer.setA11yActive(false)
  renderer.setInlineDraws(false)
  renderer.drawFrame()
  renderer.drawFrame()
  return { ...root, renderer }
}

/** A display-link tick `ms` later with a wheel event of `by` in it, and the frame it draws. */
function wheel(renderer, by: number) {
  renderer.clockAdvance(VSYNC)
  renderer.advanceTime(VSYNC)
  renderer.nativeSimulateScrollWheel(200, 100, 0, by)
  renderer.dispatchNativeEvents()
  renderer.drawFrame()
}

/** The pointer enters the row `index`. */
function enter(renderer, index: number) {
  renderer.nativeSimulateMouseMove(20, index * ROW + ROW / 2)
  renderer.dispatchNativeEvents()
  renderer.drawFrame()
}

const scroll = (renderer) => renderer.getPatchCounters().scrollPatch

describeNative.each([["document"], ["div"]] as const)("sidebar rows in a box of a scroller: %s", { timeout: TIMEOUT }, (where) => {
  unverified("draws a hover over a row as a patch of the row, and a wheel as a translate, when the box paints no layer of its own", () => {
    const page = open(where, false)
    const renderer = page.renderer
    try {
      // The pointer goes over the rows once, so that each is recorded with its hover style.
      for (let index = 0; index < HOVERED; index++) enter(renderer, index)
      wheel(renderer, 4)
      wheel(renderer, -4)
      renderer.nativeSimulateMouseMove(20, 5)
      renderer.dispatchNativeEvents()
      renderer.drawFrame()

      const hovers = renderer.getPatchCounters().patchedFrames
      for (let index = 1; index < HOVERED; index++) {
        renderer.resetBuildCounters()
        const before = renderer.getPatchCounters().patchedFrames
        enter(renderer, index)
        expect(renderer.getPatchCounters().patchedFrames - before, `hover ${index}: a patch`).toBe(1)
        // The row and what is in it: not the page, which a hover that registered no unit builds whole.
        expect(renderer.getBuildCounters().elementsBuilt, `hover ${index}: elements built`).toBeLessThanOrEqual(14)
      }
      expect(renderer.getPatchCounters().patchedFrames - hovers).toBe(HOVERED - 1)

      const warmed = scroll(renderer).patched
      const steps = [15, 15, 15, -15, -15, 7, -9, 30]
      for (const by of steps) wheel(renderer, by)
      expect(scroll(renderer).patched - warmed, "every wheel step is a translate").toBe(steps.length)
      expect(scroll(renderer).mispredicted).toBe(0)
      expect(renderer.getRetainedCounters().mismatches, renderer.getRetentionMismatches().join("\n")).toBe(0)
    } finally {
      page.unmount()
    }
  })

  unverified("still translates a wheel when the box clips, and draws a hover over its rows whole", () => {
    const page = open(where, true)
    const renderer = page.renderer
    try {
      for (let index = 0; index < HOVERED; index++) enter(renderer, index)
      wheel(renderer, 4)
      wheel(renderer, -4)

      const warmed = scroll(renderer).patched
      const steps = [15, 15, 15, -15, -15, 7, -9, 30]
      for (const by of steps) wheel(renderer, by)
      expect(scroll(renderer).patched - warmed, "the box is the root that is moved").toBe(steps.length)
      expect(scroll(renderer).mispredicted).toBe(0)

      // Known gap, and a follow-up that needs a change in gpui: the rows are inside the recording of the clipped box, which is moved
      // by the scroller, and gpui records no root inside a recording that is moved ("a relocation does not nest"), so a row is no
      // unit and its hover is the frame built whole. Make the box a spine (a clip is what `NotRelocatable.nested` holds the translate
      // for) or record nested roots, and this case turns into the one above.
      const before = renderer.getPatchCounters().patchedFrames
      for (let index = 1; index < HOVERED; index++) enter(renderer, index)
      expect(renderer.getPatchCounters().patchedFrames - before, "hovers over rows in a clipped box").toBe(0)
      expect(renderer.getRetainedCounters().mismatches, renderer.getRetentionMismatches().join("\n")).toBe(0)
    } finally {
      page.unmount()
    }
  })

  it("draws the same pictures and hits as the build when the verifier compares every frame", () => {
    for (const clipped of [false, true]) {
      const page = open(where, clipped)
      const renderer = page.renderer
      try {
        for (const by of [15, 15, -15, 30, -45]) {
          wheel(renderer, by)
          enter(renderer, 3)
        }
        for (let index = 0; index < HOVERED; index++) enter(renderer, index)
        expect(renderer.getRetainedCounters().mismatches, renderer.getRetentionMismatches().join("\n")).toBe(0)
      } finally {
        page.unmount()
      }
    }
  })
})
