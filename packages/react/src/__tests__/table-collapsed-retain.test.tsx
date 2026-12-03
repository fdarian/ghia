// @ts-nocheck
/**
 * The rows of a table with `border-collapse: collapse` (Tailwind's preflight sets it on every table) are retained roots and hover
 * patch roots as those of a separate table are (`table-row-retain.test.tsx`): a `tr:hover` that only changes a background is a
 * patched frame, and a frame built whole replays the parts that did not change. The table paints the borders of its parts, so a
 * part is built again when the widths its borders leave it change, and a hover that changes a border is a frame built whole.
 * What a frame shows (pictures, boxes) is what a build without retention, or without patching, shows.
 */

import fs from "fs"
import React from "react"
import { describe, expect, it } from "vitest"
import { defineKeyframes } from "../index"
import { createTestRoot, hasNativeTestRenderer } from "../testing"
import { SHOTS_DIR } from "./test-utils.js"

const describeNative = hasNativeTestRenderer ? describe : describe.skip
// Under the retention verifier a frame that replays roots is built a second time and that build is the frame shown: the counts of
// patches are not those of a run without it, and every case checks `mismatches`.
const verifying = process.env.GPUIX_RETAIN_VERIFY !== undefined
const unverified = it.skipIf(verifying)

defineKeyframes("row-colour", { from: { color: "#ff0000" }, to: { color: "#00aa00" } })

const ROWS = 50
const COLUMNS = 5
const WIDTH = 520
const VSYNC = 16
const TIMEOUT = 120_000

const SHEET = `
  table { border-collapse: collapse; width: 100% }
  td, th { padding: 6px 8px; font-size: 14px; line-height: 20px }
  tr:hover { background-color: #664422 }
  tr.t { transition: background-color 160ms linear }
  tr.hot:hover { border-bottom-color: #ff0000 }
  tr.wide:hover { border-bottom-width: 3px }
  tr.fade { transition: border-bottom-color 160ms linear }
  tr.fade:hover { border-bottom-color: #00aa00 }
  td.rim:hover { border-left-color: #0000ff }
  tr.tint:hover { color: #0000ff }
  tr.blue { color: #0000ff }
  tr.cfade { transition: color 160ms linear }
  tr.cfade:hover { color: #00aa00 }
  tr.blue2 { color: #0000ff }
  tr.blue2:hover { color: inherit }
  a.lnk { color: #2563eb }
  tr.cfw { transition: color 160ms linear }
  tr.cfw:hover { color: #00aa00 }
  tr.cfw:focus-within { border-bottom: 1px solid }
  table.tint:hover, thead.tint:hover, tbody.tint:hover { color: #0000ff }
`

const BORDERS = {
  rows: "tr { border-bottom: 1px solid #cccccc } thead { border-bottom: 1px solid #cccccc }",
  cells: "td, th { border: 1px solid #999999 }",
  /** Borders with no colour of their own, which are the text colour of the part (`currentColor`). */
  current: "tr { border-bottom: 1px solid } td, th { border-left: 1px solid }",
  /**
   * Tailwind v4's preflight gives every element `border: 0 solid`, and a class gives a side its width and the border a colour of
   * its own: the shorthand has no colour, and a longhand wins over it.
   */
  preflight: "* { border: 0 solid } tr, td, th { border-color: #e5e7eb } td, th { border-bottom-width: 1px }",
  /** The same with no colour of its own on the parts: their borders are `currentColor`. */
  "preflight, no colour": "* { border: 0 solid } td, th { border-bottom-width: 1px }",
  groups:
    "tr { border-bottom: 1px solid #dddddd } thead { border-bottom: 3px solid #333333 } tfoot { border-top: 2px solid #aa3333 } table { border: 2px solid #3333aa }",
}

type Mode = { retain: boolean; patch: boolean; translate: boolean; digest?: boolean }
const ON: Mode = { retain: true, patch: true, translate: true }
const PATCH_OFF: Mode = { retain: true, patch: false, translate: false }
const RETAIN_OFF: Mode = { retain: false, patch: false, translate: false }
/** Every frame built whole, and every element judged unchanged hashed: it has to hash as it did (`Retain::digest`). */
const DIGEST: Mode = { retain: true, patch: false, translate: false, digest: true }

type Scene = {
  rows: number[]
  borders?: keyof typeof BORDERS
  /** The class of a row. */
  classes?: Record<number, string>
  /** An inline style for the cell of a row and column, `row:column`. */
  cells?: Record<string, Record<string, string | number>>
  /** The text of a cell that makes the row it is in taller: the row index to the number of words. */
  grow?: Record<number, number>
  /** The rows whose first cell holds an input. */
  inputs?: number[]
  /** The rows whose second cell holds a link that sets its own text colour. */
  links?: number[]
  /** `thead` and `tfoot` around the `tbody`. */
  groups?: boolean
  /** `colSpan` and `rowSpan` of the cell of a row and column, `row:column`. */
  spans?: Record<string, { colSpan?: number; rowSpan?: number }>
  /** `t`: a transition of the background of every row. */
  transition?: boolean
  scroller?: boolean
  /** The parts of an anonymous table: `rows` are `tr` in a `div`, `cells` are `td` in a `div`. */
  anonymous?: "rows" | "cells"
  /** An inline style for the `col` of a column, which is in a `colgroup`. */
  cols?: Record<number, Record<string, string | number>>
}

