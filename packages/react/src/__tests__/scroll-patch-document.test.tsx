// @ts-nocheck
/**
 * A wheel over the document is a translate, as over a `div` scroller. `<html>` scrolls and its root stacking context is an anonymous
 * box around it (`viewport::root_context`), so gpui does not hold what the document holds as layered; the root is no longer unmovable;
 * and `<body>`, which the user agent style makes as big as the window and whose content reaches past it, is no root but the spine of
 * the page (`ElementBounds::overflows`), so the sections and cards below it are the roots. With sticky headers the header at the top
 * is built where it is by the translate (`runsRebuilt`), as in a `div` scroller. The picture, the boxes (`getBoundingClientRect` of the
 * stuck header included), what is under the points, the offset (`window.scrollY`) are what they are with the translate off
 * (`setScrollPatchEnabled(false)`).
 *
 * Sections of six cards of 40, each with a header of 20 at the top (`top: 0`, when `sticky`), in a window of 200.
 */

import fs from "fs"
import React from "react"
import { describe, expect, it } from "vitest"
import { document } from "@ghia/native/host"
import { createTestRoot, hasNativeTestRenderer } from "../testing"
import { SHOTS_DIR } from "./test-utils.js"

const describeNative = hasNativeTestRenderer ? describe : describe.skip
const verifying = process.env.GPUIX_RETAIN_VERIFY !== undefined
// Under the retention verifier a frame that replays roots is built a second time, whole, and that build is the frame shown: the
// cases that count translates skip there, and the pictures are compared (the verifier compares each translate with a build).
const unverified = it.skipIf(verifying)

const CARD = 40
const HEADER = 20
const CARDS = 6
const SECTIONS = 8
const TIMEOUT = 180_000
const VSYNC = 16

function Page(props: { sticky: boolean }) {
  return (
    <>
      {Array.from({ length: SECTIONS }, (_, section) => (
        <div key={section} testId={`section-${section}`}>
          <div
            testId={`header-${section}`}
            style={{
              ...(props.sticky ? { position: "sticky", top: 0 } : {}),
              height: HEADER,
              width: 160,
              backgroundColor: section % 2 === 0 ? "#2255aa" : "#aa5522",
              color: "#ffffff",
            }}
          >{`Section ${section}`}</div>
          {Array.from({ length: CARDS }, (_, card) => (
            <div
              key={card}
              testId={`card-${section}-${card}`}
              style={{ width: 150, height: CARD, flexShrink: 0, backgroundColor: (section + card) % 2 === 0 ? "#223344" : "#334455", color: "#ffffff" }}
            >{`Card ${section}.${card}`}</div>
          ))}
        </div>
      ))}
    </>
  )
}

