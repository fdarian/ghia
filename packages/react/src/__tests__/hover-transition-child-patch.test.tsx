// @ts-nocheck
/**
 * A row whose hover only paints, holding a child with Tailwind's bare `transition` (a list that names an opacity, a transform and a
 * filter beside the colours), is a patch root: a transition list lifts nothing, only a run of an opacity or a transform that is current
 * does (`events/hover_paint.rs` `restyles_beyond_hover`, patch-frames.md "Hover patches"). A commit that starts such a run on the child
 * is a frame built whole, and the root that holds the child is no patch root while the run is current (`Retain::runs_a_lift_in`),
 * so the child is a unit of its own run and its ticks are patches of it. What the page shows is what patching off draws at each instant.
 */

import fs from "fs"
import React from "react"
import { describe, expect, it } from "vitest"
import { flushSync } from "../index"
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
/** Over the row 1 and not its child, over the child of the row 1, and outside every row. */
const ON = [20, 60] as const
const ON_CHILD = [108, 60] as const
const OFF = [250, 230] as const

/** Tailwind v4's `transition` utility: its list and its duration. */
const TAILWIND = [
  "color",
  "background-color",
  "border-color",
  "outline-color",
  "text-decoration-color",
  "fill",
  "stroke",
  "opacity",
  "box-shadow",
  "transform",
  "translate",
  "scale",
  "rotate",
  "filter",
  "backdrop-filter",
]
  .join(", ")

/** As v4 writes it: the duration and the timing function are `var()` (set on the column below), which lift nothing. */
const TRANSITION = {
  transitionProperty: TAILWIND,
  transitionTimingFunction: "var(--tw-ease, var(--default-transition-timing-function))",
  transitionDuration: "var(--tw-duration, var(--default-transition-duration))",
}

type Run = "none" | "opacity" | "transform"

let start!: (run: Run) => void
let startOnRow!: (run: Run) => void

/** What the child of the row 1 shows while `run` is current, and what it shows at rest. */
function childStyle(run: Run, index: number, started: Run) {
  const on = started === run && index === 1
  return {
    marginLeft: 100,
    width: 16,
    height: 16,
    backgroundColor: "#2563eb",
    ...TRANSITION,
    opacity: run === "opacity" && on ? 0.3 : 1,
    transform: run === "transform" && on ? "translateX(-30px) scale(1.5)" : "none",
  }
}

function Page(props: { run: Run }) {
  const [started, setStarted] = React.useState<Run>("none")
  start = (next) => flushSync(() => setStarted(next))
  return (
    <div
      testId="column"
      style={{
        width: 200,
        height: ROW * COUNT,
        flexDirection: "column",
        overflow: "hidden",
        "--default-transition-duration": `${DURATION}ms`,
        "--default-transition-timing-function": "linear",
      }}
    >
      {Array.from({ length: COUNT }, (_, index) => (
        <div
          key={index}
          testId={`row-${index}`}
          style={{ width: 150, height: ROW, flexShrink: 0, backgroundColor: "#223344", hover: { backgroundColor: "#664422" } }}
        >
          <div testId={`child-${index}`} style={childStyle(props.run, index, started)} />
        </div>
      ))}
    </div>
  )
}

/** The row 1 holds a child that starts no run of its own, and its row paints on hover: a patch root with a transition list inside. */
function Rest() {
  return <Page run="none" />
}

async function open(page: React.ReactElement, patch: boolean) {
  const root = createTestRoot({ width: 300, height: 260 })
  const renderer = root.renderer
  renderer.clockPause()
  root.render(page)
  renderer.dispatchNativeEvents()
  renderer.flush()
  renderer.setA11yActive(false)
  renderer.setPatchEnabled(patch)
  // Frames that record the page, so the rows are known to the frames that follow.
  move(renderer, ...ON)
  elapse(renderer, FRAME * 4)
  move(renderer, ...OFF)
  elapse(renderer, FRAME * 4)
  renderer.dispatchNativeEvents()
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
  const file = `${SHOTS_DIR}/hover-transition-child-patch-${process.pid}-${name}.png`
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
    refused: after.refused - before.refused,
    painted: after.painted - before.painted,
  }
}

