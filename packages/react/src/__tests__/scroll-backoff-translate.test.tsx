// @ts-nocheck
/**
 * A frame drawn by moving the roots a scroll carried (a translate) is the evidence that relocation works, so it ends the rest that
 * a burst of late builds put the next frames in (`Retain::learn_relocation`). Rows that cannot be culled (a text input in each) and
 * are recorded in a region of the overscan all miss it together every few viewports of travel: without the end of the rest, the
 * whole frames after that burst were built unrecorded (`ScrollPatchReason::Other`), a chain of them each time.
 */

import React from "react"
import { describe, expect, it } from "vitest"
import { createTestRoot, hasNativeTestRenderer } from "../testing"

const describeNative = hasNativeTestRenderer ? describe : describe.skip
const verifying = process.env.GPUIX_RETAIN_VERIFY !== undefined
// The verifier builds each frame whole a second time, and turns the back-off off.
const unverified = it.skipIf(verifying)
const TIMEOUT = 120_000
const VSYNC = 16

function Rows() {
  return (
    <div testId="scroller" style={{ width: 800, height: 600, overflowY: "auto", scrollbarWidth: "none" }}>
      {Array.from({ length: 10 }, (_, section) => (
        <section key={section}>
          <h2 style={{ margin: 0, height: 48, display: "flex", alignItems: "center", paddingLeft: 16, fontSize: 18 }}>{`Section ${section}`}</h2>
          {Array.from({ length: 30 }, (_, row) => (
            <div
              key={row}
              style={{ boxSizing: "border-box", height: 40, display: "flex", alignItems: "center", paddingLeft: 16, paddingRight: 16, borderBottom: "1px solid #F4F4F5" }}
            >
              <span style={{ width: 200, fontSize: 14, fontWeight: 500 }}>{`Setting ${section * 30 + row}`}</span>
              <span style={{ flexGrow: 1, minWidth: 0, fontSize: 12, color: "#71717A", whiteSpace: "nowrap", overflow: "hidden", textOverflow: "ellipsis" }}>
                {`What setting ${section * 30 + row} changes, in a sentence a user can read`}
              </span>
              <input type="text" style={{ width: 40 }} />
            </div>
          ))}
        </section>
      ))}
    </div>
  )
}

describeNative("the relocation back-off on a page that scrolls by translates", { timeout: TIMEOUT }, () => {
  unverified("does not build the frames after a burst of late builds unrecorded", () => {
    const root = createTestRoot({ width: 800, height: 600 })
    const renderer = root.renderer
    try {
      renderer.clockPause()
      root.render(<Rows />)
      for (let frame = 0; frame < 3; frame++) {
        renderer.flush()
        renderer.dispatchNativeEvents()
      }
      renderer.setA11yActive(false)
      renderer.setInlineDraws(false)
      renderer.drawFrame()
      renderer.drawFrame()
      for (let step = 0; step < 360; step++) {
        renderer.clockAdvance(VSYNC)
        renderer.advanceTime(VSYNC)
        renderer.nativeSimulateScrollWheel(400, 300, 0, 30)
        renderer.dispatchNativeEvents()
        renderer.drawFrame()
      }
      const counters = renderer.getPatchCounters().scrollPatch
      expect(counters.patched).toBeGreaterThan(0)
      expect(counters.reasons.Other ?? 0, JSON.stringify({ frames: counters.frames, patched: counters.patched, reasons: counters.reasons })).toBeLessThanOrEqual(2)
    } finally {
      root.unmount()
    }
  })
})
