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

/** `svg`: rows whose circle transitions its `fill` when `tint` names the row, a transition on a shape, whose run is a bit on its `<svg>`. */
type Variant = "v3" | "v4" | "svg"
/** `flow`: rows in the flow of the scroller. `absolute`: TanStack Virtual's rows, absolute in a box as tall as all of them. */
type Layout = "flow" | "absolute"

const base = { width: 150, height: ROW, flexShrink: 0 }

function Row({
  index,
  variant,
  layout,
  log,
  transition,
  tinted,
}: {
  index: number
  variant: Variant
  layout: Layout
  log: (what: string) => void
  transition: boolean
  tinted: boolean
}) {
  const events = {
    onTransitionRun: (event) => log(`run ${index} ${event.propertyName}`),
    onTransitionEnd: (event) => log(`end ${index} ${event.propertyName}`),
  }
  const place = layout === "absolute" ? { position: "absolute", top: index * ROW } : {}
  if (variant === "svg") {
    return (
      <div testId={`row-${index}`} style={{ ...base, ...place, backgroundColor: "#445566" }}>
        <svg width={150} height={ROW}>
          <circle testId={`circle-${index}`} cx={50} cy={ROW / 2} r={15} fill={tinted ? "#ff0000" : "#223344"} style={{ transition: `fill ${DURATION}ms linear` }} />
        </svg>
      </div>
    )
  }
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
        backgroundColor: tinted ? "#335544" : "#223344",
        hover: { color: "#ff0000", backgroundColor: "#664422" },
        ...(transition
          ? { transitionProperty: V3_PROPERTY, transitionDuration: `${DURATION}ms`, transitionTimingFunction: "cubic-bezier(0.4, 0, 0.2, 1)" }
          : {}),
      }}
      {...events}
    >
      {`row-${index}`}
    </div>
  )
}

let heat!: () => void
let slide!: (first: number) => void
let tint!: (row: number | null) => void
let caption!: (text: string) => void

