// @ts-nocheck
/**
 * The rows of an `overflow: auto` `div` that transition a colour under the hover (Tailwind's `transition-colors`, in the shapes of v3
 * and v4): the hover on a row is a patch frame and each tick of the run is one. A scroll of the `div` moves what its roots recorded
 * without a build, and a recording of a row that runs is of the instant it was made, so nothing moves one while a row of the scroller
 * runs: a wheel step, a write of `scrollTop`, `scrollTo`, `scrollBy`, `scrollIntoView`, a smooth scroll, a drag of the thumb and a
 * commit that puts rows in and takes them out are frames built whole (`scrollPatch.reasons.Clock`) until the run ends, and the
 * translate is back after it. A row of a `<virtual-list>` is another case (`scroll-patch-hover-transition.test.tsx`): its translate
 * builds the row that runs again. The pictures, and the `transitionrun` and `transitionend` of each row at each step, are those of
 * the same steps with patching or the translate off.
 */

import fs from "fs"
import React from "react"
import { describe, expect, it } from "vitest"
import { flushSync } from "../index"
import { createTestRoot, hasNativeTestRenderer } from "../testing"
import { SHOTS_DIR } from "./test-utils.js"

const describeNative = hasNativeTestRenderer ? describe : describe.skip
// Under the retention verifier a frame that replays rows is built a second time, whole, and that build is the frame shown: the
// counts of translates and patches are not those of a run without it, and every case checks `mismatches`.
const verifying = process.env.GPUIX_RETAIN_VERIFY !== undefined
const unverified = it.skipIf(verifying)

const ROW = 40
/** The text above the rows, whose edit is a commit that lays the scroller out. */
const CAPTION = 20
const VIEWPORT = 160
const COUNT = 60
const VSYNC = 16
const DURATION = 200
const TIMEOUT = 120_000

const V4_PROPERTY =
  "color, background-color, border-color, outline-color, text-decoration-color, fill, stroke, --tw-gradient-from, --tw-gradient-via, --tw-gradient-to"
const V3_PROPERTY = "color, background-color, border-color, text-decoration-color, fill, stroke"

/** Tailwind v4's compiled `bg-slate-800 text-white hover:bg-orange-800 hover:text-red-500 transition-colors`, as it writes it. */
const TAILWIND_V4 = String.raw`
  @layer theme, base, components, utilities;
  @layer theme {
    :root, :host {
      --color-red-500: #ff0000;
      --color-orange-800: #664422;
      --color-slate-800: #223344;
      --color-white: #ffffff;
      --default-transition-duration: ${DURATION}ms;
      --default-transition-timing-function: cubic-bezier(0.4, 0, 0.2, 1);
    }
  }
  @layer utilities {
    .bg-slate-800 { background-color: var(--color-slate-800); }
    .text-white { color: var(--color-white); }
    .transition-colors {
      transition-property: ${V4_PROPERTY};
      transition-timing-function: var(--tw-ease, var(--default-transition-timing-function));
      transition-duration: var(--tw-duration, var(--default-transition-duration));
    }
    .hover\:bg-orange-800 { &:hover { @media (hover: hover) { background-color: var(--color-orange-800); } } }
    .hover\:text-red-500 { &:hover { @media (hover: hover) { color: var(--color-red-500); } } }
  }
`

type Variant = "v3" | "v4"
/** `flow`: rows in the flow of the scroller. `absolute`: TanStack Virtual's rows, absolute in a box as tall as all of them. */
type Layout = "flow" | "absolute"

const base = { width: 150, height: ROW, flexShrink: 0 }

function Row({ index, variant, layout, log }: { index: number; variant: Variant; layout: Layout; log: (what: string) => void }) {
  const events = {
    onTransitionRun: (event) => log(`run ${index} ${event.propertyName}`),
    onTransitionEnd: (event) => log(`end ${index} ${event.propertyName}`),
  }
  const place = layout === "absolute" ? { position: "absolute", top: index * ROW } : {}
  if (variant === "v4") {
    return (
      <div testId={`row-${index}`} className="bg-slate-800 text-white hover:bg-orange-800 hover:text-red-500 transition-colors" style={{ ...base, ...place }} {...events}>
        {`row-${index}`}
      </div>
    )
  }
  return (
    <div
      testId={`row-${index}`}
      style={{
        ...base,
        ...place,
        color: "#ffffff",
        backgroundColor: "#223344",
        hover: { color: "#ff0000", backgroundColor: "#664422" },
        transitionProperty: V3_PROPERTY,
        transitionDuration: `${DURATION}ms`,
        transitionTimingFunction: "cubic-bezier(0.4, 0, 0.2, 1)",
      }}
      {...events}
    >
      {`row-${index}`}
    </div>
  )
}