function open(translate: boolean, sticky: boolean) {
  const root = createTestRoot({ width: 300, height: 200 })
  const renderer = root.renderer
  renderer.clockPause()
  root.render(<Page sticky={sticky} />)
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

/** A display-link tick `ms` later with a wheel event of `by` in it, and the frame it draws. */
function tick(renderer, by: number, x = 20, ms = VSYNC) {
  renderer.clockAdvance(ms)
  renderer.advanceTime(ms)
  renderer.nativeSimulateScrollWheel(x, 60, 0, by)
  renderer.dispatchNativeEvents()
  renderer.drawFrame()
}

let shots = 0
/** The frame that was drawn last as it is: `captureScreenshot` refreshes the window and would capture a frame built whole. */
function picture(renderer): string {
  const file = `${SHOTS_DIR}/scroll-patch-document-${process.pid}-${shots++}.png`
  fs.rmSync(file, { force: true })
  renderer.captureShownFrame(file)
  const bytes = fs.readFileSync(file)
  fs.rmSync(file, { force: true })
  return bytes.toString("base64")
}

function boxes(renderer) {
  const out: Record<string, unknown> = {}
  for (const element of renderer.findByType("div")) {
    const box = renderer.getElementBounds(element.id)
    if (box) out[String(element.id)] = box
  }
  return out
}

const scroll = (renderer) => renderer.getPatchCounters().scrollPatch

/** What a test observes of the page after a step. The headers are looked at by name: the stuck one is where the scroll leaves it. */
function seen(renderer, points: Array<[number, number]>) {
  const html = renderer.findByType("html")[0]
  const headers = Array.from({ length: SECTIONS }, (_, section) => renderer.getElementBounds(renderer.findByTestId(`header-${section}`).id))
  return {
    boxes: boxes(renderer),
    headers,
    scrollY: renderer.getScrollOffset(html.id)?.[1],
    under: points.map(([x, y]) => renderer.getElementsAt(x, y)),
    cursor: renderer.getCursor(),
    picture: picture(renderer),
  }
}

/** Down through the sections and back, then odd steps. */
const WHEELS = [...Array.from({ length: 70 }, () => 15), ...Array.from({ length: 70 }, () => -15), 7, 13, -9, 40, -25]

/** The steps run on a page with the translate on or off; each is seen after. */
function run(translate: boolean, sticky: boolean, steps: number[], points: Array<[number, number]>) {
  const opened = open(translate, sticky)
  const renderer = opened.renderer
  try {
    // A wheel and its way back record the roots and put them elsewhere.
    tick(renderer, 4)
    tick(renderer, -4)
    const warmed = scroll(renderer).patched
    const frames: unknown[] = []
    const translated: boolean[] = []
    for (const step of steps) {
      const before = scroll(renderer).patched
      tick(renderer, step)
      translated.push(scroll(renderer).patched > before)
      frames.push(seen(renderer, points))
    }
    return { frames, translated, counters: scroll(renderer), warmed, mismatches: renderer.getRetentionMismatches() }
  } finally {
    opened.unmount()
  }
}

/**
 * The canvas is painted by the root context (`viewport::root_context`), which a translate leaves where it is: a colour of the body fills the
 * window wherever the document is scrolled to, so it is no reason to hold a wheel step (`Canvas::has_layers` holds one only for layers).
 */
describeNative("a document with a colour for a canvas", { timeout: TIMEOUT }, () => {
  unverified("draws every wheel step as a translate, the same as the build", () => {
    const steps = Array.from({ length: 20 }, () => 15)
    // Set for each run: the colour does not survive the unmount of the window of the run before (the second run drew another canvas).
    const colourful = (translate: boolean) => {
      document.body.style.backgroundColor = "#552211"
      try {
        return run(translate, false, steps, [[20, 50]])
      } finally {
        document.body.style.backgroundColor = ""
      }
    }
    const on = colourful(true)
    const off = colourful(false)
    expect(on.translated, "every step is a translate").toEqual(steps.map(() => true))
    expect(Object.values(on.counters.applyDeclines).reduce((a, b) => a + b, 0)).toBe(0)
    expect(on.frames).toEqual(off.frames)
  })
})

describeNative.each([[false], [true]])("a document scrolled by a wheel, sticky headers: %s", { timeout: TIMEOUT }, (sticky) => {
  // The pointer at x = 20 is over the cards and, at the top, over the stuck header.
  const points: Array<[number, number]> = [[20, 5], [20, 10], [20, 50], [100, 99], [250, 60]]

  unverified("draws every wheel step as a translate, the same as the build", () => {
    const on = run(true, sticky, WHEELS, points)
    const off = run(false, sticky, WHEELS, points)
    expect(off.counters.frames).toBe(0)
    expect(on.counters.mispredicted).toBe(0)
    expect(on.translated, "every step is a translate").toEqual(WHEELS.map(() => true))
    expect(on.counters.patched - on.warmed).toBe(WHEELS.length)
    for (const cause of ["NotRelocatable.layered", "NotRelocatable.unrooted", "NotRelocatable.unmovable", "NotRelocatable.noRun"]) {
      expect(on.counters.held[cause], cause).toBe(0)
    }
    expect(Object.values(on.counters.applyDeclines).reduce((a, b) => a + b, 0)).toBe(0)
    // The header at the top is built where it is by the translate; the others are moved as they are.
    if (sticky) expect(on.counters.runsRebuilt).toBeGreaterThan(WHEELS.length / 2)
    // The picture, the boxes, the stuck header's `getBoundingClientRect`, what is under the points, the cursor and the offset.
    for (let step = 0; step < WHEELS.length; step++) {
      expect(on.frames[step].headers, `headers, step ${step}`).toEqual(off.frames[step].headers)
      expect(on.frames[step], `step ${step}`).toEqual(off.frames[step])
    }
  })

  it("draws the same pictures, boxes and hits as the build when the verifier compares every translate", () => {
    const on = run(true, sticky, WHEELS, points)
    const off = run(false, sticky, WHEELS, points)
    expect(on.counters.mispredicted).toBe(0)
    expect(on.mismatches.join("\n")).toBe("")
    expect(on.frames).toEqual(off.frames)
  })
})