function Page({
  variant,
  layout,
  log,
  beside,
  bar,
  transition,
}: {
  variant: Variant
  layout: Layout
  log: (what: string) => void
  beside: boolean
  bar: boolean
  transition: boolean
}) {
  const [hot, setHot] = React.useState(false)
  const [first, setFirst] = React.useState(0)
  const [title, setTitle] = React.useState("a")
  const [tinted, setTinted] = React.useState<number | null>(null)
  tint = (row) => flushSync(() => setTinted(row))
  caption = (text) => flushSync(() => setTitle(text))
  heat = () => flushSync(() => setHot(true))
  slide = (next) => flushSync(() => setFirst(next))
  const rows = Array.from({ length: COUNT - first }, (_, at) => <Row key={first + at} index={first + at} variant={variant} layout={layout} log={log} transition={transition} tinted={tinted === first + at} />)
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

/** A display-link tick `ms` later with a wheel event of `by` in it at `x`, a column the rows do not reach, so the pointer is over no row. */
function tickBeside(renderer, by: number, ms = VSYNC) {
  renderer.clockAdvance(ms)
  renderer.advanceTime(ms)
  renderer.nativeSimulateScrollWheel(190, ROW_Y(1), 0, by)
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

function open(variant: Variant, mode: Mode, options: { layout?: Layout; beside?: boolean; bar?: boolean; transition?: boolean } = {}) {
  const events: string[] = []
  let step = 0
  const log = (what: string) => events.push(`${step} ${what}`)
  const root = createTestRoot({ width: 400, height: 200 })
  const renderer = root.renderer
  renderer.clockPause()
  root.render(<Page variant={variant} layout={options.layout ?? "flow"} log={log} beside={options.beside ?? false} bar={options.bar ?? false} transition={options.transition ?? true} />)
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

const unpatchable = (renderer): Record<string, number> => JSON.parse(renderer.getPatchCounters().unpatchable)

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

  const smooth = (mode: Mode, to = 120, ticks = 20) => {
    const { renderer, unmount, scroller, events } = open("v3", mode)
    try {
      const pictures: string[] = []
      const done = (label: string) => pictures.push(`${label} ${picture(renderer)}`)
      move(renderer, 1)
      tick(renderer, undefined)
      renderer.scrollTo(scroller, 0, to, "smooth")
      for (let index = 0; index < ticks; index++) {
        tick(renderer, undefined)
        done("smooth")
      }
      for (let index = 0; index < 8; index++) {
        tick(renderer, undefined)
        done("end")
      }
      return {
        pictures,
        events: [...events],
        offset: renderer.getScrollOffset(scroller),
        mismatches: renderer.getRetainedCounters().mismatches,
        unpatchable: JSON.parse(renderer.getPatchCounters().unpatchable),
      }
    } finally {
      unmount()
    }
  }

  // The smooth scroll takes the row that runs wholly out of the clip, and the hover follows the scroll at its end: the row the pointer left runs back.
  // A tick of a root wholly outside its clip is a frame built whole (`OutsideClip`), as it culls the root, so the verifier finds the logs equal.
  it("shows what patching off shows for a smooth scroll that starts in the run", () => {
    const on = smooth("on")
    const off = smooth("patch-off")
    sameAsOff(on, off, "patching off")
    expect(on.offset).toEqual(off.offset)
    expect(on.events).toEqual(off.events)
    expect(on.mismatches).toBe(0)
  })

  // Far enough for the row that ran to be wholly outside the clip when the pointer's hover moves off it: the tick that runs it back is declined,
  // counted without the verifier (which builds whole and counts more).
  it("declines the tick of the row that a smooth scroll took out of the clip while it runs back", () => {
    const on = smooth("on", 400, 40)
    sameAsOff(on, smooth("patch-off", 400, 40), "patching off")
    expect(on.offset).toEqual(smooth("patch-off", 400, 40).offset)
    expect(on.mismatches).toBe(0)
    if (!verifying) expect(on.unpatchable["Hover:OutsideClip"], "the run of the row outside the clip").toBeGreaterThanOrEqual(1)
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

  // A wheel step in the run takes its row wholly out of the clip (a frame built whole, which culls the row) and nothing else runs: the run
  // asks for no frames, so the next step would be a translate that brings the row back into view from its recording, mid-run, if the gate
  // did not hold it (`Retain::runs_outside_rows`). The pointer is over no row, so no hover starts another run that would hold the step.
  const asleep = (mode: Mode, layout: Layout, steps: [number, number][], variant: Variant = "v3") => {
    const { renderer, unmount, scroller, events } = open(variant, mode, { layout })
    try {
      const pictures: string[] = []
      const done = (label: string) => pictures.push(`${label} ${picture(renderer)}`)
      if (variant === "svg") {
        tint(1)
        renderer.dispatchNativeEvents()
        renderer.drawFrame()
      } else {
        move(renderer, 1)
      }
      tick(renderer, undefined)
      done("run")
      const before = counters(renderer)
      for (const [by, ms] of steps) {
        tickBeside(renderer, by, ms)
        done(`wheel ${by}`)
        tick(renderer, undefined)
        done("tick")
      }
      for (let index = 0; index < 16; index++) {
        tick(renderer, undefined)
        done("end")
      }
      const ended = counters(renderer)
      // The run is over and nothing holds the translate: the steps (the first of them is built whole, as after any run) are translates, with the row
      // still outside the clip where the steps left it, in "out and stay out".
      for (let index = 0; index < 6; index++) {
        tickBeside(renderer, 10)
        done("wheel after the run")
      }
      const after = counters(renderer)
      return {
        pictures,
        events: [...events],
        mismatches: renderer.getRetainedCounters().mismatches,
        outside: unpatchable(renderer)["Hover:OutsideClip"] ?? 0,
        translated: ended.translated - before.translated,
        translatedAfter: after.translated - ended.translated,
        clockAfter: after.clock - ended.clock,
      }
    } finally {
      unmount()
    }
  }

  const sleepSteps: Record<string, [number, number][]> = {
    "out and back at once": [[100, VSYNC], [-100, VSYNC]],
    "out, one tick, back": [[100, VSYNC], [-100, 2 * VSYNC]],
    "out, back a part, the rest": [[100, VSYNC], [-50, VSYNC], [-50, VSYNC]],
    "out and further out": [[100, VSYNC], [-30, VSYNC], [60, VSYNC], [-130, VSYNC]],
    "out and stay out": [[100, VSYNC]],
  }
  for (const layout of ["flow", "absolute"] as Layout[]) {
    for (const [name, steps] of Object.entries(sleepSteps)) {
      it(`shows what patching off and the translate off show for a run that sleeps in the scroller: ${name}, rows in the ${layout}`, () => {
        const on = asleep("on", layout, steps)
        sameAsOff(on, asleep("patch-off", layout, steps), "patching off")
        sameAsOff(on, asleep("translate-off", layout, steps), "the translate off")
        expect(on.events).toEqual(asleep("patch-off", layout, steps).events)
        expect(on.mismatches).toBe(0)
        // The steps are all within the run of 200 ms; the translate is back after it (the steps after are in `end`, which has no wheel).
        if (!verifying) {
          expect(on.translated, "no step in the run is a translate").toBe(0)
          expect(on.translatedAfter, "the steps after the run are translates again").toBeGreaterThanOrEqual(3)
          expect(on.clockAfter, "and held by no clock").toBe(0)
        }
      })
    }
  }

  // A shape's run is a bit on its `<svg>` while its state is under the shape's id: the run of a culled row is held by the shape, not by the host
  // (`Retain::runs_outside_rows`, which a unit test there fails without). The row is no patch root (an `<svg>` is no element a patch root may hold
  // a run of), so the `<svg>` is a unit, and a tick of it outside the clip is declined `OutsideClip` as a row's is (`plan_patch` asks units too).
  for (const layout of ["flow", "absolute"] as Layout[]) {
    for (const [name, steps] of Object.entries(sleepSteps)) {
      it(`shows what patching off and the translate off show for an svg shape's run that sleeps in the scroller: ${name}, rows in the ${layout}`, () => {
        const on = asleep("on", layout, steps, "svg")
        sameAsOff(on, asleep("patch-off", layout, steps, "svg"), "patching off")
        sameAsOff(on, asleep("translate-off", layout, steps, "svg"), "the translate off")
        expect(on.mismatches).toBe(0)
        if (!verifying) {
          expect(on.translated, "no step in the run is a translate").toBe(0)
          if (name === "out and stay out") expect(on.outside, "the ticks of the run outside the clip").toBeGreaterThanOrEqual(1)
        }
      })
    }
  }

  // The last tick of the run of an `<svg>` shape is a frame built whole whichever tick of the frames it is: the frame records the row that
  // holds the `<svg>` once nothing runs in it, which leaves the `<svg>`, a unit, no recording of its own to compare a patch with.
  for (const lag of [16, 32, 48, 64, 80]) {
    it(`ends the run of an svg shape in view as a frame built whole, ticks ${lag} ms in`, () => {
      const { renderer, unmount } = open("svg", "on")
      try {
        tint(1)
        renderer.dispatchNativeEvents()
        renderer.drawFrame()
        tick(renderer, undefined, lag)
        for (let index = 0; index < 20; index++) tick(renderer, undefined)
        expect(renderer.getRetainedCounters().mismatches).toBe(0)
        if (!verifying && lag === 48) expect(unpatchable(renderer).RunEnded, "the tick that ends the run").toBe(1)
      } finally {
        unmount()
      }
    })
  }

  it("runs a transition on the circle of the tinted row", () => {
    const { renderer, unmount } = open("svg", "on")
    try {
      tint(1)
      renderer.dispatchNativeEvents()
      renderer.drawFrame()
      tick(renderer, undefined)
      const circle = renderer.findByTestId("circle-1").id
      expect(renderer.getAnimations(circle).map((animation) => animation.transitionProperty)).toContain("fill")
    } finally {
      unmount()
    }
  })

  // A paused transition holds its value and its time: a translate does not leave it anywhere that a later instant would show otherwise.
  const paused = (mode: Mode) => {
    const { renderer, unmount, events } = open("v3", mode)
    try {
      const pictures: string[] = []
      const done = (label: string) => pictures.push(`${label} ${picture(renderer)}`)
      move(renderer, 1)
      tick(renderer, undefined)
      const row = renderer.findByTestId("row-1").id
      const running = renderer.getAnimations(row)
      for (const animation of running) renderer.pauseAnimation(animation.id)
      tick(renderer, undefined)
      done("paused")
      const before = counters(renderer)
      for (let index = 0; index < 8; index++) {
        tick(renderer, 2)
        done("wheel while paused")
      }
      const after = counters(renderer)
      return {
        pictures,
        events: [...events],
        paused: running.length,
        mismatches: renderer.getRetainedCounters().mismatches,
        translated: after.translated - before.translated,
        clock: after.clock - before.clock,
      }
    } finally {
      unmount()
    }
  }

  // Resumed after wheel steps that translated its row: a paused transition is no run in the build (`Dynamic::Transition` is set only for a time that
  // moves), so the row was recorded and translated, and the resume has to make it a run again whose frames are built at their instants.
  const resumed = (mode: Mode, resumeAfter = 5, firstBy: number | undefined = undefined) => {
    const { renderer, unmount, events } = open("v3", mode)
    try {
      const pictures: string[] = []
      const done = (label: string) => pictures.push(`${label} ${picture(renderer)}`)
      move(renderer, 1)
      tick(renderer, undefined)
      const row = renderer.findByTestId("row-1").id
      const running = renderer.getAnimations(row)
      for (const animation of running) renderer.pauseAnimation(animation.id)
      tick(renderer, undefined)
      done("paused")
      const before = counters(renderer)
      for (let index = 0; index < resumeAfter; index++) {
        tick(renderer, 2)
        done("wheel while paused")
      }
      const paused = counters(renderer)
      for (const animation of running) renderer.playAnimation(animation.id)
      done("resumed")
      const first = frames(renderer, () => {
        tick(renderer, firstBy)
        done("first frame after the resume")
      })
      const script: (number | undefined)[] = [undefined, 2, undefined, 2, -2, undefined, ...Array(14).fill(undefined)]
      const rest = frames(renderer, () => {
        for (const by of script) {
          tick(renderer, by)
          done(by === undefined ? "tick after the resume" : "wheel after the resume")
        }
      })
      const after = counters(renderer)
      return {
        pictures,
        events: [...events],
        running: running.length,
        first,
        rest,
        mismatches: renderer.getRetainedCounters().mismatches,
        translatedPaused: paused.translated - before.translated,
        translatedResumed: after.translated - paused.translated,
      }
    } finally {
      unmount()
    }
  }

  for (const [resumeAfter, firstBy] of [[1, undefined], [5, undefined], [5, 2]] as [number, number | undefined][]) {
    it(`shows what patching off and the translate off show for a transition resumed after ${resumeAfter} wheel steps that translated its row, ${firstBy === undefined ? "a tick" : "a wheel step"} first`, () => {
      const on = resumed("on", resumeAfter, firstBy)
      expect(on.running, "the hover started transitions to pause").toBeGreaterThanOrEqual(1)
      sameAsOff(on, resumed("patch-off", resumeAfter, firstBy), "patching off")
      sameAsOff(on, resumed("translate-off", resumeAfter, firstBy), "the translate off")
      expect(on.events).toEqual(resumed("patch-off", resumeAfter, firstBy).events)
      expect(on.events.filter((event) => event.includes("end ")).length, "the run ends").toBeGreaterThanOrEqual(1)
      const pictures = new Set(on.pictures.map((shot) => shot.split(" ").at(-1)))
      expect(pictures.size, "the colour moves with the run").toBeGreaterThanOrEqual(6)
      expect(on.mismatches).toBe(0)
      if (!verifying) {
        expect(on.translatedPaused, "the wheel steps while it is paused translate").toBeGreaterThanOrEqual(resumeAfter - 1)
        expect(on.first.painted, "the resume is a command, a frame built whole that finds the transition a run again").toBeGreaterThanOrEqual(1)
        expect(on.first.translated, "and no translate").toBe(0)
        expect(on.rest.clock, "the wheel steps of the resumed run are held").toBe(3)
        expect(on.translatedResumed, "and none of them a translate").toBe(0)
        expect(on.rest.patchedFrames, "the ticks of the run are patches again").toBeGreaterThanOrEqual(6)
      }
    })
  }

  it("translates the wheel steps while a transition is paused, and shows what patching off and the translate off show", () => {
    const on = paused("on")
    expect(on.paused, "the hover started transitions to pause").toBeGreaterThanOrEqual(1)
    sameAsOff(on, paused("patch-off"), "patching off")
    sameAsOff(on, paused("translate-off"), "the translate off")
    expect(on.mismatches).toBe(0)
    if (!verifying) {
      expect(on.translated, "a pause holds no step").toBeGreaterThanOrEqual(4)
      expect(on.clock).toBe(0)
    }
  })

  // gpui asks OutsideClip of a root beyond the overscan the scroller keeps recorded, which a few dozen pixels of scroll do not reach.
  const ROUNDS = 250

  // A wheel step with no run in the scroller is a translate: it moves the recordings of the rows without a build, and takes the row under the
  // pointer wholly out of the clip while its hover stays (a scroll does not recompute it). The pointer then moves off the row.
  const leaves = (transition: boolean, mode: Mode = "on") => {
    const { renderer, unmount, events } = open("v3", mode, { transition })
    try {
      move(renderer, 1)
      // The run of the hover ends, and the translate is back: the row is idle.
      for (let index = 0; index < 16; index++) tick(renderer, undefined)
      const scrolled = frames(renderer, () => {
        for (let index = 0; index < ROUNDS; index++) {
          tick(renderer, 2)
          tick(renderer, undefined)
        }
      })
      const left = frames(renderer, () => {
        renderer.nativeSimulateMouseMove(190, 100)
        renderer.dispatchNativeEvents()
        renderer.drawFrame()
      })

      const shown = picture(renderer)
      for (let index = 0; index < 16; index++) tick(renderer, undefined)
      return { scrolled, left, shown, end: picture(renderer), events: [...events], unpatchable: unpatchable(renderer), mismatches: renderer.getRetainedCounters().mismatches }
    } finally {
      unmount()
    }
  }

  // The counts are those of a run without the verifier, which builds a frame that replays rows a second time and shows that one; the
  // pictures and `mismatches` are checked in both.
  it("patches the hover that leaves an idle row translated outside the clip", () => {
    const idle = leaves(false)
    expect(idle.mismatches).toBe(0)
    expect(idle.shown).toBe(leaves(false, "patch-off").shown)
    if (!verifying) {
      expect(idle.scrolled.translated, "the row is taken out of the clip by translates").toBeGreaterThanOrEqual(40)
      expect(idle.left.patchedFrames, "the hover leaving the idle row is a patch").toBeGreaterThanOrEqual(1)
      expect(idle.left.painted).toBe(0)
      expect(idle.unpatchable["Hover:OutsideClip"] ?? 0).toBe(0)
    }
  })

  // The row declares a transition the leave starts. The row is a box root, which gpui does not ask `OutsideClip` of (it may lay out again,
  // `Window::lies_outside_its_clip`), so the leave and the ticks of its run are patches that paint the row where the scroll put it, outside
  // the clip: the picture, the transitions and the log (`mismatches`) are those of patching off. The decline itself is the one of the
  // smooth scroll above, whose rows are not box roots.
  it("shows what patching off shows for the hover that leaves a transitioning row translated outside the clip", () => {
    const runs = leaves(true)
    expect(runs.mismatches).toBe(0)
    const off = leaves(true, "patch-off")
    expect(runs.shown).toBe(off.shown)
    expect(runs.end).toBe(off.end)
    expect(runs.events).toEqual(off.events)
    if (!verifying) {
      expect(runs.scrolled.translated, "the row is taken out of the clip by translates").toBeGreaterThanOrEqual(40)
      expect(runs.left.patchedFrames, "the leave is a patch").toBeGreaterThanOrEqual(1)
    }
  })

  // A patch rewrites the recording of a row and its text layouts are new ones, which the translates that follow move: the next patch of
  // the row is compared with the layouts the rewrite made, however far the row has been moved since the frame built it.
  const patchedAfterTranslates = (mode: Mode) => {
    const { renderer, unmount } = open("v3", mode, { transition: false })
    try {
      const patches: number[] = []
      const roll = () => {
        for (let index = 0; index < ROUNDS; index++) {
          tick(renderer, 2)
          tick(renderer, undefined)
        }
      }
      move(renderer, 1)
      roll()
      for (const at of [{ x: 190, y: 100 }, { x: 50, y: 100 }, { x: 190, y: 100 }]) {
        patches.push(
          frames(renderer, () => {
            renderer.nativeSimulateMouseMove(at.x, at.y)
            renderer.dispatchNativeEvents()
            renderer.drawFrame()
          }).patchedFrames,
        )
        roll()
      }
      return { patches, shown: picture(renderer), mismatches: renderer.getRetainedCounters().mismatches }
    } finally {
      unmount()
    }
  }

  it("patches the hovers of rows whose recordings earlier patches rewrote and translates moved a long way", () => {
    const on = patchedAfterTranslates("on")
    expect(on.mismatches).toBe(0)
    expect(on.shown).toBe(patchedAfterTranslates("patch-off").shown)
    if (!verifying) expect(on.patches.every((count) => count >= 1), `patched frames of each hover: ${on.patches}`).toBe(true)
  })

  const commitTo = (transition: boolean) => {
    const { renderer, unmount } = open("v3", "on", { transition })
    try {
      if (transition) {
        move(renderer, 1)
        tick(renderer, undefined)
      }
      tickBeside(renderer, 200)
      for (let index = 0; index < 2; index++) tick(renderer, undefined)
      const committed = frames(renderer, () => {
        tint(1)
        renderer.dispatchNativeEvents()
        renderer.drawFrame()
      })
      return { committed, unpatchable: unpatchable(renderer), mismatches: renderer.getRetainedCounters().mismatches }
    } finally {
      unmount()
    }
  }

  // The row the commit restyles is wholly outside the clip: an idle one (a row of the overdraw that data updates) is a patch, one that runs is not.
  it("patches a commit to an idle row wholly outside the clip", () => {
    const idle = commitTo(false)
    expect(idle.mismatches).toBe(0)
    if (!verifying) {
      expect(idle.committed.patchedFrames).toBe(1)
      expect(idle.committed.painted).toBe(0)
      expect(idle.unpatchable["Commit:OutsideClip"] ?? 0).toBe(0)
    }
  })

  it("declines a commit to a row that runs wholly outside the clip", () => {
    const runs = commitTo(true)
    expect(runs.mismatches).toBe(0)
    if (!verifying) {
      expect(runs.unpatchable["Commit:OutsideClip"]).toBe(1)
      expect(runs.committed.patchedFrames).toBe(0)
    }
  })
})