const refs: Record<number, HTMLElement> = {}

function cell(row: number, column: number, scene: Scene) {
  const key = `${row}:${column}`
  const spans = scene.spans?.[key]
  const words = column === 1 ? (scene.grow?.[row] ?? 0) : 0
  const rim = column === 0 && scene.classes?.[row] === "rim"
  // Without a row to hover, the first cell of a row stands for it.
  const stands = scene.anonymous === "cells" && column === 0
  return (
    <td
      key={column}
      ref={
        stands
          ? (node) => {
              if (node) refs[row] = node
            }
          : undefined
      }
      className={rim ? "rim" : undefined}
      style={scene.cellStyle || scene.cells?.[key] ? { ...scene.cellStyle, ...scene.cells?.[key] } : undefined}
      {...spans}
    >
      {scene.inputs?.includes(row) && column === 0 ? <input style={{ width: 40 }} /> : null}
      {scene.links?.includes(row) && column === 1 ? (
        <a href="#" className="lnk">{`r${row} c${column} text${" word".repeat(words)}`}</a>
      ) : (
        `r${row} c${column} text${" word".repeat(words)}`
      )}
    </td>
  )
}

function Row(props: { row: number; scene: Scene }) {
  const cells = Array.from({ length: COLUMNS }, (_, column) => cell(props.row, column, props.scene)).filter((_, column) => !hidden(props.scene, props.row, column))
  if (props.scene.anonymous === "cells") return <>{cells}</>
  const className = [props.scene.transition ? "t" : "", props.scene.classes?.[props.row] === "rim" ? "" : (props.scene.classes?.[props.row] ?? "")]
    .filter(Boolean)
    .join(" ")
  return (
    <tr
      ref={(node) => {
        if (node) refs[props.row] = node
      }}
      className={className || undefined}
      style={props.scene.rowStyles?.[props.row]}
      testId={`row-${props.row}`}
    >
      {cells}
    </tr>
  )
}

/** A cell that a span of the one before covers is not written. */
function hidden(scene: Scene, row: number, column: number) {
  return Object.entries(scene.spans ?? {}).some(([key, span]) => {
    const [spanRow, spanColumn] = key.split(":").map(Number)
    const covers = row >= spanRow && row < spanRow + (span.rowSpan ?? 1) && column > spanColumn - 0 && column < spanColumn + (span.colSpan ?? 1)
    const below = column === spanColumn && row > spanRow && row < spanRow + (span.rowSpan ?? 1)
    return covers || below
  })
}

function Table({ scene }: { scene: Scene }) {
  const body = scene.rows.map((row) => <Row key={row} row={row} scene={scene} />)
  if (scene.anonymous) {
    return (
      <div testId="table" style={{ display: "block", borderCollapse: "collapse", width: "100%", ...scene.styles?.table }}>
        {body}
      </div>
    )
  }
  const columns = scene.cols ? (
    <colgroup style={scene.styles?.colgroup}>
      {Array.from({ length: COLUMNS }, (_, column) => (
        <col key={column} style={scene.cols[column]} />
      ))}
    </colgroup>
  ) : null
  return (
    <table testId="table" className={scene.groupClasses?.table} style={scene.styles?.table}>
      {columns}
      {scene.groups ? (
        <>
          <thead className={scene.groupClasses?.thead} style={scene.styles?.thead}>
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
          <tbody className={scene.groupClasses?.tbody} style={scene.styles?.tbody}>
            {body}
          </tbody>
          <tfoot style={scene.styles?.tfoot}>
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
        <tbody className={scene.groupClasses?.tbody} style={scene.styles?.tbody}>
          {body}
        </tbody>
      )}
    </table>
  )
}

