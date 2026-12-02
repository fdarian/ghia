// @ts-nocheck
/**
 * A row that paints on hover and holds a design-system button (a `:focus-visible` outline or a Tailwind v4 ring, an `:active` background, a
 * `:disabled` opacity) is a patch root while the button is enabled: a state block that declares only what cannot lift (colours, shadows,
 * outlines) restacks nothing, and `disabled` and `enabled` are read in the state the control is in (`hover_paint::state_restacks`,
 * patch-frames.md "Patch roots"). A block that can lift (`active: { transform }`, `focus: { opacity }`) keeps the row whole, and so does
 * a disabled button, whose `disabled: { opacity }` applies.
 *
 * Every picture is that of patching off: the row is drawn as a patch, built whole, or over a button whose state changed (disabled
 * toggled between hovers, focus-visible by Tab, pressed) in between.
 */

import fs from "fs"
import React from "react"
import { describe, expect, it } from "vitest"
import { createTestRoot, hasNativeTestRenderer } from "../testing"
import { SHOTS_DIR } from "./test-utils.js"

const describeNative = hasNativeTestRenderer ? describe : describe.skip
// Under the retention verifier a patch is compared with the frame built whole after it: the cases that count frames skip there, and
// every case checks `mismatches`.
const verifying = process.env.GPUIX_RETAIN_VERIFY !== undefined
const unverified = it.skipIf(verifying)

const ROW = 30
const COUNT = 6
const FRAME = 16
const TIMEOUT = 60_000
const OFF = [250, 230] as const

const rowPoint = (row: number) => [20, row * ROW + ROW / 2] as const
const buttonPoint = (row: number) => [120, row * ROW + ROW / 2] as const

type Variant = "idiom" | "ring" | "scales-when-pressed" | "fades-when-focused"

const BUTTON: Record<Variant, Record<string, unknown>> = {
  /** shadcn's: an outline when focused by the keyboard, a pressed background, and a disabled button that fades and takes no pointer. */
  idiom: {
    focusVisible: { outlineWidth: 2, outlineStyle: "solid", outlineOffset: 2, outlineColor: "#93c5fd" },
    active: { backgroundColor: "#1d4ed8" },
    disabled: { opacity: 0.5, pointerEvents: "none" },
  },
  /** Tailwind v4's `focus-visible:ring-2`: a `box-shadow` built from `var()`s that custom properties of the button give. */
  ring: {
    "--tw-ring-color": "#93c5fd",
    "--tw-ring-shadow": "0 0 0 2px var(--tw-ring-color)",
    focusVisible: { boxShadow: "var(--tw-ring-shadow)" },
    active: { backgroundColor: "#1d4ed8" },
    disabled: { opacity: 0.5 },
  },
  "scales-when-pressed": { active: { transform: "scale(0.95)" } },
  "fades-when-focused": { focus: { opacity: 0.6 } },
}

function Page({ variant, disabled }: { variant: Variant; disabled: number[] }) {
  return (
    <div style={{ width: 200, flexDirection: "column", backgroundColor: "#ffffff" }}>
      {Array.from({ length: COUNT }, (_, index) => (
        <div
          key={index}
          testId={`row-${index}`}
          style={{ height: ROW, flexShrink: 0, backgroundColor: "#ffffff", hover: { backgroundColor: "#e4e4e7" } }}
        >
          <button
            testId={`button-${index}`}
            disabled={disabled.includes(index)}
            style={{
              marginLeft: 100,
              marginTop: 7,
              width: 40,
              height: 16,
              backgroundColor: "#2563eb",
              borderRadius: 4,
              ...BUTTON[variant],
            }}
          />
        </div>
      ))}
    </div>
  )
}

function move(renderer, point: readonly [number, number]) {
  renderer.nativeSimulateMouseMove(point[0], point[1])
  renderer.dispatchNativeEvents()
  renderer.drawFrame()
}

function elapse(renderer, ms: number) {
  for (let left = ms; left > 0; left -= FRAME) {
    renderer.clockAdvance(Math.min(FRAME, left))
    renderer.drawFrame()
  }
}

/** Frames that record the page, so the rows are in the plan of the frames that follow. */
function warm(renderer) {
  for (let row = 0; row < COUNT; row++) {
    move(renderer, rowPoint(row))
    elapse(renderer, FRAME * 4)
    move(renderer, OFF)
    elapse(renderer, FRAME * 4)
  }
}

function picture(renderer, name: string): string {
  const file = `${SHOTS_DIR}/hover-state-variants-patch-${process.pid}-${name}.png`
  fs.rmSync(file, { force: true })
  renderer.captureShownFrame(file)
  const bytes = fs.readFileSync(file)
  fs.rmSync(file, { force: true })
  return bytes.toString("base64")
}

const sum = (reasons: string) => Object.values(JSON.parse(reasons)).reduce((a: number, b: number) => a + b, 0)

function counters(renderer) {
  const patches = renderer.getPatchCounters()
  return { patched: patches.patchedFrames, refused: sum(patches.declines) + sum(patches.unpatchable), unpatchable: patches.unpatchable }
}

type Run = { root: ReturnType<typeof createTestRoot>; renderer: any; variant: Variant }

type Step = [name: string, act: (run: Run) => void]

