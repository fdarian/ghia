// @ts-nocheck
/**
 * The rows and row groups of a table with `border-collapse: separate` are retained roots and hover patch roots: a `tr:hover` background
 * is a patched frame and a whole frame replays the rows that did not change. A row's box is written by the table pass from its
 * siblings, so a row is never a box root or an anchor: a cell that grows moves the rows after it, and what a frame shows (pictures,
 * boxes) is what a build without retention, or without patching, shows. A table with collapsed borders is excluded (`CollapsedTable`).
 */

import fs from "fs"
import React from "react"
import { describe, expect, it } from "vitest"
import { createTestRoot, hasNativeTestRenderer } from "../testing"
import { SHOTS_DIR } from "./test-utils.js"

const describeNative = hasNativeTestRenderer ? describe : describe.skip
// Under the retention verifier a frame that replays roots is built a second time and that build is the frame shown: the counts of
// patches are not those of a run without it, and every case checks `mismatches`.
const verifying = process.env.GPUIX_RETAIN_VERIFY !== undefined
const unverified = it.skipIf(verifying)

const ROWS = 50
const COLUMNS = 5
const WIDTH = 520
const VSYNC = 16
const TIMEOUT = 120_000

const SHEET = `
  table { border-collapse: separate; border-spacing: 0; width: 100% }
  td, th { padding: 6px 8px; font-size: 14px; line-height: 20px }
  tr:hover { background-color: #664422 }
  tr.t { transition: background-color 160ms linear }
`

type Mode = { retain: boolean; patch: boolean; translate: boolean }
const ON: Mode = { retain: true, patch: true, translate: true }
const PATCH_OFF: Mode = { retain: true, patch: false, translate: false }
const RETAIN_OFF: Mode = { retain: false, patch: false, translate: false }

type Scene = {
  rows: number[]
  /** The text of a cell that makes the row it is in taller: the row index to the number of words. */
  grow?: Record<number, number>
  /** `thead` and `tfoot` around the `tbody`. */
  groups?: boolean
  transition?: boolean
  scroller?: boolean
  collapse?: boolean
}

const refs: Record<number, HTMLElement> = {}

function cell(row: number, column: number, scene: Scene) {
  const words = column === 1 ? (scene.grow?.[row] ?? 0) : 0
  return <td key={column}>{`r${row} c${column} text${" word".repeat(words)}`}</td>
}

function Row(props: { row: number; scene: Scene }) {
  return (
    <tr
      ref={(node) => {
        if (node) refs[props.row] = node
      }}
      className={props.scene.transition ? "t" : undefined}
      testId={`row-${props.row}`}
    >
      {Array.from({ length: COLUMNS }, (_, column) => cell(props.row, column, props.scene))}
    </tr>
  )
}

function Table({ scene }: { scene: Scene }) {
  const style = scene.collapse ? { borderCollapse: "collapse" } : undefined
  const body = scene.rows.map((row) => <Row key={row} row={row} scene={scene} />)
  return (
    <table style={style} testId="table">
      {scene.groups ? (
        <>
          <thead>
            <tr
              ref={(node) => {
                if (node) refs[-1] = node
              }}
            >
              {Array.from({ length: COLUMNS }, (_, column) => (
                <th key={column}>{`Column ${column}`}</th>
              ))}
            </tr>
          </thead>
          <tbody>{body}</tbody>
          <tfoot>
            <tr
              ref={(node) => {
                if (node) refs[-2] = node
              }}
            >
              {Array.from({ length: COLUMNS }, (_, column) => (
                <td key={column}>{`Total ${column}`}</td>
              ))}
            </tr>
          </tfoot>
        </>
      ) : (
        <tbody>{body}</tbody>
      )}
    </table>
  )
}

function Page({ scene }: { scene: Scene }) {
  return (
    <div style={{ width: WIDTH, height: 440, backgroundColor: "#ffffff" }}>
      <style>{SHEET}</style>
      {scene.scroller ? (
        <div testId="scroller" style={{ height: 300, overflow: "auto" }}>
          <Table scene={scene} />
        </div>
      ) : (
        <Table scene={scene} />
      )}
    </div>
  )
}

