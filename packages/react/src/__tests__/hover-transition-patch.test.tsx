// @ts-nocheck
/**
 * A hover that only paints and whose element declares a transition that runs on colours is drawn by patch frames: the hover
 * is a patch that builds the root (which starts the transition), and every tick of the run builds it again, as a tick of
 * a CSS transition on a page that was built whole (`events/hover_paint.rs`, patch-frames.md "Hover patches"). A transition starts
 * only for a property the hover changes and the list names, so a list that names more than colours (`all`, `opacity`) is no reason
 * for a hover of colours: it starts a transition of the colour, or none. A hover that changes an opacity that the list names is a
 * frame built whole. What the page shows is what patching off draws at the same instant, and the events of the run fire when they are due.
 */

import fs from "fs"
import React from "react"
import { describe, expect, it } from "vitest"
import { flushSync, useMotionValue } from "../index"
import { createTestRoot, hasNativeTestRenderer } from "../testing"
import { SHOTS_DIR } from "./test-utils.js"

const describeNative = hasNativeTestRenderer ? describe : describe.skip
// Under the retention verifier a patch is compared with the frame built whole after it, and a frame that replays roots is built twice:
// the cases that count frames skip there, and every case checks `mismatches`.
const verifying = process.env.GPUIX_RETAIN_VERIFY !== undefined
const unverified = it.skipIf(verifying)

const ROW = 40
const COUNT = 6
const DURATION = 200
const FRAME = 16
const TIMEOUT = 60_000
/** Over the row 1, and outside every row. */
const ON = [20, 60] as const
const OFF = [250, 230] as const

/** The transition of a row, and what its hover changes. */
type Variant = "background" | "colour" | "all" | "opacity" | "all-opacity" | "child" | "none"

const TRANSITIONS: Record<Variant, string | undefined> = {
  background: `background-color ${DURATION}ms linear`,
  colour: `color ${DURATION}ms linear, background-color ${DURATION}ms linear`,
  all: `all ${DURATION}ms linear`,
  opacity: `opacity ${DURATION}ms linear`,
  "all-opacity": `all ${DURATION}ms linear`,
  child: undefined,
  none: undefined,
}

/** The colour a row has at rest, and the one a commit gives it (`Tinted`). */
const REST = "#223344"
const TINT = "#443322"

function Row(props: { index: number; variant: Variant; seen: string[]; tint?: boolean }) {
  if (props.variant === "child") {
    // The row declares nothing that runs: the child has a background of its own and a transition of it, and the row's hover changes
    // it through `groupHover`, so what starts the run is an element below the one the hover restyles.
    return (
      <div testId={`row-${props.index}`} style={{ width: 150, height: ROW, flexShrink: 0, group: true }}>
        <div
          testId={`child-${props.index}`}
          style={{
            width: 150,
            height: ROW,
            backgroundColor: REST,
            transition: `background-color ${DURATION}ms linear`,
            groupHover: { backgroundColor: "#664422" },
          }}
          onTransitionRun={(event) => props.seen.push(`run ${props.index} ${event.propertyName}`)}
          onTransitionEnd={(event) => props.seen.push(`end ${props.index} ${event.propertyName}`)}
        >{`row-${props.index}`}</div>
      </div>
    )
  }
  const style =
    props.variant === "colour"
      ? {
          width: 150,
          height: ROW,
          flexShrink: 0,
          color: "#ffffff",
          backgroundColor: "#223344",
          transition: TRANSITIONS.colour,
          hover: { color: "#ff0000", backgroundColor: "#664422" },
        }
      : props.variant === "all-opacity"
        ? { width: 150, height: ROW, flexShrink: 0, backgroundColor: REST, opacity: 0.5, transition: TRANSITIONS["all-opacity"], hover: { opacity: 0.8 } }
        : {
          width: 150,
          height: ROW,
          flexShrink: 0,
          backgroundColor: props.tint ? TINT : REST,
          borderBottom: "1px solid #112233",
          transition: TRANSITIONS[props.variant],
          hover: { backgroundColor: "#664422" },
        }
  return (
    <div
      testId={`row-${props.index}`}
      style={style}
      onTransitionEnd={(event) => props.seen.push(`end ${props.index} ${event.propertyName}`)}
      onTransitionRun={(event) => props.seen.push(`run ${props.index} ${event.propertyName}`)}
    >
      <div style={{ color: props.variant === "colour" ? undefined : "#ffffff" }}>{`row-${props.index}`}</div>
    </div>
  )
}

function Page(props: { variant: Variant; seen: string[] }) {
  return (
    <div testId="column" style={{ width: 200, height: ROW * COUNT, flexDirection: "column", overflow: "hidden" }}>
      {Array.from({ length: COUNT }, (_, index) => (
        <Row key={index} index={index} variant={props.variant} seen={props.seen} />
      ))}
    </div>
  )
}

async function open(variant: Variant, patch: boolean, seen: string[] = []) {
  return openPage(<Page variant={variant} seen={seen} />, patch, seen)
}

