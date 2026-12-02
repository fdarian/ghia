// @ts-nocheck
/**
 * A card whose paragraph holds an atomic inline (an inline `<button>`, an `inline-block`) is skipped when it lies outside the clip,
 * as a card of plain text is (`Subtree::of_atomic`, `layout/cull.rs`): the paragraph vouches for the box of the text and the boxes of
 * its atomics and for what each atomic draws beyond its box, and what a box inside an atomic overflows is in the painted extent the
 * layout engine of the page reports for the text (zed `LeafOverflow`), since the atomic is laid out in an engine of the text's own.
 */

import fs from "fs"
import React from "react"
import { describe, expect, it } from "vitest"
import { createTestRoot, hasNativeTestRenderer } from "../testing"
import { readLogicalPixels, SHOTS_DIR } from "./test-utils.js"

const describeNative = hasNativeTestRenderer ? describe : describe.skip
const verifying = process.env.GPUIX_RETAIN_VERIFY !== undefined
const unverified = it.skipIf(verifying)
const TIMEOUT = 120_000
const RED = [255, 0, 0, 255]

let shots = 0
function picture(renderer): string {
  const file = `${SHOTS_DIR}/atomic-inline-cull-${process.pid}-${shots++}.png`
  fs.rmSync(file, { force: true })
  renderer.captureShownFrame(file)
  const bytes = fs.readFileSync(file)
  fs.rmSync(file, { force: true })
  return bytes.toString("base64")
}

function pixel(root, x: number, y: number) {
  const file = `${SHOTS_DIR}/atomic-inline-cull-${process.pid}-${shots++}.png`
  fs.rmSync(file, { force: true })
  root.renderer.captureScreenshot(file)
  const rgba = readLogicalPixels(file, root.renderer).at(x, y)
  fs.rmSync(file, { force: true })
  return rgba
}

describeNative("a paragraph with an atomic inline in a clip", { timeout: TIMEOUT }, () => {
  /** A box above the clip whose paragraph holds an inline-block with a child `childHeight` tall in a box 10 tall. */
  function probe(top: number, childHeight: number) {
    const root = createTestRoot({ width: 300, height: 300 })
    root.render(
      <div style={{ width: 200, height: 100, overflow: "hidden", backgroundColor: "#ffffff" }}>
        <div style={{ marginTop: top, height: 60, flexShrink: 0 }}>
          <div style={{ fontSize: 14 }}>
            text{" "}
            <div style={{ display: "inline-block", height: 10, width: 30 }}>
              <div style={{ height: childHeight, width: 30, backgroundColor: "#ff0000" }} />
            </div>
          </div>
        </div>
      </div>
    )
    root.renderer.flush()
    return root
  }

  for (const top of [-60, -30]) {
    it(`paints what a child of an inline-block overflows into the clip from a card at ${top}`, () => {
      const root = probe(top, 90)
      try {
        expect(pixel(root, 40, 20)).toEqual(RED)
      } finally {
        root.unmount()
      }
    })
  }

  it("still skips the card above the clip when nothing in its inline-block overflows", () => {
    const root = probe(-60, 10)
    try {
      expect(root.renderer.getCulledSubtreeCount()).toBeGreaterThan(0)
      expect(pixel(root, 40, 20)).not.toEqual(RED)
    } finally {
      root.unmount()
    }
  })
})

const CARD = 120
const VIEWPORT = 100
const COUNT = 40
const VSYNC = 16

/** `blocked`: a span with a background in the paragraph, which a card cannot be culled around. */
function Feed({ blocked = false }: { blocked?: boolean }) {
  return (
    <div testId="scroller" style={{ width: 200, height: VIEWPORT, overflowY: "auto", scrollbarWidth: "none" }}>
      {Array.from({ length: COUNT }, (_, index) => (
        <div
          key={index}
          testId={`card-${index}`}
          style={{ width: 150, height: CARD, flexShrink: 0, backgroundColor: index % 2 === 0 ? "#223344" : "#334455" }}
        >
          <p style={{ margin: 0, padding: 4, color: "#ffffff", fontSize: 13 }}>
            {`card ${index} with a button `}
            {blocked ? <span style={{ backgroundColor: "#ff0000" }}>x </span> : null}
            <button testId={`button-${index}`} style={{ display: "inline-block", backgroundColor: "#2563eb", color: "#ffffff" }}>
              go
            </button>
          </p>
        </div>
      ))}
    </div>
  )
}

function open(translate: boolean, blocked: boolean) {
  const root = createTestRoot({ width: 300, height: 200 })
  const renderer = root.renderer
  renderer.clockPause()
  root.render(<Feed blocked={blocked} />)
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
  renderer.nativeSimulateScrollWheel(180, 60, 0, by)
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

/** Down past two of the overscans a card is kept ready in, and back up. */
const WHEELS = [...Array.from({ length: 40 }, () => 40), ...Array.from({ length: 10 }, () => -90)]

function run(translate: boolean, blocked = false) {
  const opened = open(translate, blocked)
  const renderer = opened.renderer
  try {
    tick(renderer, 4)
    tick(renderer, -4)
    const culledBefore = renderer.getCulledSubtreeCount()
    const patchedBefore = renderer.getPatchCounters().scrollPatch.patched
    const frames = WHEELS.map((by) => {
      tick(renderer, by)
      return { boxes: boxes(renderer), offset: renderer.getScrollOffset(renderer.findByTestId("scroller").id), picture: picture(renderer) }
    })
    return {
      frames,
      culled: renderer.getCulledSubtreeCount() - culledBefore,
      patched: renderer.getPatchCounters().scrollPatch.patched - patchedBefore,
      mispredicted: renderer.getPatchCounters().scrollPatch.mispredicted,
      mismatches: renderer.getRetainedCounters().mismatches,
      details: renderer.getRetentionMismatches(),
    }
  } finally {
    opened.unmount()
  }
}

describeNative("a feed of cards with an inline button in a paragraph", { timeout: TIMEOUT }, () => {
  it("skips the cards past the overscan, and draws every wheel step the same as with the translate off", () => {
    const on = run(true)
    const off = run(false)
    expect(on.culled, "more cards are skipped than with a paragraph that cannot be").toBeGreaterThan(run(true, true).culled)
    expect(on.frames).toEqual(off.frames)
    expect(on.mispredicted).toBe(0)
    expect(on.mismatches, on.details.join("\n")).toBe(0)
    expect(on.frames.at(0).offset[1]).toBeGreaterThan(0)
  })

  unverified("moves the wheel steps of the cards that are kept as a translate", () => {
    expect(run(true).patched).toBeGreaterThan(0)
  })

  it("reaches the buttons by Tab in document order, the cards that are scrolled away included", () => {
    const opened = open(true, false)
    const renderer = opened.renderer
    try {
      const focused = () => renderer.getElement(renderer.getFocusedElementId())?.testId ?? null
      const order: Array<string | null> = []
      for (let step = 0; step < 12; step++) {
        renderer.simulateKeystrokes("Tab")
        order.push(focused())
      }
      expect(order).toEqual(Array.from({ length: 12 }, (_, index) => `button-${index}`))
      expect(renderer.getScrollOffset(renderer.findByTestId("scroller").id)[1]).toBeGreaterThan(CARD * 6)
      renderer.simulateKeystrokes("Shift+Tab")
      expect(focused()).toBe("button-10")
    } finally {
      opened.unmount()
    }
  })
})
