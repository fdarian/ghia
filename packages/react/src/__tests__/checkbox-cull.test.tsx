// @ts-nocheck
/**
 * A settings row that holds an `<input type="checkbox">` or `type="radio"` is skipped when it lies outside the clip, as a row
 * of plain boxes is: a choice control paints nothing in its box, so what it draws past it is what its own style adds, and the
 * renderer vouches for that (`input_choice`, the `own_subtree` of `build_element`). A skipped control keeps its tab stop and its
 * state, so Tab reaches it and a click after the scroll toggles the control that is under the pointer.
 */

import fs from "fs"
import React from "react"
import { describe, expect, it } from "vitest"
import { createTestRoot, hasNativeTestRenderer } from "../testing"
import { SHOTS_DIR } from "./test-utils.js"

const describeNative = hasNativeTestRenderer ? describe : describe.skip
const verifying = process.env.GPUIX_RETAIN_VERIFY !== undefined
const unverified = it.skipIf(verifying)
const TIMEOUT = 120_000
const ROW = 50
const VIEWPORT = 100
const COUNT = 60
const VSYNC = 16

let shots = 0
function picture(renderer): string {
  const file = `${SHOTS_DIR}/checkbox-cull-${process.pid}-${shots++}.png`
  fs.rmSync(file, { force: true })
  renderer.captureShownFrame(file)
  const bytes = fs.readFileSync(file)
  fs.rmSync(file, { force: true })
  return bytes.toString("base64")
}

/** `kind: "text"` is a control a row cannot be culled around, to count what the choice controls make a difference for. */
function Settings({ kind = "checkbox", nodes = {} }: { kind?: string; nodes?: Record<number, any> }) {
  return (
    <div testId="scroller" style={{ width: 240, height: VIEWPORT, overflowY: "auto", scrollbarWidth: "none" }}>
      {Array.from({ length: COUNT }, (_, index) => (
        <div
          key={index}
          testId={`row-${index}`}
          style={{ width: 200, height: ROW, flexShrink: 0, display: "flex", alignItems: "center", gap: 8, backgroundColor: index % 2 === 0 ? "#223344" : "#334455" }}
        >
          <span style={{ color: "#ffffff", fontSize: 13 }}>{`setting ${index}`}</span>
          <input
            ref={(instance) => {
              if (instance) nodes[index] = instance
            }}
            testId={`box-${index}`}
            type={kind}
            name={kind === "radio" ? `group-${index}` : undefined}
            style={{ outline: "2px solid #2563eb", outlineOffset: 3 }}
          />
        </div>
      ))}
    </div>
  )
}

function open(translate: boolean, props = {}) {
  const root = createTestRoot({ width: 300, height: 200 })
  const renderer = root.renderer
  renderer.clockPause()
  root.render(<Settings {...props} />)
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

function tick(renderer, by: number) {
  renderer.clockAdvance(VSYNC)
  renderer.advanceTime(VSYNC)
  renderer.nativeSimulateScrollWheel(120, 60, 0, by)
  renderer.dispatchNativeEvents()
  renderer.drawFrame()
}

function boxes(renderer) {
  const out: Record<string, unknown> = {}
  for (const element of renderer.findByType("div")) {
    const box = renderer.getElementBounds(element.id)
    if (box) out[String(element.id)] = box
  }
  return out
}

/** Down past two of the overscans a row is kept ready in, and back up. */
const WHEELS = [...Array.from({ length: 40 }, () => 60), ...Array.from({ length: 10 }, () => -110)]

function run(translate: boolean, props = {}) {
  const opened = open(translate, props)
  const renderer = opened.renderer
  try {
    tick(renderer, 4)
    tick(renderer, -4)
    const culledBefore = renderer.getCulledSubtreeCount()
    const frames = WHEELS.map((by) => {
      tick(renderer, by)
      return { boxes: boxes(renderer), offset: renderer.getScrollOffset(renderer.findByTestId("scroller").id), picture: picture(renderer) }
    })
    return {
      frames,
      culled: renderer.getCulledSubtreeCount() - culledBefore,
      mismatches: renderer.getRetainedCounters().mismatches,
      details: renderer.getRetentionMismatches(),
    }
  } finally {
    opened.unmount()
  }
}

describeNative("a settings page of rows with a checkbox", { timeout: TIMEOUT }, () => {
  for (const kind of ["checkbox", "radio"]) {
    it(`skips the ${kind} rows past the overscan, and draws every wheel step the same as with the translate off`, () => {
      const on = run(true, { kind })
      const off = run(false, { kind })
      expect(on.culled, "rows with a control are skipped").toBeGreaterThan(run(true, { kind: "text" }).culled)
      expect(on.frames).toEqual(off.frames)
      expect(on.mismatches, on.details.join("\n")).toBe(0)
      expect(on.frames.at(0).offset[1]).toBeGreaterThan(0)
    })
  }

  it("reaches the checkboxes by Tab in document order, the rows that are scrolled away included", () => {
    const opened = open(true)
    const renderer = opened.renderer
    try {
      const focused = () => renderer.getElement(renderer.getFocusedElementId())?.testId ?? null
      const order: Array<string | null> = []
      for (let step = 0; step < 14; step++) {
        renderer.simulateKeystrokes("Tab")
        order.push(focused())
      }
      expect(order).toEqual(Array.from({ length: 14 }, (_, index) => `box-${index}`))
      expect(renderer.getScrollOffset(renderer.findByTestId("scroller").id)[1]).toBeGreaterThan(ROW * 6)
      renderer.simulateKeystrokes("Shift+Tab")
      expect(focused()).toBe("box-12")
    } finally {
      opened.unmount()
    }
  })

  it("toggles the checkbox under the pointer after a scroll, and no other", () => {
    const nodes = {}
    const opened = open(true, { nodes })
    const renderer = opened.renderer
    try {
      for (let step = 0; step < 40; step++) tick(renderer, 60)
      for (let step = 0; step < 10; step++) tick(renderer, -110)
      const checked = () => Array.from({ length: COUNT }, (_, index) => index).filter((index) => nodes[index].checked)
      expect(checked()).toEqual([])
      const visible = Array.from({ length: COUNT }, (_, index) => index).find((index) => {
        const box = renderer.getElementBounds(renderer.findByTestId(`box-${index}`).id)
        return box.y > 0 && box.y + box.height < VIEWPORT
      })
      const box = renderer.getElementBounds(renderer.findByTestId(`box-${visible}`).id)
      renderer.nativeSimulateClick(box.x + box.width / 2, box.y + box.height / 2)
      renderer.flush()
      expect(checked()).toEqual([visible])
    } finally {
      opened.unmount()
    }
  })
})