let heat!: () => void
let slide!: (first: number) => void
let caption!: (text: string) => void

function Page({ variant, layout, log, beside, bar }: { variant: Variant; layout: Layout; log: (what: string) => void; beside: boolean; bar: boolean }) {
  const [hot, setHot] = React.useState(false)
  const [first, setFirst] = React.useState(0)
  const [title, setTitle] = React.useState("a")
  caption = (text) => flushSync(() => setTitle(text))
  heat = () => flushSync(() => setHot(true))
  slide = (next) => flushSync(() => setFirst(next))
  const rows = Array.from({ length: COUNT - first }, (_, at) => <Row key={first + at} index={first + at} variant={variant} layout={layout} log={log} />)
  return (
    <div style={{ display: "flex", flexDirection: "column", width: 400, height: 200 }}>
      {variant === "v4" ? <style>{TAILWIND_V4}</style> : null}
      {beside ? (
        <div
          testId="beside"
          style={{ position: "absolute", left: 220, top: 40, width: 100, height: 40, backgroundColor: hot ? "#ff0000" : "#223344", transition: "background-color 150ms linear" }}
        />
      ) : null}
      <div testId="scroller" style={{ width: 200, height: VIEWPORT, overflow: "auto", flexDirection: "column", ...(bar ? {} : { scrollbarWidth: "none" }) }}>
        <div testId="caption" style={{ height: CAPTION, flexShrink: 0, overflow: "hidden" }}>{title}</div>
        {layout === "absolute" ? (
          <div testId="inner" style={{ position: "relative", width: "100%", height: COUNT * ROW }}>
            {rows}
          </div>
        ) : (
          rows
        )}
      </div>
    </div>
  )
}

const ROW_Y = (row: number) => CAPTION + row * ROW + 20

/** A display-link tick `ms` later with a wheel event of `by` in it, if any, and the frame it draws. */
function tick(renderer, by: number | undefined, ms = VSYNC) {
  renderer.clockAdvance(ms)
  renderer.advanceTime(ms)
  if (by !== undefined) renderer.nativeSimulateScrollWheel(100, ROW_Y(1), 0, by)
  renderer.dispatchNativeEvents()
  renderer.drawFrame()
}

/** The pointer leaves the scroller: the row it was over runs back, and a scroll does not move what is under it. */
function leave(renderer) {
  renderer.nativeSimulateMouseMove(300, 100)
  renderer.dispatchNativeEvents()
  renderer.drawFrame()
}

function move(renderer, row: number) {
  renderer.nativeSimulateMouseMove(50, ROW_Y(row))
  renderer.dispatchNativeEvents()
  renderer.drawFrame()
}

let shots = 0
function picture(renderer): string {
  const file = `${SHOTS_DIR}/scroll-patch-div-hover-transition-${process.pid}-${shots++}.png`
  fs.rmSync(file, { force: true })
  renderer.captureShownFrame(file)
  const bytes = fs.readFileSync(file)
  fs.rmSync(file, { force: true })
  return bytes.toString("base64")
}

type Mode = "on" | "patch-off" | "translate-off"

function open(variant: Variant, mode: Mode, options: { layout?: Layout; beside?: boolean; bar?: boolean } = {}) {
  const events: string[] = []
  let step = 0
  const log = (what: string) => events.push(`${step} ${what}`)
  const root = createTestRoot({ width: 400, height: 200 })
  const renderer = root.renderer
  renderer.clockPause()
  root.render(<Page variant={variant} layout={options.layout ?? "flow"} log={log} beside={options.beside ?? false} bar={options.bar ?? false} />)
  for (let frame = 0; frame < 3; frame++) {
    renderer.flush()
    renderer.dispatchNativeEvents()
  }
  renderer.setA11yActive(false)
  renderer.setInlineDraws(false)
  renderer.drawFrame()
  renderer.drawFrame()
  renderer.setPatchEnabled(mode !== "patch-off")
  renderer.setScrollPatchEnabled(mode !== "translate-off")
  // A wheel and its way back record the rows.
  tick(renderer, 4)
  tick(renderer, -4)
  tick(renderer, 1)
  events.length = 0
  const scroller = renderer.findByTestId("scroller").id
  return { ...root, renderer, events, scroller, next: () => step++ }
}