async function openPage(page: React.ReactElement, patch: boolean, seen: string[] = []) {
  const root = createTestRoot({ width: 300, height: 260 })
  const renderer = root.renderer
  renderer.clockPause()
  root.render(page)
  renderer.dispatchNativeEvents()
  renderer.flush()
  renderer.setA11yActive(false)
  renderer.setPatchEnabled(patch)
  // Frames that record the page, and one run of the transition of a row, so the rows are known to the frames that follow.
  move(renderer, ...ON)
  elapse(renderer, DURATION + FRAME * 2)
  move(renderer, ...OFF)
  elapse(renderer, DURATION + FRAME * 2)
  renderer.dispatchNativeEvents()
  seen.length = 0
  return root
}

function move(renderer, x: number, y: number) {
  renderer.nativeSimulateMouseMove(x, y)
  renderer.dispatchNativeEvents()
  renderer.drawFrame()
}

/** Time passes for the window without it being told, a frame at a time, as it does in a live one. */
function elapse(renderer, ms: number) {
  for (let left = ms; left > 0; left -= FRAME) {
    renderer.clockAdvance(Math.min(FRAME, left))
    renderer.drawFrame()
  }
}

/** The frame that was drawn last as it is: `captureScreenshot` refreshes the window and would capture a frame built whole. */
function picture(renderer, name: string): string {
  const file = `${SHOTS_DIR}/hover-transition-patch-${process.pid}-${name}.png`
  fs.rmSync(file, { force: true })
  renderer.captureShownFrame(file)
  const bytes = fs.readFileSync(file)
  fs.rmSync(file, { force: true })
  return bytes.toString("base64")
}

const sum = (reasons: string) => Object.values(JSON.parse(reasons)).reduce((a: number, b: number) => a + b, 0)

function counters(renderer) {
  const patches = renderer.getPatchCounters()
  return {
    patchedFrames: patches.patchedFrames,
    sceneRebuilds: patches.sceneRebuilds,
    refused: sum(patches.declines) + sum(patches.unpatchable),
    painted: renderer.getPaintedFrameCount(),
  }
}

/** What `step` did, in frames. */
function frames(renderer, step: () => void) {
  const before = counters(renderer)
  step()
  const after = counters(renderer)
  return {
    patched: after.patchedFrames - before.patchedFrames,
    sceneRebuilds: after.sceneRebuilds - before.sceneRebuilds,
    refused: after.refused - before.refused,
    painted: after.painted - before.painted,
  }
}

/** The page at the instants of a hover and a leave: `at` ticks after the pointer entered the row, or after it left. */
const INSTANTS = [
  { name: "enter", leave: false, ticks: 0 },
  { name: "enter-6", leave: false, ticks: 6 },
  { name: "enter-12", leave: false, ticks: 12 },
  { name: "enter-20", leave: false, ticks: 20 },
  { name: "leave", leave: true, ticks: 0 },
  { name: "leave-6", leave: true, ticks: 6 },
  { name: "leave-20", leave: true, ticks: 20 },
] as const

async function pictureAt(variant: Variant, patch: boolean, instant: (typeof INSTANTS)[number]) {
  const root = await open(variant, patch)
  const renderer = root.renderer
  try {
    move(renderer, ...ON)
    if (instant.leave) {
      elapse(renderer, DURATION + FRAME * 2)
      move(renderer, ...OFF)
    }
    elapse(renderer, instant.ticks * FRAME)
    const shown = picture(renderer, `${variant}-${patch}-${instant.name}`)
    return { shown, mismatches: renderer.getRetainedCounters().mismatches }
  } finally {
    root.unmount()
  }
}

