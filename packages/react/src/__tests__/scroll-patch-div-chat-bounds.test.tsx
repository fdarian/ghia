// @ts-nocheck
/**
 * A chat-like page: a scroller over one column of messages, each a row of an avatar and a bubble with two texts, nested a few boxes
 * deep. Every root of the scroller moves with a translate, the ones that are clipped away too, and what they wrote into the
 * registries moves with them (`TapeStore::shift`): after many translates the box of every element and the rects of every text,
 * the ones far outside the view included, are what they are with the translate off.
 */

import React from "react"
import { describe, expect, it } from "vitest"
import { createTestRoot, hasNativeTestRenderer } from "../testing"

const describeNative = hasNativeTestRenderer ? describe : describe.skip
const verifying = process.env.GPUIX_RETAIN_VERIFY !== undefined
const unverified = it.skipIf(verifying)

const MESSAGES = 70
const TIMEOUT = 120_000
const VSYNC = 16

function Message({ index }: { index: number }) {
  const words = "lorem ipsum dolor sit amet consectetur".split(" ")
  const body = Array.from({ length: 4 + (index % 7) * 3 }, (_, at) => words[(index + at) % words.length]).join(" ")
  return (
    <div testId={`message-${index}`} style={{ display: "flex", flexDirection: "row", gap: 6, padding: 4 }}>
      <div style={{ width: 20, height: 20, flexShrink: 0, borderRadius: 10, backgroundColor: "#2563eb" }} />
      <div style={{ display: "flex", flexDirection: "column", width: 150, padding: 4, backgroundColor: index % 2 === 0 ? "#223344" : "#334455" }}>
        <div style={{ color: "#ffffff", fontSize: 11 }}>{`sender ${index}`}</div>
        <div style={{ color: "#cccccc", fontSize: 12 }}>{body}</div>
      </div>
    </div>
  )
}

function Page() {
  return (
    <div testId="scroller" style={{ width: 240, height: 160, overflowY: "auto", scrollbarWidth: "none" }}>
      <div testId="column" style={{ display: "flex", flexDirection: "column", gap: 4 }}>
        {Array.from({ length: MESSAGES }, (_, index) => (
          <Message key={index} index={index} />
        ))}
      </div>
    </div>
  )
}

function open(translate: boolean) {
  const root = createTestRoot({ width: 300, height: 200 })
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

function seen(renderer) {
  const boxes: Record<string, unknown> = {}
  for (const element of renderer.findByType("div")) {
    boxes[String(element.id)] = renderer.getElementBounds(element.id)
  }
  const texts: Record<string, unknown> = {}
  for (const text of renderer.findByType("#text")) {
    texts[String(text.id)] = renderer.getTextRangeRects(text.id, 0, text.id, text.text.length)
  }
  return { boxes, texts, offset: renderer.getScrollOffset(renderer.findByTestId("scroller").id) }
}

function run(translate: boolean, steps: number[]) {
  const opened = open(translate)
  const renderer = opened.renderer
  try {
    tick(renderer, 4)
    tick(renderer, -4)
    const before = renderer.getPatchCounters().scrollPatch.patched
    const frames = steps.map((step) => {
      tick(renderer, step)
      return seen(renderer)
    })
    return { frames, patched: renderer.getPatchCounters().scrollPatch.patched - before }
  } finally {
    opened.unmount()
  }
}

describeNative("the registries of a chat page after many wheel translates", { timeout: TIMEOUT }, () => {
  const steps = [...Array.from({ length: 14 }, (_, at) => 5 + (at % 4) * 3), ...Array.from({ length: 6 }, () => -9), 11, 17, -6, 23, 3]

  unverified("hold the boxes and the text rects the build holds, for the messages in view and for the ones that are not", () => {
    const on = run(true, steps)
    const off = run(false, steps)
    expect(off.patched).toBe(0)
    expect(on.patched, "most steps are translates").toBeGreaterThan(steps.length / 2)
    expect(on.frames.at(-1).offset).toEqual(off.frames.at(-1).offset)
    expect(Object.keys(on.frames[0].texts).length).toBe(MESSAGES * 2)
    expect(on.frames).toEqual(off.frames)
  })
})