const sum = (reasons: string) => Object.values(JSON.parse(reasons)).reduce((a: number, b: number) => a + b, 0)

function counters(renderer) {
  const patches = renderer.getPatchCounters()
  return {
    patchedFrames: patches.patchedFrames,
    refused: sum(patches.declines) + sum(patches.unpatchable),
    painted: renderer.getPaintedFrameCount(),
    translated: patches.scrollPatch.patched,
    clock: patches.scrollPatch.reasons.Clock,
    mispredicted: patches.scrollPatch.mispredicted,
    applyDeclines: sum(JSON.stringify(patches.scrollPatch.applyDeclines)),
  }
}

function frames(renderer, step: () => void) {
  const before = counters(renderer)
  step()
  const after = counters(renderer)
  return Object.fromEntries(Object.keys(before).map((key) => [key, after[key] - before[key]]))
}

/** Hover, ticks, wheel steps in the run, the pointer across rows between wheel steps, the run's end, wheel steps after it. */
function script(variant: Variant, mode: Mode, layout: Layout) {
  const { renderer, unmount, events, next } = open(variant, mode, { layout })
  const pictures: string[] = []
  const done = (label: string) => {
    next()
    pictures.push(`${label} ${picture(renderer)}`)
  }
  try {
    move(renderer, 1)
    done("hover")
    for (let index = 0; index < 3; index++) {
      tick(renderer, undefined)
      done("tick")
    }
    for (let index = 0; index < 4; index++) {
      tick(renderer, 2)
      done("wheel in the run")
    }
    move(renderer, 2)
    done("hover across")
    for (let index = 0; index < 3; index++) {
      tick(renderer, 2)
      done("wheel in the second run")
    }
    move(renderer, 1)
    done("hover back")
    for (let index = 0; index < 16; index++) {
      tick(renderer, 1)
      done("wheel until the end")
    }
    for (let index = 0; index < 8; index++) {
      tick(renderer, undefined)
      done("after")
    }
    for (let index = 0; index < 4; index++) {
      tick(renderer, 3)
      done("wheel after the run")
    }
    renderer.dispatchNativeEvents()
    return { pictures, events: [...events], mismatches: renderer.getRetainedCounters().mismatches, counters: counters(renderer) }
  } finally {
    unmount()
  }
}

function sameAsOff(on: { pictures: string[] }, off: { pictures: string[] }, what: string) {
  expect(on.pictures.length).toBe(off.pictures.length)
  for (let index = 0; index < on.pictures.length; index++) {
    const label = on.pictures[index].split(" ").slice(0, -1).join(" ")
    expect(on.pictures[index] === off.pictures[index], `step ${index} (${label}) against ${what}`).toBe(true)
  }
}