function Page({ scene }: { scene: Scene }) {
  return (
    <div style={{ width: WIDTH, height: 440, backgroundColor: "#ffffff", ...scene.styles?.page }}>
      <style>{SHEET + BORDERS[scene.borders ?? "rows"] + (scene.anonymous === "cells" ? " td:hover { background-color: #664422 }" : "")}</style>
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
  if (mode.digest) {
    renderer.setRetainVerify(true)
    renderer.setRetainPlanning(false)
  }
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

/** A commit and the one frame that draws it: what runs in the window is as the frame that built the commit left it. */
function commit(root, scene: Scene) {
  root.render(<Page scene={scene} />)
  root.renderer.flush()
  root.renderer.dispatchNativeEvents()
  root.renderer.drawFrame()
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
  const file = `${SHOTS_DIR}/table-collapsed-retain-${process.pid}-${shots++}.png`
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
function play(scene: Scene, mode: Mode, steps: (root, record: (name: string, run: () => void, next?: Scene) => void) => void) {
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

/** `steps` on a page that shows what patching off and retention off show, with no mismatch against a build made whole. */
function expectEqualToWhole(scene: Scene, steps: Parameters<typeof play>[2]) {
  const on = play(scene, ON, steps)
  for (const [name, mode] of MODES) expectSameShots(on.shots, play(scene, mode, steps).shots, name)
  expect(on.mismatches).toBe(0)
  // The verifier's second mode: nothing is replayed, and an element whose key did not change must have been built as it was.
  const digest = play(scene, DIGEST, steps)
  expectSameShots(on.shots, digest.shots, "digest")
  expect(digest.mismatches, "elements judged unchanged that hashed differently").toBe(0)
  return on
}

/** A pointer walk over rows, the leave, and the way back. */
function hoverWalk(rows: number[]) {
  return (root, record) => {
    const renderer = root.renderer
    for (const row of rows) record(`hover ${row}`, () => move(renderer, center(row)))
    record("leave", () => move(renderer, [WIDTH - 4, 430]))
    record("hover again", () => move(renderer, center(rows[0])))
  }
}

describeNative("rows of a table with collapsed borders are retained roots", { timeout: TIMEOUT }, () => {
  const scene: Scene = { rows: range(ROWS) }

  for (const borders of Object.keys(BORDERS) as (keyof typeof BORDERS)[]) {
    it(`a background hover shows what patching off and retention off show: borders on ${borders}`, () => {
      const on = expectEqualToWhole({ ...scene, borders, groups: borders === "groups" }, hoverWalk([3, 4, 9, 4, 10]))
      expect(on.shots[0].picture).not.toBe(on.shots.find((shot) => shot.name === "leave").picture)
    })
  }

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

  it("a hover that changes the colour of a border is a frame built whole, and the table paints it", () => {
    const hot: Scene = { ...scene, classes: { 3: "hot", 4: "hot", 6: "hot" } }
    const on = expectEqualToWhole(hot, hoverWalk([2, 3, 4, 3, 6]))
    expect(on.shots.find((shot) => shot.name === "hover 2").picture).not.toBe(on.shots.find((shot) => shot.name === "hover 3").picture)
  })

  unverified("a hover that changes a border is not patched", () => {
    const hot: Scene = { ...scene, classes: { 3: "hot", 4: "wide" } }
    const on = play(hot, ON, (root, record) => {
      const renderer = root.renderer
      for (let cycle = 0; cycle < 2; cycle++) {
        for (const row of [3, 4, 5]) record(`cycle ${cycle} hover ${row}`, () => move(renderer, center(row)))
      }
    })
    for (const row of [3, 4]) expect(on.counts[`cycle 1 hover ${row}`].patched, `hover ${row}`).toBe(0)
    // The row after them restyles a background only, and the one that left restyled a border.
    expect(on.counts["cycle 1 hover 5"].patched).toBe(0)
  })

  it("a hover that changes the width of a border moves the lines the table paints and the cells around it", () => {
    const wide: Scene = { ...scene, classes: { 3: "wide", 7: "wide" } }
    const on = expectEqualToWhole(wide, hoverWalk([2, 3, 4, 7, 8]))
    expect(on.shots.find((shot) => shot.name === "hover 3").boxes).not.toBe(on.shots.find((shot) => shot.name === "hover 2").boxes)
  })

  it("a cell that takes a wider border moves its neighbours' borders, and back", () => {
    const wide: Scene = { ...scene, cells: { "5:2": { borderRight: "5px solid #cc0000" }, "6:0": { borderTop: "4px solid #00aa00" } } }
    const steps = (root, record) => {
      const renderer = root.renderer
      record("hover 4", () => move(renderer, center(4)))
      record("wide", () => rerender(root, wide), wide)
      record("hover 5", () => move(renderer, center(5)))
      record("hover 8", () => move(renderer, center(8)))
      record("narrow", () => rerender(root, scene), scene)
      record("hover 6", () => move(renderer, center(6)))
    }
    const on = expectEqualToWhole({ ...scene, borders: "cells" }, steps)
    expect(on.shots.find((shot) => shot.name === "wide").boxes).not.toBe(on.shots[0].boxes)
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
    const on = expectEqualToWhole(scene, steps)
    expect(on.shots.find((shot) => shot.name === "grow").boxes).not.toBe(on.shots[0].boxes)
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
    for (const borders of ["rows", "cells"] as const) expectEqualToWhole({ ...scene, borders }, steps)
  })

  it("thead, tbody and tfoot rows with borders on the groups", () => {
    const grouped: Scene = { rows: range(8), groups: true, borders: "groups" }
    const steps = (root, record) => {
      const renderer = root.renderer
      record("hover 3", () => move(renderer, center(3)))
      record("hover foot", () => move(renderer, center(-2)))
      record("hover head", () => move(renderer, center(-1)))
      record("hover 5", () => move(renderer, center(5)))
      record("leave", () => move(renderer, [WIDTH - 4, 430]))
    }
    const on = expectEqualToWhole(grouped, steps)
    expect(on.shots[1].picture).not.toBe(on.shots[4].picture)
  })

  it("a hidden border wins its edge, and goes when the cell does not hide it", () => {
    const hiddenBorder: Scene = { ...scene, borders: "cells", cells: { "4:1": { borderStyle: "hidden" }, "6:3": { borderBottom: "hidden" } } }
    const steps = (root, record) => {
      const renderer = root.renderer
      record("hover 4", () => move(renderer, center(4)))
      record("hidden", () => rerender(root, hiddenBorder), hiddenBorder)
      record("hover 5", () => move(renderer, center(5)))
      record("hover 6", () => move(renderer, center(6)))
      record("shown", () => rerender(root, { ...scene, borders: "cells" }), { ...scene, borders: "cells" })
      record("hover 4 again", () => move(renderer, center(4)))
    }
    const on = expectEqualToWhole({ ...scene, borders: "cells" }, steps)
    expect(on.shots.find((shot) => shot.name === "hidden").picture).not.toBe(on.shots[0].picture)
  })

  it("colspan and rowspan", () => {
    const spanning: Scene = { ...scene, borders: "cells", spans: { "3:1": { colSpan: 2 }, "5:0": { rowSpan: 2 }, "8:2": { colSpan: 2, rowSpan: 2 } } }
    const steps = (root, record) => {
      const renderer = root.renderer
      for (const row of [3, 4, 5, 6, 8, 9, 10]) record(`hover ${row}`, () => move(renderer, center(row)))
      record("leave", () => move(renderer, [WIDTH - 4, 430]))
    }
    expectEqualToWhole(spanning, steps)
  })

  it("a row with a colour transition: the hover and the ticks of its run show what patching off shows", () => {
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
    expectEqualToWhole(fading, steps)
  })

  unverified("the ticks of a row's background run are patched frames", () => {
    const fading: Scene = { ...scene, transition: true }
    const on = play(fading, ON, (root, record) => {
      const renderer = root.renderer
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
    for (const run of ["tick", "back"]) {
      const patched = range(14).filter((index) => on.counts[`cycle 1 ${run} ${index}`].patched === 1).length
      expect(patched, `ticks of the run ${run}`).toBeGreaterThanOrEqual(9)
    }
  })

  it("a transition of a border colour shows what a build without retention shows", () => {
    const fading: Scene = { ...scene, classes: { 3: "fade", 4: "fade" } }
    const steps = (root, record) => {
      const renderer = root.renderer
      record("hover 3", () => move(renderer, center(3)))
      for (let index = 0; index < 6; index++) record(`tick ${index}`, () => elapse(renderer))
      record("hover 4", () => move(renderer, center(4)))
      for (let index = 0; index < 12; index++) record(`tick b${index}`, () => elapse(renderer))
      record("leave", () => move(renderer, [WIDTH - 4, 430]))
      for (let index = 0; index < 12; index++) record(`tick c${index}`, () => elapse(renderer))
    }
    expectEqualToWhole(fading, steps)
  })

  unverified("the table is the unit of a border colour run, and no row is patched for it", () => {
    // A unit holds at most 256 elements: a table of 50 rows is too big for one, and each tick of its run is a frame built whole.
    const fading: Scene = { rows: range(8), classes: { 3: "fade" } }
    const on = play(fading, ON, (root, record) => {
      const renderer = root.renderer
      record("hover", () => move(renderer, center(3)))
      for (let index = 0; index < 8; index++) record(`tick ${index}`, () => elapse(renderer))
    })
    // The hover changes a border, which a patch of the row does not repaint: a frame built whole. The ticks are patches of the table.
    expect(on.counts.hover.whole, "the hover").toBeGreaterThanOrEqual(1)
    for (let index = 0; index < 8; index++) {
      expect(on.counts[`tick ${index}`].patched, `tick ${index} ${on.counts[`tick ${index}`].reasons}`).toBe(1)
      expect(on.counts[`tick ${index}`].whole, `tick ${index}`).toBe(0)
    }
  })

  unverified("a border colour run in a table too big to be a unit is built whole each tick", () => {
    const fading: Scene = { ...scene, classes: { 3: "fade" } }
    const on = play(fading, ON, (root, record) => {
      const renderer = root.renderer
      record("hover", () => move(renderer, center(3)))
      for (let index = 0; index < 8; index++) record(`tick ${index}`, () => elapse(renderer))
    })
    for (let index = 0; index < 8; index++) expect(on.counts[`tick ${index}`].patched, `tick ${index}`).toBe(0)
  })

  it("a hover that changes the colour of a border of a cell is a frame built whole", () => {
    const rim: Scene = { ...scene, borders: "cells", classes: { 3: "rim", 5: "rim" } }
    expectEqualToWhole(rim, hoverWalk([2, 3, 4, 5]))
  })

  it("rows in an overflow: auto scroller: wheel steps and the hovers after them show what patching and the translate off show", () => {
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
    expectEqualToWhole(scrolled, steps)
  })

  unverified("a hover in a scroller is patched", () => {
    const scrolled: Scene = { ...scene, scroller: true }
    const on = play(scrolled, ON, (root, record) => {
      const renderer = root.renderer
      tick(renderer, VSYNC, 2)
      record("hover", () => move(renderer, [20, 150]))
      record("hover next", () => move(renderer, [20, 190]))
    })
    for (const name of ["hover", "hover next"]) expect(on.counts[name].patched, `${name} ${on.counts[name].reasons}`).toBe(1)
  })
})

describeNative("a text colour that the borders of a collapsed table follow", { timeout: TIMEOUT }, () => {
  const scene: Scene = { rows: range(ROWS), borders: "current" }

  it("a hover that changes the colour of a row repaints the borders that have none of their own", () => {
    const tinted: Scene = { ...scene, classes: { 3: "tint", 4: "tint", 6: "tint" } }
    const on = expectEqualToWhole(tinted, hoverWalk([2, 3, 4, 3, 6]))
    expect(on.shots.find((shot) => shot.name === "hover 2").picture).not.toBe(on.shots.find((shot) => shot.name === "hover 3").picture)
  })

  it("a commit that changes the colour of a row repaints them", () => {
    const blue: Scene = { ...scene, classes: { 5: "blue", 9: "blue" } }
    const steps = (root, record) => {
      const renderer = root.renderer
      record("hover 4", () => move(renderer, center(4)))
      record("blue", () => rerender(root, blue), blue)
      record("hover 5", () => move(renderer, center(5)))
      record("hover 8", () => move(renderer, center(8)))
      record("plain", () => rerender(root, scene), scene)
      record("hover 9", () => move(renderer, center(9)))
    }
    const on = expectEqualToWhole(scene, steps)
    expect(on.shots.find((shot) => shot.name === "blue").picture).not.toBe(on.shots[0].picture)
  })

  it("a commit that changes the colour of a cell repaints its borders", () => {
    const blue: Scene = { ...scene, cells: { "5:2": { color: "#0000ff" }, "6:0": { color: "#00aa00" } } }
    const steps = (root, record) => {
      const renderer = root.renderer
      record("hover 4", () => move(renderer, center(4)))
      record("blue", () => rerender(root, blue), blue)
      record("hover 5", () => move(renderer, center(5)))
      record("plain", () => rerender(root, scene), scene)
      record("hover 6", () => move(renderer, center(6)))
    }
    const on = expectEqualToWhole(scene, steps)
    expect(on.shots.find((shot) => shot.name === "blue").picture).not.toBe(on.shots[0].picture)
  })

  it("a row with a transition of its colour: the hover and the ticks of its run show what patching off shows", () => {
    const fading: Scene = { ...scene, classes: { 3: "cfade", 4: "cfade" } }
    const steps = (root, record) => {
      const renderer = root.renderer
      record("hover 3", () => move(renderer, center(3)))
      for (let index = 0; index < 6; index++) record(`tick ${index}`, () => elapse(renderer))
      record("hover 4", () => move(renderer, center(4)))
      for (let index = 0; index < 12; index++) record(`tick b${index}`, () => elapse(renderer))
      record("leave", () => move(renderer, [WIDTH - 4, 430]))
      for (let index = 0; index < 12; index++) record(`tick c${index}`, () => elapse(renderer))
    }
    expectEqualToWhole(fading, steps)
  })

  it("the same on the groups: a hover and a commit of the colour of thead, tbody and tfoot", () => {
    const grouped: Scene = { rows: range(8), groups: true, borders: "current", classes: { 2: "tint", 3: "cfade" }, groupClasses: { thead: "tint", tbody: "tint" } }
    const head: Scene = { ...grouped, styles: { thead: { color: "#0000ff" } } }
    const body: Scene = { ...grouped, styles: { tbody: { color: "#00aa00" } } }
    const foot: Scene = { ...grouped, styles: { tfoot: { color: "#aa3333" } } }
    const steps = (root, record) => {
      const renderer = root.renderer
      record("hover 2", () => move(renderer, center(2)))
      record("hover head", () => move(renderer, center(-1)))
      record("hover 3", () => move(renderer, center(3)))
      for (let index = 0; index < 6; index++) record(`tick ${index}`, () => elapse(renderer))
      record("leave", () => move(renderer, [WIDTH - 4, 430]))
      record("head", () => rerender(root, head), head)
      record("hover 4", () => move(renderer, center(4)))
      record("hover head 2", () => move(renderer, center(-1)))
      record("body", () => rerender(root, body), body)
      record("hover 5", () => move(renderer, center(5)))
      record("foot", () => rerender(root, foot), foot)
      record("hover foot", () => move(renderer, center(-2)))
      record("plain", () => rerender(root, grouped), grouped)
      record("hover 6", () => move(renderer, center(6)))
    }
    const on = expectEqualToWhole(grouped, steps)
    for (const name of ["head", "body", "foot"]) {
      expect(on.shots.find((shot) => shot.name === name).picture, name).not.toBe(on.shots.find((shot) => shot.name === "leave").picture)
    }
  })

  it("the colour of a colgroup is the colour of the borders of its cols", () => {
    const scene: Scene = { rows: range(12), borders: "current", cols: { 1: { borderLeft: "4px solid" }, 2: { borderRight: "3px solid" } } }
    const blue: Scene = { ...scene, styles: { colgroup: { color: "#0000ff" } } }
    const green: Scene = { ...scene, styles: { colgroup: { color: "#00aa00" } } }
    const steps = (root, record) => {
      const renderer = root.renderer
      record("hover 3", () => move(renderer, center(3)))
      record("blue", () => rerender(root, blue), blue)
      record("hover 4", () => move(renderer, center(4)))
      record("green", () => rerender(root, green), green)
      record("hover 5", () => move(renderer, center(5)))
      record("plain", () => rerender(root, scene), scene)
      record("hover 3 again", () => move(renderer, center(3)))
    }
    const on = expectEqualToWhole(scene, steps)
    expect(on.shots.find((shot) => shot.name === "blue").picture).not.toBe(on.shots[0].picture)
    expect(on.shots.find((shot) => shot.name === "green").picture).not.toBe(on.shots.find((shot) => shot.name === "blue").picture)
  })

  it("a colour on the table, and on what is above it, repaints the borders that follow it", () => {
    const scene: Scene = { rows: range(12), borders: "current", groupClasses: { table: "tint" } }
    const table: Scene = { ...scene, styles: { table: { color: "#0000ff" } } }
    const page: Scene = { ...scene, styles: { page: { color: "#00aa00" } } }
    const steps = (root, record) => {
      const renderer = root.renderer
      record("hover 3", () => move(renderer, center(3)))
      record("hover 4", () => move(renderer, center(4)))
      record("leave", () => move(renderer, [WIDTH - 4, 430]))
      record("table", () => rerender(root, table), table)
      record("hover 5", () => move(renderer, center(5)))
      record("page", () => rerender(root, page), page)
      record("hover 6", () => move(renderer, center(6)))
      record("plain", () => rerender(root, scene), scene)
      record("hover 3 again", () => move(renderer, center(3)))
    }
    const on = expectEqualToWhole(scene, steps)
    for (const name of ["table", "page"]) expect(on.shots.find((shot) => shot.name === name).picture, name).not.toBe(on.shots[0].picture)
    expect(on.shots.find((shot) => shot.name === "hover 3").picture).not.toBe(on.shots.find((shot) => shot.name === "leave").picture)
  })

  it("a commit that makes the borders of a row the text colour while its colour runs shows what a build without retention shows", () => {
    const fading: Scene = { rows: range(12), borders: "rows", classes: { 3: "cfade", 4: "cfade" } }
    const current: Scene = { ...fading, rowStyles: { 3: { borderBottomColor: "currentColor" } } }
    const steps = (root, record) => {
      const renderer = root.renderer
      record("hover 3", () => move(renderer, center(3)))
      record("tick 0", () => elapse(renderer))
      record("current", () => rerender(root, current), current)
      for (let index = 0; index < 8; index++) record(`tick ${index + 1}`, () => elapse(renderer))
      record("plain", () => rerender(root, fading), fading)
      for (let index = 0; index < 8; index++) record(`tick b${index}`, () => elapse(renderer))
    }
    expectEqualToWhole(fading, steps)
  })

  unverified("a colour that no border follows leaves the row a patch root", () => {
    const tinted: Scene = { ...scene, borders: "cells", classes: { 3: "tint", 4: "tint" } }
    const on = play(tinted, ON, (root, record) => {
      const renderer = root.renderer
      for (const row of [3, 4, 5, 3]) record(`hover ${row}`, () => move(renderer, center(row)))
    })
    for (const name of ["hover 3", "hover 4", "hover 5"]) expect(on.counts[name].patched, `${name} ${on.counts[name].reasons}`).toBe(1)
  })
})

describeNative("a border colour that wins over the shorthand it follows", { timeout: TIMEOUT }, () => {
  const walk = [3, 4, 5, 3]

  /** What a hover of the colour of each row drew, with no frame different from the ones patching off and retention off draw. */
  function hoverTinted(scene: Scene) {
    const tinted: Scene = { ...scene, classes: { 3: "tint", 4: "tint", 5: "tint" } }
    const on = expectEqualToWhole(tinted, (root, record) => {
      for (const row of walk) record(`hover ${row}`, () => move(root.renderer, center(row)))
    })
    return on
  }

  unverified("a border: 0 solid under a border-color of the part: the colour of a row is a patch", () => {
    const on = hoverTinted({ rows: range(ROWS), borders: "preflight" })
    for (const name of ["hover 3", "hover 4", "hover 5"]) expect(on.counts[name].patched, `${name} ${on.counts[name].reasons}`).toBe(1)
  })

  unverified("an inline border shorthand with no colour under an inline border-color: the same", () => {
    const on = hoverTinted({ rows: range(ROWS), borders: "rows", cellStyle: { border: "1px solid", borderColor: "#cc0000" } })
    for (const name of ["hover 3", "hover 4", "hover 5"]) expect(on.counts[name].patched, `${name} ${on.counts[name].reasons}`).toBe(1)
  })

  unverified("a border with no colour of its own follows the text colour: the colour of a row is a frame built whole", () => {
    for (const scene of [
      { rows: range(ROWS), borders: "preflight, no colour" },
      { rows: range(ROWS), borders: "rows", cellStyle: { border: "1px solid" } },
    ] as Scene[]) {
      const on = hoverTinted(scene)
      for (const name of ["hover 3", "hover 4", "hover 5"]) expect(on.counts[name].patched, `${name} ${on.counts[name].reasons}`).toBe(0)
    }
  })

  /** A row fades its text colour in and back out, the last fade ending after the pointer left. */
  const fadeSteps = (root, record) => {
    const renderer = root.renderer
    record("hover 3", () => move(renderer, center(3)))
    for (let index = 0; index < 6; index++) record(`tick ${index}`, () => elapse(renderer))
    record("hover 4", () => move(renderer, center(4)))
    for (let index = 0; index < 12; index++) record(`tick b${index}`, () => elapse(renderer))
    record("leave", () => move(renderer, [WIDTH - 4, 430]))
    for (let index = 0; index < 12; index++) record(`tick c${index}`, () => elapse(renderer))
  }

  it("a run of the text colour is the rows' own when a border colour wins over the shorthand, and ends in the colour of the text around", () => {
    const fading: Scene = { rows: range(ROWS), borders: "preflight", classes: { 3: "cfade", 4: "cfade" } }
    const on = expectEqualToWhole(fading, fadeSteps)
    // No border follows the colour that runs, so the table is not the unit of the run: the rows are patched.
    if (!verifying) for (let index = 0; index < 6; index++) expect(on.counts[`tick ${index}`].patched, `tick ${index} ${on.counts[`tick ${index}`].reasons}`).toBe(1)
  })

  it("the tick that ends the fade of a row's colour is not painted in the colour a patch root with a colour of its own was recorded under", () => {
    expectEqualToWhole({ rows: range(12), borders: "cells", classes: { 3: "cfade", 4: "cfade" } }, fadeSteps)
  })
})

describeNative("a text colour that ends in a row recorded under a fixed text colour", { timeout: TIMEOUT }, () => {
  /** A row fades its text colour in and back out, the last fade ending after the pointer left. */
  const fadeSteps = (root, record) => {
    const renderer = root.renderer
    record("hover 3", () => move(renderer, center(3)))
    for (let index = 0; index < 6; index++) record(`tick ${index}`, () => elapse(renderer))
    record("hover 4", () => move(renderer, center(4)))
    for (let index = 0; index < 12; index++) record(`tick b${index}`, () => elapse(renderer))
    record("leave", () => move(renderer, [WIDTH - 4, 430]))
    for (let index = 0; index < 12; index++) record(`tick c${index}`, () => elapse(renderer))
  }
  const fading: Scene = { rows: range(12), borders: "cells", classes: { 3: "cfade", 4: "cfade" } }
  const RED = { color: "#ff0000" }

  it("a cell of the row sets a colour of its own: the other cells have the colour around them when the fade ends", () => {
    const on = expectEqualToWhole({ ...fading, cells: { "3:1": RED, "4:2": RED } }, fadeSteps)
    if (!verifying) expect(JSON.stringify(Object.values(on.counts).map((count) => count.reasons))).toContain("TextColourEnded")
  })

  it("a cell of the row holds a link with a colour of its own", () => {
    expectEqualToWhole({ ...fading, links: [3, 4] }, fadeSteps)
  })

  it("the borders of the cells follow the colour, which the table paints", () => {
    expectEqualToWhole({ ...fading, borders: "current", cells: { "3:1": RED } }, fadeSteps)
  })

  /** The rows get the animation with a commit, and it runs out. */
  const animationSteps = (animated: Scene) => (root, record) => {
    const renderer = root.renderer
    record("hover 5", () => move(renderer, center(5)))
    record("animate", () => rerender(root, animated), animated)
    for (let index = 0; index < 14; index++) record(`tick ${index}`, () => elapse(renderer))
    record("hover 3", () => move(renderer, center(3)))
    record("leave", () => move(renderer, [WIDTH - 4, 430]))
    for (let index = 0; index < 4; index++) record(`tick b${index}`, () => elapse(renderer))
  }

  for (const [name, animation] of [
    ["", "row-colour 160ms linear"],
    [" with fill", "row-colour 160ms linear forwards"],
  ]) {
    it(`a keyframes animation of the colour of a row ends${name}`, () => {
      const plain: Scene = { rows: range(12), borders: "cells" }
      const style = { animation }
      expectEqualToWhole(plain, animationSteps({ ...plain, rowStyles: { 3: style, 4: style }, cells: { "3:1": RED } }))
    })
  }

  it("a hover that removes the colour of a row, and a commit that does", () => {
    const blue: Scene = { rows: range(12), borders: "cells", classes: { 3: "blue2", 4: "blue2", 6: "blue2" }, cells: { "4:1": RED } }
    const steps = (root, record) => {
      const renderer = root.renderer
      for (const row of [3, 4, 5, 3]) record(`hover ${row}`, () => move(renderer, center(row)))
      record("plain", () => rerender(root, { ...blue, classes: {} }), { ...blue, classes: {} })
      record("blue again", () => rerender(root, blue), blue)
      record("hover 6", () => move(renderer, center(6)))
      record("leave", () => move(renderer, [WIDTH - 4, 430]))
    }
    const on = expectEqualToWhole(blue, steps)
    expect(on.shots.find((shot) => shot.name === "hover 3").picture).not.toBe(on.shots.find((shot) => shot.name === "hover 5").picture)
    if (!verifying) expect(JSON.stringify(Object.values(on.counts).map((count) => count.reasons))).toContain("TextColourEnded")
  })
})

describeNative("a cell whose borders come to follow the colour that runs on its row", { timeout: TIMEOUT }, () => {
  const fading: Scene = { rows: range(12), borders: "cells", classes: { 3: "cfade", 4: "cfade" } }
  const current: Scene = { ...fading, cells: { "3:1": { borderColor: "currentColor" }, "3:3": { borderColor: "currentColor" } } }

  it("in the commit that is in the run, the ticks after it show what a build without retention shows", () => {
    const steps = (root, record) => {
      const renderer = root.renderer
      record("hover 3", () => move(renderer, center(3)))
      record("tick 0", () => elapse(renderer))
      record("current", () => commit(root, current), current)
      for (let index = 0; index < 8; index++) record(`tick ${index + 1}`, () => elapse(renderer))
      record("plain", () => commit(root, fading), fading)
      for (let index = 0; index < 8; index++) record(`tick b${index}`, () => elapse(renderer))
    }
    const on = expectEqualToWhole(fading, steps)
    expect(on.shots.find((shot) => shot.name === "tick 3").picture).not.toBe(on.shots.find((shot) => shot.name === "tick 8").picture)
  })

  it("under a group whose colour runs", () => {
    const grouped: Scene = { rows: range(12), borders: "cells", groups: true, groupClasses: { tbody: "cfade" } }
    const steps = (root, record) => {
      const renderer = root.renderer
      record("hover 3", () => move(renderer, center(3)))
      record("tick 0", () => elapse(renderer))
      record("current", () => rerender(root, { ...grouped, cells: { "3:1": { borderColor: "currentColor" } } }), { ...grouped, cells: { "3:1": { borderColor: "currentColor" } } })
      for (let index = 0; index < 8; index++) record(`tick ${index + 1}`, () => elapse(renderer))
    }
    expectEqualToWhole(grouped, steps)
  })
})

describeNative("a focus variant on a part of a collapsed table that makes its borders follow the text colour", { timeout: TIMEOUT }, () => {
  it("a row with a text colour that runs and a focus-within border with no colour of its own", () => {
    const fading: Scene = { rows: range(12), borders: "rows", classes: { 3: "cfw", 4: "cfw" } }
    const steps = (root, record) => {
      const renderer = root.renderer
      record("hover 3", () => move(renderer, center(3)))
      for (let index = 0; index < 4; index++) record(`tick ${index}`, () => elapse(renderer))
      record("focus", () => refs[3].querySelector("input").focus())
      for (let index = 0; index < 8; index++) record(`tick b${index}`, () => elapse(renderer))
      record("blur", () => refs[3].querySelector("input").blur())
      for (let index = 0; index < 8; index++) record(`tick c${index}`, () => elapse(renderer))
    }
    expectEqualToWhole({ ...fading, inputs: [3] }, steps)
  })
})

describeNative("parts of a collapsed table that are not the usual rows", { timeout: TIMEOUT }, () => {
  const walk = [2, 3, 4, 3, 5]

  for (const anonymous of ["rows", "cells"] as const) {
    for (const borders of ["cells", "current"] as const) {
      it(`an anonymous table of ${anonymous}, borders ${borders}: hovers and a commit show what a build without retention shows`, () => {
        const scene: Scene = { rows: range(12), anonymous, borders }
        const wide: Scene = { ...scene, cells: { "4:1": { borderRight: "5px solid #cc0000" }, "6:0": { borderTop: "4px solid #00aa00", color: "#0000ff" } } }
        const steps = (root, record) => {
          const renderer = root.renderer
          for (const row of walk) record(`hover ${row}`, () => move(renderer, center(row)))
          record("wide", () => rerender(root, wide), wide)
          record("hover 6", () => move(renderer, center(6)))
          record("hover 4", () => move(renderer, center(4)))
          record("narrow", () => rerender(root, scene), scene)
          record("hover 5", () => move(renderer, center(5)))
        }
        const on = expectEqualToWhole(scene, steps)
        expect(on.shots.find((shot) => shot.name === "wide").picture).not.toBe(on.shots[0].picture)
      })
    }
  }

  it("a col and a colgroup that change their border: the cells of the column, and the borders of the table, move", () => {
    const scene: Scene = { rows: range(12), borders: "cells", cols: { 1: {}, 2: {} } }
    const wide: Scene = { ...scene, cols: { 1: { borderLeft: "6px solid #cc0000" }, 2: { borderRight: "4px solid #0000ff" } } }
    const recoloured: Scene = { ...scene, cols: { 1: { borderLeft: "6px solid #00aa00" }, 2: {} } }
    const steps = (root, record) => {
      const renderer = root.renderer
      record("hover 3", () => move(renderer, center(3)))
      record("wide", () => rerender(root, wide), wide)
      record("hover 4", () => move(renderer, center(4)))
      record("recoloured", () => rerender(root, recoloured), recoloured)
      record("hover 5", () => move(renderer, center(5)))
      record("plain", () => rerender(root, scene), scene)
      record("hover 3 again", () => move(renderer, center(3)))
    }
    const on = expectEqualToWhole(scene, steps)
    expect(on.shots.find((shot) => shot.name === "wide").picture).not.toBe(on.shots[0].picture)
    expect(on.shots.find((shot) => shot.name === "recoloured").picture).not.toBe(on.shots.find((shot) => shot.name === "wide").picture)
  })

  it("a rowspan whose spanned row changes height", () => {
    const spanning: Scene = { rows: range(12), borders: "cells", spans: { "3:0": { rowSpan: 3 }, "6:1": { rowSpan: 2, colSpan: 2 } } }
    const taller: Scene = { ...spanning, grow: { 4: 30, 7: 20 } }
    const steps = (root, record) => {
      const renderer = root.renderer
      record("hover 3", () => move(renderer, center(3)))
      record("grow", () => rerender(root, taller), taller)
      record("hover 4", () => move(renderer, center(4)))
      record("hover 8", () => move(renderer, center(8)))
      record("shrink", () => rerender(root, spanning), spanning)
      record("hover 5", () => move(renderer, center(5)))
      record("hover 7", () => move(renderer, center(7)))
    }
    const on = expectEqualToWhole(spanning, steps)
    expect(on.shots.find((shot) => shot.name === "grow").boxes).not.toBe(on.shots[0].boxes)
  })
})