const range = (count: number) => Array.from({ length: count }, (_, index) => index)

function open(scene: Scene, mode: Mode) {
  const root = createTestRoot({ width: WIDTH, height: 440 })
  const renderer = root.renderer
  renderer.clockPause()
  renderer.setRetainEnabled(mode.retain)
  renderer.setPatchEnabled(mode.patch)
  renderer.setScrollPatchEnabled(mode.translate)
  root.render(<Page scene={scene} />)
  for (let frame = 0; frame < 3; frame++) {
    renderer.flush()
    renderer.dispatchNativeEvents()
    renderer.drawFrame()
  }
  renderer.setA11yActive(false)
  renderer.drawFrame()
  renderer.drawFrame()
  warm(renderer, scene)
  // A row whose run ended is recorded again by the frame after the end, which the next row's hover may be the first to draw.
  if (scene.transition) warm(renderer, scene)
  return root
}

/**
 * A row is a patch root once a frame has built it as one: the recording a row has from the frames that built the page holds its cells
 * as roots of their own, which a patch of the row does not make, so the first hover of a row is a frame built whole
 * (`Registrations`), as it is for any retained row. Hovering each row that shows, and leaving, is what makes them.
 */
function warm(renderer, scene: Scene) {
  // A colour transition of 160 ms has ended by the time the next row is hovered.
  const ticks = scene.transition ? 12 : 3
  const visible = scene.scroller ? 8 : 12
  const shown = scene.groups ? [-1, ...scene.rows.slice(0, visible), -2] : scene.rows.slice(0, visible)
  for (const row of shown) {
    move(renderer, center(row))
    for (let index = 0; index < ticks; index++) elapse(renderer)
  }
  move(renderer, [WIDTH - 4, 430])
  for (let index = 0; index < ticks; index++) elapse(renderer)
}

function rerender(root, scene: Scene) {
  root.render(<Page scene={scene} />)
  for (let frame = 0; frame < 2; frame++) {
    root.renderer.flush()
    root.renderer.dispatchNativeEvents()
    root.renderer.drawFrame()
  }
}

/** The frame that was drawn last as it is: `captureShownFrame` does not draw again, so a patched frame is what is captured. */
let shots = 0
function picture(renderer): string {
  const file = `${SHOTS_DIR}/table-row-retain-${process.pid}-${shots++}.png`
  fs.rmSync(file, { force: true })
  renderer.captureShownFrame(file)
  const bytes = fs.readFileSync(file)
  fs.rmSync(file, { force: true })
  return bytes.toString("base64")
}

/** The boxes of the rows that are in the page, to compare. */
function boxes(scene: Scene): string {
  return scene.rows
    .map((row) => {
      const box = refs[row].getBoundingClientRect()
      return `${row}:${box.left},${box.top},${box.width},${box.height}`
    })
    .join(" ")
}

function center(row: number): [number, number] {
  const box = refs[row].getBoundingClientRect()
  return [20, box.top + box.height / 2]
}

function move(renderer, point: readonly [number, number]) {
  renderer.nativeSimulateMouseMove(point[0], point[1])
  renderer.dispatchNativeEvents()
  renderer.drawFrame()
}

/** Time passes for the window without it being told, as in a live one. */
function elapse(renderer, ms = VSYNC) {
  renderer.clockAdvance(ms)
  renderer.drawFrame()
}

function tick(renderer, ms = VSYNC, wheel?: number) {
  renderer.clockAdvance(ms)
  renderer.advanceTime(ms)
  if (wheel !== undefined) renderer.nativeSimulateScrollWheel(100, 100, 0, wheel)
  renderer.dispatchNativeEvents()
  renderer.drawFrame()
}

const sum = (reasons: string) => Object.values(JSON.parse(reasons)).reduce((a: number, b: number) => a + b, 0)

function counters(renderer) {
  const patches = renderer.getPatchCounters()
  return {
    patched: patches.patchedFrames,
    translated: patches.scrollPatch.patched,
    painted: renderer.getPaintedFrameCount(),
    refused: sum(patches.declines) + sum(patches.unpatchable),
  }
}