/** What each step did, in frames, and the picture after it. */
function play(variant: Variant, steps: Step[], patch: boolean, initiallyDisabled: number[] = []) {
  const root = createTestRoot({ width: 300, height: 260 })
  const renderer = root.renderer
  try {
    renderer.clockPause()
    root.render(<Page variant={variant} disabled={initiallyDisabled} />)
    renderer.dispatchNativeEvents()
    renderer.flush()
    renderer.setA11yActive(false)
    renderer.setPatchEnabled(patch)
    warm(renderer)
    renderer.dispatchNativeEvents()
    const shots: Record<string, string> = {}
    const counts: Record<string, { patched: number; refused: number }> = {}
    const run: Run = { root, renderer, variant }
    for (const [name, act] of steps) {
      const before = counters(renderer)
      act(run)
      const after = counters(renderer)
      counts[name] = { patched: after.patched - before.patched, refused: after.refused - before.refused }
      shots[name] = picture(renderer, `${variant}-${patch}-${name}`)
    }
    return { shots, counts, mismatches: renderer.getRetainedCounters().mismatches }
  } finally {
    root.unmount()
  }
}

const hover = (row: number): Step => [`hover-${row}`, (run) => move(run.renderer, rowPoint(row))]
const leave: Step = ["leave", (run) => move(run.renderer, OFF)]
const setDisabled = (name: string, disabled: number[]): Step => [
  name,
  (run) => {
    run.root.render(<Page variant={run.variant} disabled={disabled} />)
    run.renderer.dispatchNativeEvents()
    run.renderer.drawFrame()
  },
]

const WALK: Step[] = [hover(0), hover(1), hover(2), hover(3), leave, hover(4), hover(5), hover(4), hover(0), leave]

/** The pictures are patching off's, and the page is not the one that the hover is drawn from for any step. */
function same(on, off) {
  for (const step of Object.keys(off.shots)) expect(on.shots[step] === off.shots[step], `patched ${step}`).toBe(true)
  expect(on.mismatches).toBe(0)
}

describeNative("a hover row that holds a design-system button", { timeout: TIMEOUT }, () => {
  for (const variant of ["idiom", "ring"] as const) {
    it(`${variant}: shows what patching off shows`, () => {
      const on = play(variant, WALK, true)
      const off = play(variant, WALK, false)
      same(on, off)
      expect(off.shots["hover-1"]).not.toEqual(off.shots.leave)
    })

    unverified(`${variant}: every crossing is a patched frame`, () => {
      const walk = play(variant, WALK, true)
      for (const [step, count] of Object.entries(walk.counts)) {
        expect(count.patched, `${step} is patched`).toBe(1)
        expect(count.refused, `${step} is declined by nothing`).toBe(0)
      }
    })
  }

  it("a disabled button's row is built whole and shows what patching off shows", () => {
    const on = play("idiom", WALK, true, [2])
    const off = play("idiom", WALK, false, [2])
    same(on, off)
  })

  unverified("the crossings into and out of the row of a disabled button are built whole, the row beside it is not the reason", () => {
    const steps: Step[] = [hover(0), hover(1), hover(2), hover(3), hover(4), hover(5)]
    const walk = play("idiom", steps, true, [2])
    expect(walk.counts["hover-2"].patched, "into the disabled row").toBe(0)
    expect(walk.counts["hover-3"].patched, "out of the disabled row").toBe(0)
    expect(walk.counts["hover-2"].refused).toBeGreaterThan(0)
  })

  it("follows a button that is disabled and enabled between hovers", () => {
    const steps: Step[] = [
      hover(1),
      hover(2),
      setDisabled("disable-2", [2]),
      hover(3),
      hover(2),
      hover(1),
      setDisabled("disable-1-enable-2", [1]),
      hover(2),
      hover(1),
      hover(0),
      setDisabled("enable", []),
      hover(1),
      hover(2),
      leave,
    ]
    for (const variant of ["idiom", "ring"] as const) {
      const on = play(variant, steps, true)
      const off = play(variant, steps, false)
      same(on, off)
      expect(off.shots["disable-2"], "a disabled button fades").not.toEqual(off.shots["hover-2"])
    }
  })

  it("follows a button that is disabled while its row is hovered", () => {
    const steps: Step[] = [
      hover(2),
      setDisabled("disable-under-pointer", [2]),
      hover(3),
      hover(2),
      setDisabled("enable-under-pointer", []),
      hover(1),
      hover(2),
      leave,
    ]
    same(play("idiom", steps, true), play("idiom", steps, false))
  })

  for (const variant of ["scales-when-pressed", "fades-when-focused"] as const) {
    it(`${variant}: the row is built whole and shows what patching off shows`, () => {
      same(play(variant, WALK, true), play(variant, WALK, false))
    })

    unverified(`${variant}: no crossing is a patched frame`, () => {
      const walk = play(variant, WALK, true)
      for (const [step, count] of Object.entries(walk.counts)) expect(count.patched, step).toBe(0)
    })
  }

  it("shows what patching off shows while a button is focused by the keyboard and pressed", () => {
    const tab: Step = ["tab", (run) => run.renderer.simulateKeystrokes("Tab")]
    const press = (row: number): Step => [`press-${row}`, (run) => run.renderer.nativeSimulateMouseDown(...buttonPoint(row))]
    const release = (row: number): Step => [`release-${row}`, (run) => run.renderer.nativeSimulateMouseUp(...buttonPoint(row))]
    const steps: Step[] = [
      hover(1),
      tab,
      hover(2),
      tab,
      hover(3),
      press(3),
      hover(4),
      release(4),
      hover(1),
      ["tab-again", (run) => run.renderer.simulateKeystrokes("Tab")],
      leave,
      hover(5),
      press(5),
      leave,
      release(5),
      hover(0),
    ]
    for (const variant of ["idiom", "ring"] as const) {
      const on = play(variant, steps, true)
      const off = play(variant, steps, false)
      same(on, off)
      expect(off.shots.tab, "the focus ring is drawn").not.toEqual(off.shots["hover-1"])
      expect(off.shots["press-3"], "the pressed background is drawn").not.toEqual(off.shots["hover-3"])
    }
  })
})
