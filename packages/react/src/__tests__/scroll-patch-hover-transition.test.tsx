// @ts-nocheck
/**
 * The rows of a `<virtual-list>` that transition a colour under the hover (Tailwind's `transition-colors`, in the shapes of v3 and
 * v4): the hover on a row is a patch frame and each tick of the run is one, and a wheel step while the run goes on is a
 * translate that builds the row that runs again where it puts it, at the instant of the draw, instead of moving a recording of the
 * paint before it. What runs beside the rows still holds the translate (`reasons.Clock`). The pictures, and the `transitionrun`
 * and `transitionend` of each row at each step, are those of the same steps with patching or the translate off.
 */

import fs from "fs"
import React from "react"
import { describe, expect, it } from "vitest"
import { defineKeyframes, flushSync } from "../index"
import { createTestRoot, hasNativeTestRenderer } from "../testing"
import { SHOTS_DIR } from "./test-utils.js"

const describeNative = hasNativeTestRenderer ? describe : describe.skip
// Under the retention verifier a frame that replays rows is built a second time, whole, and that build is the frame shown: its
// rows are built, not replayed, so the counts of translates and patches are not those of a run without it.
const verifying = process.env.GPUIX_RETAIN_VERIFY !== undefined
const unverified = it.skipIf(verifying)

const ROW = 40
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

const base = { width: 150, height: ROW, flexShrink: 0 }