describeNative("a hover whose element transitions colours", { timeout: TIMEOUT }, () => {
  for (const variant of ["background", "colour", "all", "child"] as const) {
    // A group is a frame built whole (`uses_groups`): what the `child` rows show is the same as with patching off, and no count is pinned.
    (variant === "child" ? it.skip : unverified)(`is a patched frame, then a patched frame for every tick of the run, and likewise for the leave, with ${variant}`, async () => {
      const root = await open(variant, true)
      const renderer = root.renderer
      try {
        // The test window draws the tick the hover asks for in the same step, so the hover is up to two patched frames.
        const enter = frames(renderer, () => move(renderer, ...ON))
        expect(enter.patched, "the hover").toBeGreaterThanOrEqual(1)
        expect(enter.patched).toBeLessThanOrEqual(2)
        expect(enter.painted, "no frame is built whole").toBe(0)
        expect(enter.refused).toBe(0)
        expect(enter.sceneRebuilds).toBe(0)

        // The transition is 200 ms: 12 ticks of 16 ms are 192 of it.
        const run = frames(renderer, () => elapse(renderer, FRAME * 12))
        expect(run.patched, "every tick of the run").toBe(12)
        expect(run.painted).toBe(0)
        expect(run.refused).toBe(0)
        expect(run.sceneRebuilds).toBe(0)

        const end = frames(renderer, () => elapse(renderer, FRAME))
        expect(end.patched, "the tick that ends it").toBe(1)
        expect(end.painted).toBe(0)
        const after = frames(renderer, () => elapse(renderer, FRAME * 6))
        expect(after.patched, "a transition that ended asks for no tick").toBe(0)
        expect(after.painted).toBe(0)

        const leave = frames(renderer, () => move(renderer, ...OFF))
        expect(leave.patched, "the leave").toBeGreaterThanOrEqual(1)
        expect(leave.patched).toBeLessThanOrEqual(2)
        expect(leave.painted).toBe(0)
        const back = frames(renderer, () => elapse(renderer, FRAME * 13))
        expect(back.patched, "the run back").toBeGreaterThanOrEqual(12)
        expect(back.patched).toBeLessThanOrEqual(13)
        expect(back.painted).toBe(0)
        expect(back.refused).toBe(0)
        expect(renderer.getRetainedCounters().mismatches).toBe(0)
      } finally {
        root.unmount()
      }
    })

    it(`fires the events of the run when they are due, with ${variant}`, async () => {
      const seen: string[] = []
      const root = await open(variant, true, seen)
      const renderer = root.renderer
      const ends = () => seen.filter((event) => event.startsWith("end")).sort()
      const expected = variant === "colour" ? ["end 1 background-color", "end 1 color"] : ["end 1 background-color"]
      try {
        move(renderer, ...ON)
        renderer.dispatchNativeEvents()
        expect(seen.filter((event) => event.startsWith("run 1")), "a run per property").toHaveLength(expected.length)
        elapse(renderer, FRAME * 12)
        renderer.dispatchNativeEvents()
        expect(ends(), "not at 192 ms").toEqual([])
        elapse(renderer, FRAME)
        renderer.dispatchNativeEvents()
        expect(ends(), "at 208 ms").toEqual(expected)
        seen.length = 0
        move(renderer, ...OFF)
        elapse(renderer, FRAME * 12)
        renderer.dispatchNativeEvents()
        expect(ends(), "not at 192 ms of the leave").toEqual([])
        elapse(renderer, FRAME)
        renderer.dispatchNativeEvents()
        expect(ends(), "at 208 ms of the leave").toEqual(expected)
        expect(renderer.getRetainedCounters().mismatches).toBe(0)
      } finally {
        root.unmount()
      }
    })

    for (const instant of INSTANTS) {
      it(`shows what patching off shows at ${instant.name}, with ${variant}`, async () => {
        const on = await pictureAt(variant, true, instant)
        const off = await pictureAt(variant, false, instant)
        expect(on.shown === off.shown).toBe(true)
        expect(on.mismatches).toBe(0)
      })
    }

    it(`shows a run in progress that is neither end of it, with ${variant}`, async () => {
      const start = await pictureAt(variant, true, INSTANTS[0])
      const middle = await pictureAt(variant, true, INSTANTS[1])
      const end = await pictureAt(variant, true, INSTANTS[3])
      expect(middle.shown).not.toEqual(start.shown)
      expect(middle.shown).not.toEqual(end.shown)
      expect(end.shown).not.toEqual(start.shown)
    })
  }

  unverified("stays a frame built whole when the hover changes an opacity that the list names", async () => {
    const root = await open("all-opacity", true)
    const renderer = root.renderer
    try {
      const enter = frames(renderer, () => move(renderer, ...ON))
      expect(enter.painted, "the hover is a frame built whole").toBeGreaterThan(0)
    } finally {
      root.unmount()
    }
  })

  it("shows what patching off shows when the hover changes an opacity that the list names", async () => {
    for (const instant of INSTANTS.filter((instant) => ["enter-6", "leave-6"].includes(instant.name))) {
      const on = await pictureAt("all-opacity", true, instant)
      const off = await pictureAt("all-opacity", false, instant)
      expect(on.shown === off.shown, instant.name).toBe(true)
    }
  })

  unverified("is a patched frame with no run when the list names no property the hover changes", async () => {
    const seen: string[] = []
    const root = await open("opacity", true, seen)
    const renderer = root.renderer
    try {
      const enter = frames(renderer, () => move(renderer, ...ON))
      expect(enter.patched, "the hover").toBeGreaterThanOrEqual(1)
      expect(enter.painted, "no frame is built whole").toBe(0)
      const after = frames(renderer, () => elapse(renderer, FRAME * 6))
      expect(after.patched, "a hover that starts no transition asks for no tick").toBe(0)
      renderer.dispatchNativeEvents()
      expect(seen, "no transition ran").toEqual([])
    } finally {
      root.unmount()
    }
  })

  it("shows what patching off shows when the list names no property the hover changes", async () => {
    for (const instant of INSTANTS.filter((instant) => ["enter", "enter-6", "leave-6"].includes(instant.name))) {
      const on = await pictureAt("opacity", true, instant)
      const off = await pictureAt("opacity", false, instant)
      expect(on.shown === off.shown, instant.name).toBe(true)
    }
  })

  unverified("keeps a hover with no transition a patched frame, as it was", async () => {
    const root = await open("none", true)
    try {
      const enter = frames(root.renderer, () => move(root.renderer, ...ON))
      expect(enter.patched).toBe(1)
      expect(enter.painted).toBe(0)
    } finally {
      root.unmount()
    }
  })
})

/** What the pages below do with a colour transition that runs in a root a frame built whole records, or does not. */
type Layout = "column" | "unit" | "list" | "scroller" | "flow-scroller" | "wrapped-scroller" | "table-beside" | "hidden-beside" | "unit-scroller" | "box" | "box-fits" | "anchor" | "asleep"

let tintRows!: (tinted: boolean) => void
let editPage!: (edit: number) => void