describeNative("a row of a div scroller with a colour transition under the hover", { timeout: TIMEOUT }, () => {
  for (const layout of ["flow", "absolute"] as Layout[]) {
    for (const variant of ["v3", "v4"] as Variant[]) {
      unverified(`is a patched hover and patched ticks, a held scroll while it runs and a translate after it, with ${variant} rows in the ${layout}`, () => {
        const { renderer, unmount } = open(variant, "on", { layout })
        try {
          const hover = frames(renderer, () => move(renderer, 1))
          expect(hover.patchedFrames, "the hover").toBeGreaterThanOrEqual(1)
          // The rows that a wheel moved and that are lifted (TanStack's, absolute) are no root a hover patch paints (`Relocated`).
          if (layout === "flow") {
            expect(hover.painted, "no frame is built whole").toBe(0)
            expect(hover.refused).toBe(0)
          }

          const ticks = frames(renderer, () => {
            for (let index = 0; index < 3; index++) tick(renderer, undefined)
          })
          expect(ticks.patchedFrames, "each tick of the run").toBe(3)
          expect(ticks.painted).toBe(0)
          expect(ticks.refused).toBe(0)

          // A recording of the row that runs is of the instant it was made: the translate would show it there.
          const wheels = frames(renderer, () => {
            for (let index = 0; index < 4; index++) tick(renderer, 2)
          })
          expect(wheels.translated, "no wheel step in the run is a translate").toBe(0)
          expect(wheels.clock, "the clock holds the steps (the first of them moves the pointer, too)").toBeGreaterThanOrEqual(3)
          expect(wheels.painted, "each is a frame built whole").toBeGreaterThanOrEqual(4)

          const rest = frames(renderer, () => {
            for (let index = 0; index < 4; index++) tick(renderer, undefined)
          })
          expect(rest.patchedFrames, "the run goes on as patches after the frames built whole recorded the row").toBe(4)
          expect(rest.painted).toBe(0)
          expect(rest.refused).toBe(0)

          // The run is 200 ms: 12 ticks of 16 ms started it, the one that ends it is among these.
          const end = frames(renderer, () => {
            for (let index = 0; index < 4; index++) tick(renderer, undefined)
          })
          expect(end.painted, "the end of the run is a patch").toBe(0)
          const after = frames(renderer, () => {
            for (let index = 0; index < 6; index++) tick(renderer, 2)
          })
          // The frames built whole in the run recorded nothing for a scroller that moves (`NotRelocatable.unrooted` holds the first steps).
          expect(after.translated, "the translate is back when nothing runs").toBeGreaterThanOrEqual(3)
          expect(after.clock).toBe(0)
          expect(after.mispredicted).toBe(0)
          expect(after.applyDeclines).toBe(0)
          expect(renderer.getRetainedCounters().mismatches).toBe(0)
        } finally {
          unmount()
        }
      })

      it(`shows at every step what patching off and the translate off show, with ${variant} rows in the ${layout}`, () => {
        const on = script(variant, "on", layout)
        sameAsOff(on, script(variant, "patch-off", layout), "patching off")
        sameAsOff(on, script(variant, "translate-off", layout), "the translate off")
        expect(on.mismatches).toBe(0)
      })

      it(`runs and ends the transitions at the same steps as with patching or the translate off, with ${variant} rows in the ${layout}`, () => {
        const on = script(variant, "on", layout)
        const patchOff = script(variant, "patch-off", layout)
        expect(patchOff.events.length, "the runs are noted").toBeGreaterThan(2)
        expect(on.events).toEqual(patchOff.events)
        expect(on.events).toEqual(script(variant, "translate-off", layout).events)
      })
    }
  }

  unverified("translates the wheel steps that no run is in and holds the rest of the script", () => {
    const on = script("v3", "on", "flow")
    // 4 + 3 steps in a run, then 16 steps while the second run and the hover back go on, then the steps after the end of it.
    expect(on.counters.clock, "the steps of the runs are held").toBeGreaterThanOrEqual(7)
    expect(on.counters.translated, "the steps after the runs are translates").toBeGreaterThanOrEqual(4)
    expect(on.counters.mispredicted).toBe(0)
    expect(on.counters.applyDeclines).toBe(0)
  })

  it("keeps the box of the row that runs where the scroll puts it", () => {
    const boxes = (mode: Mode) => {
      const { renderer, unmount } = open("v3", mode)
      try {
        const box = () => renderer.getElementBounds(renderer.findByTestId("row-1").id)?.y ?? null
        move(renderer, 1)
        const found: (number | null)[] = [box()]
        for (const by of [2, undefined, undefined, 2, 2, 2, 2]) {
          tick(renderer, by)
          found.push(box())
        }
        return found
      } finally {
        unmount()
      }
    }
    const on = boxes("on")
    expect(on.every((box) => box !== null), "the row has a box after each step").toBe(true)
    expect(on).toEqual(boxes("translate-off"))
  })

  unverified("holds the translate for a transition beside the scroller as it does for one in it", () => {
    const { renderer, unmount } = open("v3", "on", { beside: true })
    try {
      heat()
      const held = frames(renderer, () => {
        for (let index = 0; index < 4; index++) tick(renderer, 2)
      })
      expect(held.clock, "a transition outside the rows").toBeGreaterThanOrEqual(1)
      expect(held.translated).toBe(0)
    } finally {
      unmount()
    }
  })

  // What moves a scroller besides a wheel: every write goes through the same classification, and each is a frame built whole while a row runs.
  const writes: Record<string, (renderer, scroller: number) => void> = {
    "a write of scrollTop": (renderer, scroller) => renderer.scrollTo(scroller, 0, 50),
    "scrollTo with an offset past the first": (renderer, scroller) => renderer.scrollTo(scroller, 0, 130),
    "scrollIntoView of a row below": (renderer) => renderer.scrollIntoView(renderer.findByTestId("row-9").id, "start", "nearest"),
    "scrollIntoView centering a row": (renderer) => renderer.scrollIntoView(renderer.findByTestId("row-7").id, "center", "nearest"),
  }
  for (const [name, write] of Object.entries(writes)) {
    for (const layout of ["flow", "absolute"] as Layout[]) {
      const played = (mode: Mode) => {
        const { renderer, unmount, scroller, events } = open("v3", mode, { layout })
        try {
          const pictures: string[] = []
          const done = (label: string) => pictures.push(`${label} ${picture(renderer)}`)
          move(renderer, 1)
          tick(renderer, undefined)
          done("run")
          write(renderer, scroller)
          renderer.dispatchNativeEvents()
          renderer.drawFrame()
          done("written")
          for (let index = 0; index < 4; index++) {
            tick(renderer, undefined)
            done("tick")
          }
          write(renderer, scroller)
          tick(renderer, 2)
          done("wheel after a write")
          for (let index = 0; index < 14; index++) {
            tick(renderer, undefined)
            done("end")
          }
          renderer.scrollTo(scroller, 0, 20)
          renderer.dispatchNativeEvents()
          renderer.drawFrame()
          done("after the run")
          return { pictures, events: [...events], offset: renderer.getScrollOffset(scroller), mismatches: renderer.getRetainedCounters().mismatches, counters: counters(renderer) }
        } finally {
          unmount()
        }
      }

      it(`shows what patching off shows for ${name} in the run, rows in the ${layout}`, () => {
        const on = played("on")
        const off = played("patch-off")
        sameAsOff(on, off, "patching off")
        expect(on.offset).toEqual(off.offset)
        expect(on.events).toEqual(off.events)
        expect(on.mismatches).toBe(0)
      })

      // A write of a `div` is no translate, run or not (it notifies with `notify_scroll_only`, and the frame that follows is built whole), so no
      // recording of the row that runs is moved by one: the frame builds the row, which a root that runs is always found in the spine of.
      unverified(`draws ${name} in the run as a frame built whole, rows in the ${layout}`, () => {
        const { renderer, unmount, scroller } = open("v3", "on", { layout })
        try {
          move(renderer, 1)
          tick(renderer, undefined)
          leave(renderer)
          tick(renderer, undefined)
          const written = frames(renderer, () => {
            write(renderer, scroller)
            renderer.dispatchNativeEvents()
            renderer.drawFrame()
          })
          expect(written.translated, "not a translate").toBe(0)
          expect(written.painted, "a frame built whole").toBeGreaterThanOrEqual(1)
          for (let index = 0; index < 3; index++) tick(renderer, undefined)
          expect(renderer.getRetainedCounters().mismatches).toBe(0)
        } finally {
          unmount()
        }
      })
    }
  }

  // A commit that edits the text in the scroller lays it out again: the patch of the scroller (an anchor) builds the rows, the one that runs among them.
  const edited = (mode: Mode, layout: Layout) => {
    const { renderer, unmount, scroller, events } = open("v3", mode, { layout })
    try {
      const pictures: string[] = []
      const done = (label: string) => pictures.push(`${label} ${picture(renderer)}`)
      move(renderer, 1)
      for (let index = 0; index < 3; index++) tick(renderer, undefined)
      done("run")
      caption("a longer caption")
      renderer.dispatchNativeEvents()
      renderer.drawFrame()
      done("edited")
      for (let index = 0; index < 4; index++) {
        tick(renderer, undefined)
        done("tick")
      }
      caption("b")
      tick(renderer, 2)
      done("edited with a wheel step")
      for (let index = 0; index < 14; index++) {
        tick(renderer, undefined)
        done("end")
      }
      caption("c")
      tick(renderer, 2)
      done("edited after the run")
      return { pictures, events: [...events], offset: renderer.getScrollOffset(scroller), mismatches: renderer.getRetainedCounters().mismatches }
    } finally {
      unmount()
    }
  }

  for (const layout of ["flow", "absolute"] as Layout[]) {
    it(`shows what patching off shows for an edit of the text in the scroller in the run, rows in the ${layout}`, () => {
      const on = edited("on", layout)
      const off = edited("patch-off", layout)
      sameAsOff(on, off, "patching off")
      expect(on.offset).toEqual(off.offset)
      expect(on.events).toEqual(off.events)
      expect(on.mismatches).toBe(0)
    })
  }

  const smooth = (mode: Mode) => {
    const { renderer, unmount, scroller, events } = open("v3", mode)
    try {
      const pictures: string[] = []
      const done = (label: string) => pictures.push(`${label} ${picture(renderer)}`)
      move(renderer, 1)
      tick(renderer, undefined)
      renderer.scrollTo(scroller, 0, 120, "smooth")
      for (let index = 0; index < 20; index++) {
        tick(renderer, undefined)
        done("smooth")
      }
      for (let index = 0; index < 8; index++) {
        tick(renderer, undefined)
        done("end")
      }
      return { pictures, events: [...events], offset: renderer.getScrollOffset(scroller), mismatches: renderer.getRetainedCounters().mismatches }
    } finally {
      unmount()
    }
  }

  // The smooth scroll takes the row that runs wholly out of the clip, and the hover follows the scroll at its end: the row the pointer left runs back, a
  // tick of it is a patch, and it paints a quad that the clip hides, which a frame built whole leaves out of its operations. The pictures are the same;
  // the verifier compares the operation log of a root outside its clip (it does so for a root painted in its region), so it skips here.
  unverified("shows what patching off shows for a smooth scroll that starts in the run", () => {
    const on = smooth("on")
    const off = smooth("patch-off")
    sameAsOff(on, off, "patching off")
    expect(on.offset).toEqual(off.offset)
    expect(on.events).toEqual(off.events)
    expect(on.mismatches).toBe(0)
  })

  // The thumb of a classic bar: dragging it writes the offset every move.
  const dragged = (mode: Mode) => {
    const { renderer, unmount, scroller, events } = open("v3", mode, { bar: true })
    try {
      renderer.setScrollbarStyle("classic")
      tick(renderer, undefined)
      const pictures: string[] = []
      const done = (label: string) => pictures.push(`${label} ${picture(renderer)}`)
      move(renderer, 1)
      tick(renderer, undefined)
      done("run")
      renderer.nativeSimulateMouseMove(193, 10)
      renderer.nativeSimulateMouseDown(193, 10)
      for (const y of [20, 35, 50]) {
        renderer.nativeSimulateMouseMove(193, y)
        renderer.dispatchNativeEvents()
        renderer.drawFrame()
        done("dragged")
        tick(renderer, undefined)
        done("tick")
      }
      renderer.nativeSimulateMouseUp(193, 50)
      for (let index = 0; index < 16; index++) {
        tick(renderer, undefined)
        done("end")
      }
      return { pictures, events: [...events], offset: renderer.getScrollOffset(scroller), mismatches: renderer.getRetainedCounters().mismatches }
    } finally {
      unmount()
    }
  }

  it("shows what patching off shows for a drag of the thumb in the run", () => {
    const on = dragged("on")
    const off = dragged("patch-off")
    sameAsOff(on, off, "patching off")
    expect(on.offset).toEqual(off.offset)
    expect(on.offset[1], "the thumb moved the scroller").toBeGreaterThan(0)
    expect(on.mismatches).toBe(0)
  })

  // TanStack Virtual's commit: rows that left the window are taken out, rows that enter are put in, with the wheel step in the same draw.
  const membership = (mode: Mode) => {
    const { renderer, unmount, scroller, events } = open("v3", mode, { layout: "absolute" })
    try {
      const pictures: string[] = []
      const done = (label: string) => pictures.push(`${label} ${picture(renderer)}`)
      move(renderer, 2)
      tick(renderer, undefined)
      done("run")
      slide(1)
      tick(renderer, 2)
      done("a row taken out with a wheel step")
      slide(2)
      renderer.dispatchNativeEvents()
      renderer.drawFrame()
      done("a row taken out")
      for (let index = 0; index < 14; index++) {
        tick(renderer, undefined)
        done("end")
      }
      slide(0)
      tick(renderer, 2)
      done("rows put in with a wheel step after the run")
      slide(3)
      tick(renderer, 2)
      done("rows taken out with a wheel step after the run")
      return { pictures, events: [...events], offset: renderer.getScrollOffset(scroller), mismatches: renderer.getRetainedCounters().mismatches }
    } finally {
      unmount()
    }
  }

  it("shows what patching off shows for rows taken out of and put in the scroller in the run, with and without a wheel step", () => {
    const on = membership("on")
    const off = membership("patch-off")
    sameAsOff(on, off, "patching off")
    expect(on.offset).toEqual(off.offset)
    expect(on.events).toEqual(off.events)
    expect(on.mismatches).toBe(0)
  })
})