function Row({ index, variant, log }: { index: number; variant: Variant; log: (what: string) => void }) {
  const events = {
    onTransitionRun: (event) => log(`run ${index} ${event.propertyName}`),
    onTransitionEnd: (event) => log(`end ${index} ${event.propertyName}`),
  }
  if (variant === "v4") {
    return (
      <div testId={`row-${index}`} className="bg-slate-800 text-white hover:bg-orange-800 hover:text-red-500 transition-colors" style={base} {...events}>
        {`row-${index}`}
      </div>
    )
  }
  return (
    <div
      testId={`row-${index}`}
      style={{
        ...base,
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

function Page({ variant, log, beside }: { variant: Variant; log: (what: string) => void; beside: boolean }) {
  const [hot, setHot] = React.useState(false)
  heat = () => flushSync(() => setHot(true))
  return (
    <div style={{ display: "flex", flexDirection: "column", width: 400, height: 200 }}>
      {variant === "v4" ? <style>{TAILWIND_V4}</style> : null}
      {beside ? (
        <div
          testId="beside"
          style={{ position: "absolute", left: 220, top: 40, width: 100, height: 40, backgroundColor: hot ? "#ff0000" : "#223344", transition: "background-color 150ms linear" }}
        />
      ) : null}
      <virtual-list testId="list" itemCount={COUNT} estimatedItemHeight={ROW} overdraw={0} style={{ width: 200, height: VIEWPORT, scrollbarWidth: "none" }}>
        {Array.from({ length: COUNT }, (_, index) => (
          <Row key={index} index={index} variant={variant} log={log} />
        ))}
      </virtual-list>
    </div>
  )
}

let heat!: () => void
const ROW_Y = (row: number) => row * ROW + 20

/** A display-link tick `ms` later with a wheel event of `by` in it, if any, and the frame it draws. */
function tick(renderer, by: number | undefined, ms = VSYNC) {
  renderer.clockAdvance(ms)
  renderer.advanceTime(ms)
  if (by !== undefined) renderer.nativeSimulateScrollWheel(100, ROW_Y(1), 0, by)
  renderer.dispatchNativeEvents()
  renderer.drawFrame()
  if (process.env.DEBUG_HOVER === "tick") {
    const scroll = renderer.getPatchCounters().scrollPatch
    console.log("tick", by, "translated", scroll.patched, "apply", JSON.stringify(Object.fromEntries(Object.entries(scroll.applyDeclines).filter(([, n]) => n))), "reasons", JSON.stringify(Object.fromEntries(Object.entries(scroll.reasons).filter(([, n]) => n))))
  }
}

function move(renderer, row: number) {
  renderer.nativeSimulateMouseMove(50, ROW_Y(row))
  renderer.dispatchNativeEvents()
  renderer.drawFrame()
}

let shots = 0
function picture(renderer): string {
  const file = `${SHOTS_DIR}/scroll-patch-hover-transition-${process.pid}-${shots++}.png`
  fs.rmSync(file, { force: true })
  renderer.captureShownFrame(file)
  const bytes = fs.readFileSync(file)
  fs.rmSync(file, { force: true })
  return bytes.toString("base64")
}

type Mode = "on" | "patch-off" | "translate-off"

function open(variant: Variant, mode: Mode, beside = false) {
  const events: string[] = []
  let step = 0
  const log = (what: string) => events.push(`${step} ${what}`)
  const root = createTestRoot({ width: 400, height: 200 })
  const renderer = root.renderer
  renderer.clockPause()
  root.render(<Page variant={variant} log={log} beside={beside} />)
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
  return { ...root, renderer, events, next: () => step++ }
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
    rebuilt: patches.scrollPatch.rowsRebuilt,
  }
}

function frames(renderer, step: () => void) {
  const before = counters(renderer)
  step()
  const after = counters(renderer)
  const delta = Object.fromEntries(Object.keys(before).map((key) => [key, after[key] - before[key]]))
  if (process.env.DEBUG_HOVER) {
    const patches = renderer.getPatchCounters()
    console.log(JSON.stringify(delta), patches.declines, patches.unpatchable, JSON.stringify(patches.scrollPatch.reasons), JSON.stringify(patches.scrollPatch.applyDeclines))
  }
  return delta
}

/** Hover, ticks, wheel steps in the run, the pointer across rows between wheel steps, a run that ends in the scroll. */
function script(variant: Variant, mode: Mode, beside = false) {
  const { renderer, unmount, events, next } = open(variant, mode, beside)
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
    renderer.dispatchNativeEvents()
    return { pictures, events: [...events], mismatches: renderer.getRetainedCounters().mismatches, counters: counters(renderer) }
  } finally {
    unmount()
  }
}

describeNative("a row of a list with a colour transition under the hover", { timeout: TIMEOUT }, () => {
  for (const variant of ["v3", "v4"] as Variant[]) {
    unverified(`is a patched hover, patched ticks, and translates with the row that runs built again, with ${variant}`, () => {
      const { renderer, unmount } = open(variant, "on")
      try {
        const hover = frames(renderer, () => move(renderer, 1))
        expect(hover.patchedFrames, "the hover").toBeGreaterThanOrEqual(1)
        expect(hover.painted, "no frame is built whole").toBe(0)
        expect(hover.refused).toBe(0)

        const ticks = frames(renderer, () => {
          for (let index = 0; index < 3; index++) tick(renderer, undefined)
        })
        expect(ticks.patchedFrames, "each tick of the run").toBe(3)
        expect(ticks.painted).toBe(0)
        expect(ticks.refused).toBe(0)

        const wheels = frames(renderer, () => {
          for (let index = 0; index < 4; index++) tick(renderer, 2)
        })
        expect(wheels.translated, "each wheel step is a translate").toBe(4)
        expect(wheels.clock, "the run does not hold it").toBe(0)
        expect(wheels.painted, "no frame is built whole").toBe(0)
        expect(wheels.applyDeclines).toBe(0)
        expect(wheels.mispredicted).toBe(0)
        expect(wheels.refused).toBe(0)
        expect(wheels.patchedFrames, "the ticks of the run are patches too").toBeGreaterThanOrEqual(4)
        // A translate that moved the recording of the row that runs would count none: the rows that stay and fit are moved.
        expect(wheels.rebuilt, "the row that runs is built again in each").toBeGreaterThanOrEqual(4)
        expect(renderer.getRetainedCounters().mismatches).toBe(0)
      } finally {
        unmount()
      }
    })

    it(`shows at every step what patching off and the translate off show, with ${variant}`, () => {
      const on = script(variant, "on")
      const patchOff = script(variant, "patch-off")
      const translateOff = script(variant, "translate-off")
      expect(on.pictures.length).toBe(patchOff.pictures.length)
      for (let index = 0; index < on.pictures.length; index++) {
        const label = on.pictures[index].split(" ").slice(0, -1).join(" ")
        expect(on.pictures[index] === patchOff.pictures[index], `step ${index} (${label}) against patching off`).toBe(true)
        expect(on.pictures[index] === translateOff.pictures[index], `step ${index} (${label}) against the translate off`).toBe(true)
      }
      expect(on.mismatches).toBe(0)
    })

    it(`runs and ends the transitions at the same steps as with patching or the translate off, with ${variant}`, () => {
      const on = script(variant, "on")
      const patchOff = script(variant, "patch-off")
      const translateOff = script(variant, "translate-off")
      expect(patchOff.events.length, "the runs are noted").toBeGreaterThan(2)
      expect(on.events).toEqual(patchOff.events)
      expect(on.events).toEqual(translateOff.events)
    })

    unverified(`translates every wheel step of the whole script but the two with the pointer moved, with ${variant}`, () => {
      const on = script(variant, "on")
      // 4 + 3 + 16 wheel steps; the pointer moved in the draw of the first wheel step after each of two crossings (`Hover`).
      expect(on.counters.translated).toBeGreaterThanOrEqual(21)
      expect(on.counters.clock, "the run does not hold a translate").toBe(0)
      expect(on.counters.mispredicted).toBe(0)
      expect(on.counters.applyDeclines).toBe(0)
    })
  }

  // A paused transition holds its value and is no run in the build, so a row of the list that holds one is built and translated as an idle row; the
  // resume has to make it a run again, which the translates after it build at their instants.
  const resumed = (variant: Variant, mode: Mode) => {
    const { renderer, unmount, events } = open(variant, mode)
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
      for (let index = 0; index < 5; index++) {
        tick(renderer, 2)
        done("wheel while paused")
      }
      for (const animation of running) renderer.playAnimation(animation.id)
      done("resumed")
      for (const by of [undefined, 2, undefined, 2, -2, undefined, ...Array(14).fill(undefined)]) {
        tick(renderer, by)
        done(by === undefined ? "tick after the resume" : "wheel after the resume")
      }
      return { pictures, events: [...events], running: running.length, mismatches: renderer.getRetainedCounters().mismatches }
    } finally {
      unmount()
    }
  }

  for (const variant of ["v3", "v4"] as Variant[]) {
    it(`shows what patching off and the translate off show for a paused transition of a row, resumed after wheel steps, with ${variant}`, () => {
      const on = resumed(variant, "on")
      expect(on.running, "the hover started transitions to pause").toBeGreaterThanOrEqual(1)
      for (const mode of ["patch-off", "translate-off"] as Mode[]) {
        const off = resumed(variant, mode)
        expect(on.pictures.length).toBe(off.pictures.length)
        for (let index = 0; index < on.pictures.length; index++) {
          const label = on.pictures[index].split(" ").slice(0, -1).join(" ")
          expect(on.pictures[index] === off.pictures[index], `step ${index} (${label}) against ${mode}`).toBe(true)
        }
        expect(on.events).toEqual(off.events)
      }
      expect(on.events.filter((event) => event.includes("end ")).length, "the run ends").toBeGreaterThanOrEqual(1)
      expect(new Set(on.pictures.map((shot) => shot.split(" ").at(-1))).size, "the colour moves with the run").toBeGreaterThanOrEqual(6)
      expect(on.mismatches).toBe(0)
    })
  }

  it("keeps the box of the row that runs where the scroll puts it", () => {
    const boxes = (mode: Mode) => {
      const { renderer, unmount } = open("v3", mode)
      try {
        const box = () => renderer.getElementBounds(renderer.findByTestId("row-1").id)?.y ?? null
        move(renderer, 1)
        const found: (number | null)[] = [box()]
        // Each wheel step builds the row again, one after another and with ticks of the run between them.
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

  unverified("still holds the translate for a transition beside the list", () => {
    const { renderer, unmount } = open("v3", "on", true)
    try {
      move(renderer, 1)
      heat()
      const held = frames(renderer, () => {
        for (let index = 0; index < 4; index++) tick(renderer, 2)
      })
      expect(held.clock, "a transition outside the rows").toBeGreaterThanOrEqual(1)
    } finally {
      unmount()
    }
  })
})

defineKeyframes("overdraw-pulse", { from: { backgroundColor: "#223344" }, to: { backgroundColor: "#664422" } })

const OVERDRAW = 80
/** The first row of the list that animates: row 7 is the one the wheel step below brings into the overdraw and no further. */
const ANIMATED_FROM = 7

let poke!: () => void

/** A list whose rows from `ANIMATED_FROM` on run a keyframe animation forever, and a box beside it that a commit can change. */
function Animated() {
  const [poked, setPoked] = React.useState(0)
  poke = () => flushSync(() => setPoked((count) => count + 1))
  return (
    <div style={{ display: "flex", flexDirection: "column", width: 400, height: 200 }}>
      <div style={{ position: "absolute", left: 220, top: 40, width: 10, height: 10, backgroundColor: poked % 2 ? "#ff0000" : "#223344" }} />
      <virtual-list testId="list" itemCount={COUNT} estimatedItemHeight={ROW} overdraw={OVERDRAW} style={{ width: 200, height: VIEWPORT, scrollbarWidth: "none" }}>
        {Array.from({ length: COUNT }, (_, index) => (
          <div
            key={index}
            testId={`row-${index}`}
            style={{ width: 150, height: ROW, flexShrink: 0, backgroundColor: "#223344", ...(index >= ANIMATED_FROM ? { animation: "overdraw-pulse 1s linear infinite" } : {}) }}
          >
            {`row-${index}`}
          </div>
        ))}
      </virtual-list>
    </div>
  )
}

describeNative("a row of the overdraw that a scroll only measures", { timeout: TIMEOUT }, () => {
  // The overdraw of a list is measured before a frame that moves the rows is classified (`measure_scrolled_overdraw`): the rows are built
  // and not drawn, and their frame callbacks are dropped. What the animation of such a row asked for would hold the translate (`Clock`)
  // for a frame that does not show it.
  unverified("does not hold the translate that measures it, nor the one after it", () => {
    const root = createTestRoot({ width: 400, height: 200 })
    const renderer = root.renderer
    renderer.clockPause()
    root.render(<Animated />)
    for (let frame = 0; frame < 3; frame++) {
      renderer.flush()
      renderer.dispatchNativeEvents()
    }
    renderer.setA11yActive(false)
    renderer.setInlineDraws(false)
    renderer.drawFrame()
    renderer.drawFrame()
    try {
      // A wheel and its way back record the rows.
      tick(renderer, 4)
      tick(renderer, -4)
      tick(renderer, 1)
      const measuring = frames(renderer, () => tick(renderer, ROW))
      expect(measuring.translated, "the step that brings the animated row into the overdraw").toBe(1)
      expect(measuring.clock).toBe(0)
      expect(measuring.painted, "no frame is built whole").toBe(0)
      const after = frames(renderer, () => tick(renderer, 2))
      expect(after.translated).toBe(1)
      expect(after.clock).toBe(0)
      expect(renderer.getRetainedCounters().mismatches).toBe(0)
    } finally {
      root.unmount()
    }
  })

  // A frame built whole lays the list out and measures what has no size in the overdraw (`layout_items`) the same way: built, kept
  // by nobody, never drawn. The animation of such a row is not asked for by the frame either.
  unverified("does not hold the translate after a frame built whole that measured it", () => {
    const root = createTestRoot({ width: 400, height: 200 })
    const renderer = root.renderer
    renderer.clockPause()
    root.render(<Animated />)
    for (let frame = 0; frame < 3; frame++) {
      renderer.flush()
      renderer.dispatchNativeEvents()
    }
    renderer.setA11yActive(false)
    renderer.setInlineDraws(false)
    renderer.drawFrame()
    renderer.drawFrame()
    try {
      tick(renderer, 4)
      tick(renderer, -4)
      tick(renderer, 1)
      // A commit in the draw of the step makes it a frame built whole (`Edited`).
      poke()
      const whole = frames(renderer, () => tick(renderer, ROW))
      expect(whole.translated, "the step is not a translate").toBe(0)
      expect(whole.painted, "it is a frame built whole").toBeGreaterThanOrEqual(1)
      const after = frames(renderer, () => tick(renderer, 2))
      expect(after.translated, "the next step").toBe(1)
      expect(after.clock, "nothing that runs is drawn").toBe(0)
      expect(renderer.getRetainedCounters().mismatches).toBe(0)
    } finally {
      root.unmount()
    }
  })
})