/**
 * `column`: the rows of `Page`. `unit`: each row is the child of an element with a bound motion value, which is a unit of its own
 * (`Dynamic::MotionValues`, here on a colour, which only paints), so the hover is in a unit and not in a patch root. `list`: the rows are those of a `<virtual-list>`, a scroller.
 * `scroller`: the rows in a `div` scroll container, absolute. `flow-scroller`: the same in the flow of the page. `wrapped-scroller`: the same in the flow of
 * an absolute `div` (the root a hover is judged by is that wrapper, which holds a scroller). `table-beside`: three rows and a table with collapsed borders in one box
 * (its parts are excluded from every record, so what holds the table is no root). `hidden-beside`: three rows in a box with a `display: none` scroller (`overflow-y: scroll`) and a `display: none`
 * cell with `overflow-x: auto` beside them (the build returns at `display: none` before it excludes anything, so they hold nothing of the box back). `unit-scroller`: the rows of `unit` in a scroll container. `box`: the rows are in a box of a definite size with a caption above them whose text `editPage`
 * changes, so the edit is a relayout of a box root. `anchor`: the same in a scroll container, whose caption is no box root, so the scroll container is
 * the anchor of the edit. `asleep`: the `box` clipped to a window of three rows, and `tintRows(true)` recolours the last row, which is out of sight.
 * `tintRows(true)` is a commit that changes the colour of row 1 (`Dirty::PaintPatchable`), and `editPage` one that edits the page, which
 * is a frame built whole.
 */
function Layouts(props: { layout: Layout; variant?: Variant }) {
  const [tinted, setTinted] = React.useState(false)
  const [edit, setEdit] = React.useState(0)
  tintRows = (next) => flushSync(() => setTinted(next))
  editPage = (next) => flushSync(() => setEdit(next))
  const bound = useMotionValue("#ffffff")
  const rows = Array.from({ length: COUNT }, (_, index) => {
    const row = <Row key={index} index={index} variant={props.variant ?? "background"} seen={[]} tint={tinted && index === 1} />
    return props.layout === "unit" || props.layout === "unit-scroller" ? (
      <div key={index} testId={`unit-${index}`} style={{ width: 150, height: ROW, flexShrink: 0, color: bound }}>
        {row}
      </div>
    ) : (
      row
    )
  })
  if (props.layout === "unit-scroller" || props.layout === "scroller" || props.layout === "flow-scroller" || props.layout === "wrapped-scroller") {
    const scroller = (
      <div testId="scroller" style={{ ...(props.layout === "scroller" ? { position: "absolute", left: 0, top: 0 } : {}), width: 200, height: ROW * 3, flexDirection: "column", overflow: "scroll", scrollbarWidth: "none" }}>
        {rows}
      </div>
    )
    return (
      <>
        {props.layout === "wrapped-scroller" ? <div testId="wrapper" style={{ position: "absolute", left: 0, top: 0 }}>{scroller}</div> : scroller}
        <div testId="edit" style={{ height: 0 }}>
          {edit}
        </div>
      </>
    )
  }
  if (props.layout === "hidden-beside") {
    return (
      <div testId="card" style={{ width: 200, flexDirection: "column" }}>
        {rows.slice(0, 3)}
        <div testId="tall" style={{ display: "none", overflowY: "scroll", width: 50, height: 50 }}>
          tall
        </div>
        <div testId="cell" style={{ display: "none", overflowX: "auto", width: 50, height: ROW }}>
          cell
        </div>
      </div>
    )
  }
  if (props.layout === "table-beside") {
    const cell = (name: string) => <div style={{ display: "table-cell", width: 100, height: ROW, border: "1px solid #000000" }}>{name}</div>
    return (
      <div testId="card" style={{ width: 200, flexDirection: "column" }}>
        {rows.slice(0, 3)}
        <div style={{ display: "table", borderCollapse: "collapse", width: 200 }}>
          <div style={{ display: "table-row" }}>
            {cell("a")}
            {cell("b")}
          </div>
        </div>
      </div>
    )
  }
  if (props.layout === "box" || props.layout === "box-fits" || props.layout === "anchor" || props.layout === "asleep") {
    // Rows with no hover style: a root that holds a row that has one is no box root. `box-fits` is `box` in a document that has nothing to
    // scroll: no scroller moves the box.
    const plain = Array.from({ length: props.layout === "box-fits" ? 4 : COUNT }, (_, index) => (
      <div
        key={index}
        testId={`row-${index}`}
        style={{ width: 150, height: ROW, flexShrink: 0, backgroundColor: tinted && index === (props.layout === "asleep" ? COUNT - 1 : 1) ? TINT : REST, transition: TRANSITIONS.background }}
      >{`row-${index}`}</div>
    ))
    const style =
      props.layout === "box"
        ? { width: 200, height: ROW * (COUNT + 1), flexDirection: "column" }
        : props.layout === "box-fits"
          ? { width: 200, height: ROW * 5, flexDirection: "column" }
        : props.layout === "asleep"
          ? { width: 200, height: ROW * 3, flexDirection: "column", overflow: "hidden" }
          : { width: 200, height: ROW * (COUNT + 2), flexDirection: "column", overflow: "scroll", scrollbarWidth: "none" }
    return (
      <div testId={props.layout} style={style}>
        <div testId="caption" style={props.layout === "box" || props.layout === "box-fits" || props.layout === "asleep" ? { width: 200, height: ROW, flexShrink: 0 } : { flexShrink: 0 }}>{`caption ${edit}`}</div>
        {plain}
      </div>
    )
  }
  return (
    <>
      {props.layout === "list" ? (
        <virtual-list testId="list" itemCount={COUNT} estimatedItemHeight={ROW} overdraw={0} style={{ width: 200, height: ROW * 3, scrollbarWidth: "none" }}>
          {rows}
        </virtual-list>
      ) : (
        <div testId="column" style={{ width: 200, height: ROW * COUNT, flexDirection: "column", overflow: "hidden" }}>
          {rows}
        </div>
      )}
      <div testId="edit" style={{ height: 0 }}>
        {edit}
      </div>
    </>
  )
}