describeNative("a row that paints on hover, holding a child with Tailwind's transition", { timeout: TIMEOUT }, () => {
  unverified("is a patched frame for the hover, and for the leave", async () => {
    const root = await open(<Rest />, true)
    const renderer = root.renderer
    try {
      const enter = frames(renderer, () => move(renderer, ...ON))
      expect(enter.patched, "the hover").toBe(1)
      expect(enter.painted, "no frame is built whole").toBe(0)
      expect(enter.refused).toBe(0)
      const leave = frames(renderer, () => move(renderer, ...OFF))
      expect(leave.patched, "the leave").toBe(1)
      expect(leave.painted).toBe(0)
      // Onto the child, which is in the row: the row is hovered, and the child declares no hover.
      const child = frames(renderer, () => move(renderer, ...ON_CHILD))
      expect(child.patched).toBe(1)
      expect(child.painted).toBe(0)
      expect(renderer.getRetainedCounters().mismatches).toBe(0)
    } finally {
      root.unmount()
    }
  })

  for (const run of ["opacity", "transform"] as const) {
    /** The page at each instant of: the row hovered, a commit that starts a run of `run` on its child, the run, a hover of another row in it, its end. */
    async function play(patch: boolean) {
      const root = await open(<Page run={run} />, patch)
      const renderer = root.renderer
      const shots: Record<string, string> = {}
      const counts: Record<string, ReturnType<typeof frames>> = {}
      try {
        const at = (name: string, step: () => void) => {
          counts[name] = frames(renderer, step)
          shots[name] = picture(renderer, `${run}-${patch}-${name}`)
        }
        at("hover", () => move(renderer, ...ON))
        at("start", () => {
          start(run)
          renderer.dispatchNativeEvents()
          renderer.drawFrame()
        })
        for (let tick = 1; tick <= 12; tick++) at(`tick-${tick}`, () => elapse(renderer, FRAME))
        // A hover of the row while the run is current: the row is no patch root, and the picture is the same.
        at("leave-in-run", () => move(renderer, ...OFF))
        at("hover-in-run", () => move(renderer, ...ON))
        at("end", () => elapse(renderer, FRAME * 3))
        at("after", () => elapse(renderer, FRAME * 6))
        // What the commit left declared (an opacity below 1, a transform) lifts the child for good, so the row is no patch root; the commit that
        // takes it back starts a run of its own, and after that run the row is one again.
        at("restore", () => {
          start("none")
          renderer.dispatchNativeEvents()
          renderer.drawFrame()
        })
        at("restore-run", () => elapse(renderer, FRAME * 14))
        at("leave", () => move(renderer, ...OFF))
        at("hover-again", () => move(renderer, ...ON))
        // The first hover after the run is a frame that finds the root again: the next is a patch.
        at("leave-again", () => move(renderer, ...OFF))
        at("patched-hover", () => move(renderer, ...ON))
        at("patched-leave", () => move(renderer, ...OFF))
        return { shots, counts, mismatches: renderer.getRetainedCounters().mismatches }
      } finally {
        root.unmount()
      }
    }

    it(`shows what patching off shows at every instant of a ${run} run on the child`, async () => {
      const on = await play(true)
      const off = await play(false)
      for (const name of Object.keys(off.shots)) expect(on.shots[name] === off.shots[name], name).toBe(true)
      expect(on.mismatches).toBe(0)
      // The run is on screen: the first and the middle ticks differ.
      expect(off.shots["tick-6"]).not.toEqual(off.shots.start)
      expect(off.shots["tick-6"]).not.toEqual(off.shots.after)
    })

    unverified(`patches the ticks of a ${run} run, and the row's hover after it, as it was`, async () => {
      const { counts } = await play(true)
      if (process.env.SHOW_COUNTS) console.log(run, JSON.stringify(counts))
      expect(counts.hover.patched, "the row's hover before the run").toBe(1)
      expect(counts.hover.painted).toBe(0)
      // The commit is built whole, and the run that it starts has the child for its unit from the frame after the next.
      expect(counts.start.painted, "the commit starts a run: a frame built whole").toBeGreaterThan(0)
      const ticks = Array.from({ length: 12 }, (_, index) => counts[`tick-${index + 1}`])
      // A run is 200 ms: 12 ticks of 16 ms. The ticks that are not built whole are patches, and the first ones may be built whole
      // while the child is made a unit of its own.
      expect(ticks.filter((tick) => tick.patched > 0).length, "most ticks of the run are patches").toBeGreaterThanOrEqual(8)
      expect(counts["patched-hover"].patched, "the row's hover after the run is patched again").toBe(1)
      expect(counts["patched-hover"].painted).toBe(0)
      expect(counts["patched-leave"].patched).toBe(1)
      expect(counts["patched-leave"].painted).toBe(0)
    })
  }
})