/** The reasons that a step added, as `Name:count`. */
function added(before: string, after: string): string {
  const was = JSON.parse(before)
  return Object.entries(JSON.parse(after))
    .filter((entry) => (entry[1] as number) > (was[entry[0]] ?? 0))
    .map((entry) => `${entry[0]}:${(entry[1] as number) - (was[entry[0]] ?? 0)}`)
    .join(" ")
}

/** What a step drew: how many frames were patched, translated and built whole. */
function drawn(renderer, step: () => void) {
  const before = counters(renderer)
  const patchesBefore = renderer.getPatchCounters()
  step()
  const after = counters(renderer)
  const patchesAfter = renderer.getPatchCounters()
  const why = `${added(patchesBefore.declines, patchesAfter.declines)} ${added(patchesBefore.unpatchable, patchesAfter.unpatchable)}`
  return {
    patched: after.patched - before.patched,
    translated: after.translated - before.translated,
    whole: after.painted - before.painted,
    refused: after.refused - before.refused,
    reasons: why,
  }
}

type Shot = { name: string; picture: string; boxes: string }

/** Runs `steps` on a page open in `mode` and returns what was on screen after each, and what each step drew. */
function play(scene: Scene, mode: Mode, steps: (root, record: (name: string, run: () => void) => void) => void) {
  const root = open(scene, mode)
  const shotsOf: Shot[] = []
  const counts: Record<string, ReturnType<typeof drawn>> = {}
  let current = scene
  const record = (name: string, run: () => void, next?: Scene) => {
    counts[name] = drawn(root.renderer, run)
    if (next) current = next
    shotsOf.push({ name, picture: picture(root.renderer), boxes: boxes(current) })
  }
  try {
    steps(root, record)
    return { shots: shotsOf, counts, mismatches: root.renderer.getRetainedCounters().mismatches }
  } finally {
    root.unmount()
  }
}

function expectSameShots(on: Shot[], other: Shot[], label: string) {
  expect(on.length).toBe(other.length)
  for (const [index, shot] of on.entries()) {
    expect(shot.boxes, `${label}: boxes at ${shot.name}`).toBe(other[index].boxes)
    expect(shot.picture === other[index].picture, `${label}: picture at ${shot.name}`).toBe(true)
  }
}

const MODES = [
  ["patching off", PATCH_OFF],
  ["retention off", RETAIN_OFF],
] as const

/** A pointer walk over rows, the leave, and the way back. */
function hoverWalk(scene: Scene, rows: number[]) {
  return (root, record) => {
    const renderer = root.renderer
    for (const row of rows) record(`hover ${row}`, () => move(renderer, center(row)))
    record("leave", () => move(renderer, [WIDTH - 4, 430]))
    record("hover again", () => move(renderer, center(rows[0])))
  }
}