let tintBoth!: (tinted: boolean) => void

/**
 * A list whose row 1, and a row of the column after it in the document, both transition their colour when `tintBoth(true)` recolours
 * them.
 */
function ListThenColumn(props: { seen: string[] }) {
  const [tinted, setTinted] = React.useState(false)
  tintBoth = setTinted
  return (
    <>
      <virtual-list
        testId="list"
        itemCount={COUNT}
        estimatedItemHeight={ROW}
        overdraw={0}
        style={{ position: "absolute", left: 210, top: 0, width: 80, height: ROW * 3, scrollbarWidth: "none" }}
      >
        {Array.from({ length: COUNT }, (_, index) => (
          <Row key={index} index={index} variant="background" seen={props.seen} tint={tinted && index === 1} />
        ))}
      </virtual-list>
      <div testId="column" style={{ width: 200, height: ROW * 3, flexDirection: "column", overflow: "hidden" }}>
        {[10, 11, 12].map((index) => (
          <Row key={index} index={index} variant="background" seen={props.seen} tint={tinted && index === 11} />
        ))}
      </div>
    </>
  )
}

type Snap = (name: string) => void

/** `play` on a page with patching on and with it off: the pictures it took. */
async function played(layout: Layout, play: (renderer, snap: Snap) => void, variant?: Variant) {
  const results = []
  for (const patch of [true, false]) {
    const root = await openPage(<Layouts layout={layout} variant={variant} />, patch)
    const renderer = root.renderer
    try {
      const pictures: string[] = []
      const before = counters(renderer).patchedFrames
      play(renderer, (name) => pictures.push(picture(renderer, `${layout}-${patch}-${name}`)))
      results.push({
        pictures,
        patched: counters(renderer).patchedFrames - before,
        mismatches: renderer.getRetainedCounters().mismatches,
        declaredMismatches: renderer.getBuildCounters().declaredMismatches,
        unpatchable: JSON.parse(renderer.getPatchCounters().unpatchable) as Record<string, number>,
      })
    } finally {
      root.unmount()
    }
  }
  return { on: results[0], off: results[1] }
}

function sameAsOff(shown: { on: { pictures: string[]; mismatches: number; declaredMismatches: number }; off: { pictures: string[] } }) {
  expect(shown.on.pictures.length).toBeGreaterThan(0)
  shown.on.pictures.forEach((picture, at) => expect(picture === shown.off.pictures[at], `picture ${at}`).toBe(true))
  expect(shown.on.mismatches).toBe(0)
  expect(shown.on.declaredMismatches, "the build excludes what the tree declares").toBe(0)
}

const hover = (renderer) => move(renderer, ...ON)
const commit = (renderer) => {
  tintRows(true)
  renderer.drawFrame()
}

describeNative("a colour transition that runs in a root that a patch builds", { timeout: TIMEOUT }, () => {
  for (const layout of ["column", "unit", "list", "scroller", "flow-scroller", "wrapped-scroller"] as const) {
    for (const [start, started] of [
      [hover, "hover"],
      [commit, "commit"],
    ] as const) {
      unverified(`draws every tick of the run as a patch, started by a ${started}, in the ${layout} layout`, async () => {
        const root = await openPage(<Layouts layout={layout} />, true)
        const renderer = root.renderer
        try {
          const begin = frames(renderer, () => start(renderer))
          expect(begin.patched, `the ${started}`).toBeGreaterThanOrEqual(1)
          expect(begin.painted).toBe(0)
          const run = frames(renderer, () => elapse(renderer, FRAME * 12))
          expect(run.patched, "every tick of the run").toBe(12)
          expect(run.painted).toBe(0)
          expect(run.refused).toBe(0)
          expect(frames(renderer, () => elapse(renderer, FRAME)).patched, "the tick that ends it").toBe(1)
        } finally {
          root.unmount()
        }
      })

      it(`shows what patching off shows during the run, started by a ${started}, in the ${layout} layout`, async () => {
        sameAsOff(
          await played(layout, (renderer, snap) => {
            start(renderer)
            snap("start")
            for (const ticks of [6, 6, 6, 6]) {
              elapse(renderer, FRAME * ticks)
              snap(`after-${ticks}`)
            }
          }),
        )
      })
    }
  }

  for (const [start, started] of [
    [hover, "hover"],
    [commit, "commit"],
  ] as const) {
    unverified(`keeps the ticks of the run patches when a frame is built whole in the middle of it, started by a ${started}`, async () => {
      const root = await openPage(<Layouts layout="column" />, true)
      const renderer = root.renderer
      try {
        start(renderer)
        elapse(renderer, FRAME * 4)
        const whole = frames(renderer, () => {
          editPage(1)
          renderer.drawFrame()
        })
        expect(whole.painted, "the edit is a frame built whole").toBeGreaterThanOrEqual(1)
        const run = frames(renderer, () => elapse(renderer, FRAME * 8))
        expect(run.patched, "the rest of the run").toBe(8)
        expect(run.painted).toBe(0)
        expect(run.refused).toBe(0)
      } finally {
        root.unmount()
      }
    })

    it(`shows what patching off shows when a frame is built whole in the middle of the run, started by a ${started}`, async () => {
      sameAsOff(
        await played("column", (renderer, snap) => {
          start(renderer)
          elapse(renderer, FRAME * 4)
          snap("before")
          editPage(1)
          renderer.drawFrame()
          snap("whole")
          elapse(renderer, FRAME * 4)
          snap("after-4")
          elapse(renderer, FRAME * 6)
          snap("end")
        }),
      )
    })
  }

  it("shows what patching off shows when a unit's run is in a frame built whole", async () => {
    sameAsOff(
      await played("unit", (renderer, snap) => {
        hover(renderer)
        elapse(renderer, FRAME * 4)
        editPage(1)
        renderer.drawFrame()
        snap("whole")
        elapse(renderer, FRAME * 4)
        snap("after-4")
        elapse(renderer, FRAME * 6)
        snap("end")
      }),
    )
  })

  // A run in a root inside a `div` scroller is recorded by a frame built whole and ticked by patches, as one outside a scroller: what could
  // move the recording of a root that runs, a scroll, is a frame built whole while a run goes on (the clock gate, `scroll-patch-div-hover-transition.test.tsx`).
  // An element above an in-flow scroller is no patch root candidate (`PatchRootScan::excludes`), so the rows are roots of their own as they are in an absolute one.
  it("patches the hover that starts a colour transition in the rows of a div scroller, and shows what patching off shows", async () => {
    const shown = await played("scroller", (renderer, snap) => {
      hover(renderer)
      snap("hovered")
      elapse(renderer, FRAME * 4)
      snap("after-4")
      elapse(renderer, FRAME * 14)
      snap("end")
    })
    sameAsOff(shown)
    expect(shown.on.unpatchable.RunningInScroller, "no such decline is left").toBeUndefined()
    expect(shown.on.unpatchable.Outside).toBeUndefined()
    if (!verifying) expect(shown.on.patched, "the hover and the ticks of its run").toBeGreaterThanOrEqual(10)
    expect(shown.off.patched).toBe(0)
  })

  for (const layout of ["flow-scroller", "wrapped-scroller"] as const) {
    it(`patches the hover in the rows of a div scroller in the flow of the ${layout === "flow-scroller" ? "page" : "wrapper"}, and shows what patching off shows`, async () => {
      const shown = await played(
        layout,
        (renderer, snap) => {
          hover(renderer)
          snap("hovered")
          elapse(renderer, FRAME * 4)
          snap("after-4")
          move(renderer, ...OFF)
          snap("left")
        },
        "none",
      )
      sameAsOff(shown)
      expect(shown.on.unpatchable.Outside, "the rows are roots of their own").toBeUndefined()
      expect(shown.on.unpatchable.Hover, "the hover is a patch").toBeUndefined()
      if (!verifying) expect(shown.on.patched, "the hover and the leave").toBeGreaterThanOrEqual(2)
      expect(shown.off.patched).toBe(0)
    })

    it(`patches the hover that starts a colour transition in the rows of a div scroller in the flow of the ${layout === "flow-scroller" ? "page" : "wrapper"}, and shows what patching off shows`, async () => {
      const shown = await played(layout, (renderer, snap) => {
        hover(renderer)
        snap("hovered")
        elapse(renderer, FRAME * 4)
        snap("after-4")
        elapse(renderer, FRAME * 14)
        snap("end")
      })
      sameAsOff(shown)
      expect(shown.on.unpatchable.RunningInScroller, "no such decline is left").toBeUndefined()
      expect(shown.on.unpatchable.Outside).toBeUndefined()
      if (!verifying) expect(shown.on.patched, "the hover and the ticks of its run").toBeGreaterThanOrEqual(10)
      expect(shown.off.patched).toBe(0)
    })
  }

  it("patches the hover in rows that share a box with two hidden scrollers, and shows what patching off shows", async () => {
    const shown = await played(
      "hidden-beside",
      (renderer, snap) => {
        hover(renderer)
        snap("hovered")
        move(renderer, ...OFF)
        snap("left")
      },
      "none",
    )
    sameAsOff(shown)
    expect(shown.on.unpatchable.Outside).toBeUndefined()
    expect(shown.on.unpatchable.Hover, "the hover is a patch").toBeUndefined()
    if (!verifying) expect(shown.on.patched, "the hover and the leave").toBeGreaterThanOrEqual(2)
    expect(shown.off.patched).toBe(0)
  })

  it("patches the hover in rows that share a box with a table with collapsed borders, and shows what patching off shows", async () => {
    const shown = await played(
      "table-beside",
      (renderer, snap) => {
        hover(renderer)
        snap("hovered")
        move(renderer, ...OFF)
        snap("left")
      },
      "none",
    )
    sameAsOff(shown)
    expect(shown.on.unpatchable.Outside).toBeUndefined()
    expect(shown.on.unpatchable.Hover, "the hover is a patch").toBeUndefined()
    if (!verifying) expect(shown.on.patched, "the hover and the leave").toBeGreaterThanOrEqual(2)
    expect(shown.off.patched).toBe(0)
  })

  it("patches the commit that starts a colour transition in the rows of a div scroller, and shows what patching off shows", async () => {
    const shown = await played("scroller", (renderer, snap) => {
      commit(renderer)
      snap("committed")
      elapse(renderer, FRAME * 4)
      snap("after-4")
      elapse(renderer, FRAME * 14)
      snap("end")
    })
    sameAsOff(shown)
    expect(shown.on.unpatchable.RunningInScroller, "no such decline is left").toBeUndefined()
    if (!verifying) expect(shown.on.patched, "the commit and the ticks of its run").toBeGreaterThanOrEqual(10)
  })

  it("patches the hover and the commit that start a colour transition in the rows of a list, and shows what patching off shows", async () => {
    for (const start of [hover, commit]) {
      const shown = await played("list", (renderer, snap) => {
        start(renderer)
        snap("started")
        elapse(renderer, FRAME * 4)
        snap("after-4")
        elapse(renderer, FRAME * 14)
        snap("end")
      })
      sameAsOff(shown)
      expect(shown.on.unpatchable.RunningInScroller).toBeUndefined()
      // The hover or the commit and the ticks of the run are patched frames (4 + 14 ticks, and the one that starts it).
      if (!verifying) expect(shown.on.patched, "patched frames").toBeGreaterThanOrEqual(10)
      expect(shown.off.patched).toBe(0)
    }
  })

  // A frame built whole emits the events of what runs in the roots of the page in `render`, and those of each row in `build_virtual_child` as
  // the list lays out, so the transitions of the column that comes after the list start before those of its row; a patch emits them in that order.
  it("emits the transitionrun of the roots outside a list before those of its rows, as a frame built whole does", async () => {
    const runs = []
    for (const patch of [true, false]) {
      const seen: string[] = []
      const root = await openPage(<ListThenColumn seen={seen} />, patch, seen)
      const renderer = root.renderer
      try {
        const before = counters(renderer).patchedFrames
        flushSync(() => tintBoth(true))
        renderer.drawFrame()
        elapse(renderer, FRAME * 4)
        renderer.dispatchNativeEvents()
        runs.push({ seen: seen.filter((event) => event.startsWith("run")), patched: counters(renderer).patchedFrames - before })
        expect(renderer.getRetainedCounters().mismatches).toBe(0)
      } finally {
        root.unmount()
      }
    }
    const [on, off] = runs
    expect(off.seen, "the row of the column, then the row of the list").toEqual(["run 11 background-color", "run 1 background-color"])
    expect(on.seen).toEqual(off.seen)
    expect(off.patched).toBe(0)
    if (!verifying) expect(on.patched, "the commit is a patched frame").toBeGreaterThanOrEqual(1)
  })

  it("shows what patching off shows for a run in the rows of a scroller, with a frame built whole in the middle of it", async () => {
    sameAsOff(
      await played("list", (renderer, snap) => {
        hover(renderer)
        elapse(renderer, FRAME * 4)
        snap("before")
        editPage(1)
        renderer.drawFrame()
        snap("whole")
        elapse(renderer, FRAME * 4)
        snap("after-4")
        elapse(renderer, FRAME * 6)
        snap("end")
      }),
    )
  })

  it("shows what patching off shows for the run that the hover starts after a scroll, in the rows the translate moved", async () => {
    const shown = await played("list", (renderer, snap) => {
      // Every row measured, by showing each once with the translate off: a row with no measured size is a frame built whole.
      const list = renderer.findByTestId("list").id
      renderer.setScrollPatchEnabled(false)
      for (let scrolled = 0; scrolled <= COUNT * ROW; scrolled += 20) renderer.scrollTo(list, 0, scrolled)
      renderer.scrollTo(list, 0, 0)
      renderer.setScrollPatchEnabled(true)
      hover(renderer)
      elapse(renderer, DURATION + FRAME * 2)
      renderer.setRetainPlanning(false)
      renderer.setRetainPlanning(true)
      renderer.flush()
      // The wheel moves the rows by a translate, and the hover follows 500 ms after it: a patch of the two rows that the pointer left
      // and entered, where the translate left them, which starts a run in each.
      renderer.nativeSimulateScrollWheel(...ON, 0, 25)
      renderer.dispatchNativeEvents()
      renderer.drawFrame()
      snap("scrolled")
      elapse(renderer, 700)
      snap("hovered")
      elapse(renderer, FRAME * 4)
      snap("after-4")
      elapse(renderer, FRAME * 10)
      snap("end")
    })
    sameAsOff(shown)
  })

  // A unit in a scroll container whose run was found by a frame built whole keeps its ticks as patches of it: the frame that found the run recorded it as a unit.
  unverified("draws the ticks of a run in a unit of a scroll container as patches, after a frame built whole found it", async () => {
    const root = await openPage(<Layouts layout="unit-scroller" />, true)
    const renderer = root.renderer
    try {
      hover(renderer)
      elapse(renderer, FRAME * 2)
      editPage(1)
      expect(frames(renderer, () => renderer.drawFrame()).painted, "the edit is a frame built whole").toBeGreaterThanOrEqual(1)
      const run = frames(renderer, () => elapse(renderer, FRAME * 8))
      expect(run.patched, "the ticks of the run").toBe(8)
      expect(run.painted).toBe(0)
      expect(run.refused).toBe(0)
    } finally {
      root.unmount()
    }
  })

  it("shows what patching off shows for the ticks of a run in a unit of a scroll container that a frame built whole found", async () => {
    sameAsOff(
      await played("unit-scroller", (renderer, snap) => {
        hover(renderer)
        elapse(renderer, FRAME * 2)
        editPage(1)
        renderer.drawFrame()
        snap("whole")
        for (const ticks of [3, 3, 3, 6]) {
          elapse(renderer, FRAME * ticks)
          snap(`after-${ticks}`)
        }
      }),
    )
  })

  // A box root and an anchor are not among the roots that a run's ticks select, and a frame built whole does not record one while a run is in it, so
  // a patch that starts a run in one (`RunInRelaidRoot`) would leave ticks with no root: the frame is built whole.
  for (const layout of ["box", "anchor"] as const) {
    it(`builds whole the commit that edits text and recolours a row in a ${layout} that is laid out again, and shows what patching off shows`, async () => {
      const shown = await played(layout, (renderer, snap) => {
        editPage(1)
        renderer.drawFrame()
        snap("edited")
        flushSync(() => {
          tintRows(true)
          editPage(2)
        })
        renderer.drawFrame()
        snap("tinted")
        for (const ticks of [3, 3, 3, 6]) {
          elapse(renderer, FRAME * ticks)
          snap(`after-${ticks}`)
        }
      })
      sameAsOff(shown)
      // The verifier records no box root gpui knows (`Box:UnknownUnit`), so the commit is declined before it is built. The box is a root
      // the document may move now, which gpui does not know as a box either: unverified it is the same decline (as many refusals and
      // patches as before, only the reason of the commit differs).
      if (layout === "anchor") expect(shown.on.unpatchable.RunInRelaidRoot, "the commit").toBeGreaterThanOrEqual(1)
      else if (!verifying) expect(shown.on.unpatchable["Box:UnknownUnit"], "the commit").toBeGreaterThanOrEqual(1)
      expect(shown.off.unpatchable.RunInRelaidRoot).toBeUndefined()
      // The tick that ends the run of a unit in a box root is built whole: the frame after records the box (its scroller moves it), and the
      // unit inside has no recording of its own for the verifier to compare the patch of the last tick with.
      if (layout === "box") expect(shown.on.unpatchable.RunEnded, "the tick that ends the run").toBe(1)
    })
  }

  // The tick that ends the run is built whole only for a box root that its scroller moves (`RunEnded`): a box in a document with nothing to scroll is
  // recorded where it is, and the unit in it is patched to the end.
  it("patches the tick that ends the run of a row in a box that no scroller moves", async () => {
    const shown = await played("box-fits", (renderer, snap) => {
      editPage(1)
      renderer.drawFrame()
      snap("edited")
      flushSync(() => {
        tintRows(true)
        editPage(2)
      })
      renderer.drawFrame()
      snap("tinted")
      for (const ticks of [3, 3, 3, 6]) {
        elapse(renderer, FRAME * ticks)
        snap(`after-${ticks}`)
      }
    })
    sameAsOff(shown)
    expect(shown.on.unpatchable.RunEnded, "the tick that ends the run").toBeUndefined()
  })

  // A transition asleep on a row nobody sees (`Retain::dormant`) is a run that goes on: the edit of a caption in the box around it starts no run,
  // and stays a patch (`RunInRelaidRoot` counts what is in `dormant` too).
  unverified("patches the edit of a caption in a box whose row out of sight has a colour transition asleep", async () => {
    const root = await openPage(<Layouts layout="asleep" />, true)
    const renderer = root.renderer
    try {
      editPage(1)
      renderer.drawFrame()
      tintRows(true)
      renderer.drawFrame()
      // The tick that finds the row asleep is built whole, and so is the first edit after it: a frame that finds a run in a box records no box root
      // (`Retain::recording_as`), and the commit and that tick still built the row running. The edit builds it asleep, so it records the box root,
      // and the edit after it is the patch.
      elapse(renderer, FRAME * 4)
      editPage(2)
      renderer.drawFrame()
      editPage(3)
      const edit = frames(renderer, () => renderer.drawFrame())
      expect(edit.patched, "the edit").toBeGreaterThanOrEqual(1)
      expect(edit.painted).toBe(0)
      expect(JSON.parse(renderer.getPatchCounters().unpatchable).RunInRelaidRoot).toBeUndefined()
    } finally {
      root.unmount()
    }
  })

  // A run that a patch started in a unit is cleared when a patch sees it end, and not left for the frame built whole after it: the next patch
  // (a hover on another row) builds the unit of the row that hovers and no other.
  unverified("builds no unit for a run that a patch started in it and that is over", async () => {
    const root = await openPage(<Layouts layout="unit" />, true)
    const renderer = root.renderer
    try {
      hover(renderer)
      elapse(renderer, DURATION + FRAME * 2)
      move(renderer, ...OFF)
      elapse(renderer, DURATION + FRAME * 2)
      const before = renderer.getPatchCounters()
      move(renderer, 20, ROW * 3 + 20)
      const after = renderer.getPatchCounters()
      expect(after.patchedFrames - before.patchedFrames, "the hover and the first tick of its run are patches").toBe(2)
      expect(after.patchedUnits - before.patchedUnits, "one unit for each, the row that is hovered").toBe(2)
    } finally {
      root.unmount()
    }
  })
})