describeNative("table rows are retained roots", { timeout: TIMEOUT }, () => {
  const scene: Scene = { rows: range(ROWS) }

  it("a row hover shows what patching off and retention off show", () => {
    const steps = hoverWalk(scene, [3, 4, 9, 4, 10])
    const on = play(scene, ON, steps)
    for (const [name, mode] of MODES) {
      const other = play(scene, mode, steps)
      expectSameShots(on.shots, other.shots, name)
    }
    expect(on.shots[0].picture).not.toBe(on.shots.find((shot) => shot.name === "leave").picture)
    expect(on.mismatches).toBe(0)
  })

  unverified("the crossings of rows are patched frames", () => {
    const on = play(scene, ON, (root, record) => {
      const renderer = root.renderer
      for (let row = 3; row < 12; row++) record(`hover ${row}`, () => move(renderer, center(row)))
      record("leave", () => move(renderer, [WIDTH - 4, 430]))
    })
    for (const [name, count] of Object.entries(on.counts)) {
      expect(count.patched, `${name} ${count.reasons}`).toBe(1)
      expect(count.whole, `${name} built whole`).toBe(0)
    }
  })

  it("a cell that grows makes the rows after it move, as a build without retention shows", () => {
    const grown: Scene = { ...scene, grow: { 5: 30, 6: 12 } }
    const steps = (root, record) => {
      const renderer = root.renderer
      record("hover 8", () => move(renderer, center(8)))
      record("grow", () => rerender(root, grown), grown)
      record("hover 8 after", () => move(renderer, center(8)))
      record("hover 10", () => move(renderer, center(10)))
      record("shrink", () => rerender(root, scene), scene)
      record("hover 9", () => move(renderer, center(9)))
    }
    const on = play(scene, ON, steps)
    for (const [name, mode] of MODES) expectSameShots(on.shots, play(scene, mode, steps).shots, name)
    expect(on.shots.find((shot) => shot.name === "grow").boxes).not.toBe(on.shots[0].boxes)
    expect(on.mismatches).toBe(0)
  })

  unverified("a row that grows is no patch of the row alone: the growth is a frame built whole, and the hovers after it are patched", () => {
    const grown: Scene = { ...scene, grow: { 5: 6 } }
    const on = play(scene, ON, (root, record) => {
      const renderer = root.renderer
      record("grow", () => rerender(root, grown), grown)
      // The rows after the one that grew moved, so they are built again, and a row built again is a patch root once a hover and its
      // leave have been drawn: the first hover of each is a frame built whole.
      for (let cycle = 0; cycle < 2; cycle++) {
        for (let row = 5; row < 9; row++) {
          record(`cycle ${cycle} hover ${row}`, () => move(renderer, center(row)))
          for (let index = 0; index < 3; index++) elapse(renderer)
        }
      }
    })
    expect(on.counts.grow.patched).toBe(0)
    expect(on.counts.grow.whole).toBeGreaterThan(0)
    for (let row = 5; row < 9; row++) {
      const count = on.counts[`cycle 1 hover ${row}`]
      expect(count.whole, `row ${row} ${count.reasons}`).toBe(0)
      expect(count.patched, `row ${row} ${count.reasons}`).toBeGreaterThanOrEqual(1)
    }
  })

  it("rows inserted and removed", () => {
    const fewer: Scene = { ...scene, rows: range(ROWS).filter((row) => row % 7 !== 3) }
    const more: Scene = { ...scene, rows: [100, ...range(ROWS), 101] }
    const steps = (root, record) => {
      const renderer = root.renderer
      record("hover 8", () => move(renderer, center(8)))
      record("remove", () => rerender(root, fewer), fewer)
      record("hover 9", () => move(renderer, center(9)))
      record("insert", () => rerender(root, more), more)
      record("hover 100", () => move(renderer, center(100)))
      record("hover 10", () => move(renderer, center(10)))
    }
    const on = play(scene, ON, steps)
    for (const [name, mode] of MODES) expectSameShots(on.shots, play(scene, mode, steps).shots, name)
    expect(on.mismatches).toBe(0)
  })

  it("thead, tbody and tfoot rows", () => {
    const grouped: Scene = { rows: range(8), groups: true }
    const steps = (root, record) => {
      const renderer = root.renderer
      record("hover 3", () => move(renderer, center(3)))
      record("hover foot", () => move(renderer, center(-2)))
      record("hover head", () => move(renderer, center(-1)))
      record("hover 5", () => move(renderer, center(5)))
      record("leave", () => move(renderer, [WIDTH - 4, 430]))
    }
    const on = play(grouped, ON, steps)
    for (const [name, mode] of MODES) expectSameShots(on.shots, play(grouped, mode, steps).shots, name)
    expect(on.shots[1].picture).not.toBe(on.shots[4].picture)
    expect(on.mismatches).toBe(0)
  })

  it("a row with a colour transition: the hover and the ticks of its run are patched and show what patching off shows", () => {
    const fading: Scene = { ...scene, transition: true }
    const steps = (root, record) => {
      const renderer = root.renderer
      record("hover 3", () => move(renderer, center(3)))
      for (let index = 0; index < 6; index++) record(`tick ${index}`, () => elapse(renderer))
      record("hover 4", () => move(renderer, center(4)))
      for (let index = 0; index < 12; index++) record(`tick b${index}`, () => elapse(renderer))
      record("leave", () => move(renderer, [WIDTH - 4, 430]))
      for (let index = 0; index < 12; index++) record(`tick c${index}`, () => elapse(renderer))
    }
    const on = play(fading, ON, steps)
    for (const [name, mode] of MODES) expectSameShots(on.shots, play(fading, mode, steps).shots, name)
    expect(on.mismatches).toBe(0)
  })

  unverified("the ticks of a row's colour run are patched frames", () => {
    const fading: Scene = { ...scene, transition: true }
    const on = play(fading, ON, (root, record) => {
      const renderer = root.renderer
      // The first hover of a row after the page was built is a frame built whole; the cycles after it are what a row costs.
      for (let cycle = 0; cycle < 3; cycle++) {
        record(`cycle ${cycle} hover`, () => move(renderer, center(3)))
        for (let index = 0; index < 14; index++) record(`cycle ${cycle} tick ${index}`, () => elapse(renderer))
        record(`cycle ${cycle} leave`, () => move(renderer, [WIDTH - 4, 430]))
        for (let index = 0; index < 14; index++) record(`cycle ${cycle} back ${index}`, () => elapse(renderer))
      }
    })
    for (const [name, count] of Object.entries(on.counts).filter(([name]) => !name.startsWith("cycle 0"))) {
      expect(count.whole, `${name} ${count.reasons}`).toBe(0)
      expect(count.refused, `${name} ${count.reasons}`).toBe(0)
    }
    // A run of 160 ms is ten ticks of 16 ms, the one that ends it included.
    for (const run of ["tick", "back"]) {
      const patched = range(14).filter((index) => on.counts[`cycle 1 ${run} ${index}`].patched === 1).length
      expect(patched, `ticks of the run ${run}`).toBeGreaterThanOrEqual(9)
    }
    for (const name of ["cycle 1 hover", "cycle 1 leave"]) expect(on.counts[name].patched, name).toBeGreaterThanOrEqual(1)
  })

  it("rows in an overflow: auto scroller: wheel steps translate them, and the hover after is what patching and the translate off show", () => {
    const scrolled: Scene = { ...scene, scroller: true }
    const steps = (root, record) => {
      const renderer = root.renderer
      record("hover 3", () => move(renderer, center(3)))
      for (let index = 0; index < 4; index++) record(`wheel ${index}`, () => tick(renderer, VSYNC, 40))
      record("hover after wheel", () => move(renderer, [20, 150]))
      record("hover next", () => move(renderer, [20, 190]))
      record("wheel back", () => tick(renderer, VSYNC, -90))
      record("hover back", () => move(renderer, [20, 60]))
      record("leave", () => move(renderer, [WIDTH - 4, 430]))
    }
    const on = play(scrolled, ON, steps)
    for (const [name, mode] of MODES) expectSameShots(on.shots, play(scrolled, mode, steps).shots, name)
    expect(on.mismatches).toBe(0)
  })

  unverified("rows in a scroller: a wheel step is a translate and a crossing is patched", () => {
    const scrolled: Scene = { ...scene, scroller: true }
    const on = play(scrolled, ON, (root, record) => {
      const renderer = root.renderer
      // The first wheel step moves the pointer into the scroller, which restyles what it is over: a frame built whole.
      tick(renderer, VSYNC, 2)
      for (let index = 0; index < 3; index++) record(`wheel ${index}`, () => tick(renderer, VSYNC, index % 2 === 0 ? -2 : 2))
      record("hover", () => move(renderer, [20, 150]))
      record("hover next", () => move(renderer, [20, 190]))
    })
    for (const name of ["wheel 0", "wheel 1", "wheel 2"]) expect(on.counts[name].translated, `${name} ${on.counts[name].reasons}`).toBe(1)
    for (const name of ["hover", "hover next"]) expect(on.counts[name].patched, `${name} ${on.counts[name].reasons}`).toBe(1)
  })

  unverified("a table with collapsed borders is built whole", () => {
    const collapsed: Scene = { ...scene, collapse: true }
    const on = play(collapsed, ON, (root, record) => {
      const renderer = root.renderer
      for (let row = 3; row < 6; row++) record(`hover ${row}`, () => move(renderer, center(row)))
    })
    for (const [name, count] of Object.entries(on.counts)) expect(count.patched, name).toBe(0)
  })
})
