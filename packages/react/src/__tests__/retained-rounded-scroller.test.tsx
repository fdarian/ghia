// @ts-nocheck
/**
 * Roots in a scroller with rounded corners. A replay paints under the rectangle of the scroller's content mask, which cuts a
 * root that touches none of the corner squares exactly as the rounded mask does, and a root that reaches one is built. The
 * retention verifier, run on its own here whatever the environment says, builds every replayed frame once more with every
 * subtree built and has to find the same primitives and the same hitboxes: a hitbox that a replay puts under the rectangle of
 * the mask is the one a build puts under the rounded mask, since the pointer on a hitbox clear of the corners is cut by
 * straight edges either way. The pictures are those of the same page with retention off.
 */

import fs from "fs"
import React from "react"
import { describe, expect, it } from "vitest"
import { createTestRoot, hasNativeTestRenderer } from "../testing"
import { SHOTS_DIR } from "./test-utils.js"

const describeNative = hasNativeTestRenderer ? describe : describe.skip

const VIEW = { width: 300, height: 260 }
const TIMEOUT = 60_000
const COLUMNS = 8
const THUMB = { width: 96, height: 54, gap: 6 }

function Bin({ absolute }: { absolute: boolean }) {
  const rows = []
  for (let row = 0; row < 12; row += 1) {
    const thumbs = []
    for (let column = 0; column < COLUMNS; column += 1) {
      thumbs.push(
        <div
          key={column}
          testId={`thumb-${row}-${column}`}
          style={{
            width: THUMB.width,
            height: THUMB.height,
            flexShrink: 0,
            borderRadius: 4,
            backgroundColor: column % 2 === row % 2 ? "#242430" : "#2c2c3a",
            display: "flex",
            alignItems: "center",
            justifyContent: "center",
          }}
        >
          <div style={{ fontSize: 10, color: "#bbbbcc" }}>{`${row}-${column}`}</div>
        </div>,
      )
    }
    rows.push(
      <div
        key={row}
        style={{
          display: "flex",
          flexDirection: "row",
          gap: THUMB.gap,
          width: COLUMNS * THUMB.width + (COLUMNS - 1) * THUMB.gap,
          flexShrink: 0,
        }}
      >
        {thumbs}
      </div>,
    )
  }
  const bin = (
    <div
      testId="bin"
      style={{
        width: 260,
        height: 220,
        overflow: "scroll",
        display: "flex",
        flexDirection: "column",
        gap: THUMB.gap,
        padding: 8,
        borderRadius: 8,
        borderWidth: 1,
        borderColor: "#444455",
        borderStyle: "solid",
        backgroundColor: "#1c1c24",
        ...(absolute ? { position: "absolute", left: 20, top: 20 } : {}),
      }}
    >
      {rows}
    </div>
  )
  return absolute ? <div style={{ position: "relative", width: 300, height: 260 }}>{bin}</div> : <div style={{ padding: 20 }}>{bin}</div>
}

function run(absolute: boolean, retention: boolean) {
  const root = createTestRoot(VIEW)
  const renderer = root.renderer
  try {
    if (!retention) renderer.setRetainEnabled(false)
    else renderer.setRetainVerify(true)
    root.render(<Bin absolute={absolute} />)
    for (let frame = 0; frame < 5; frame++) renderer.flush()
    renderer.dispatchNativeEvents()
    const bin = renderer.findByTestId("bin")
    const shots = []
    const shoot = (name: string) => {
      const file = `${SHOTS_DIR}/retained-rounded-scroller-${process.pid}-${absolute}-${retention}-${name}.png`
      fs.rmSync(file, { force: true })
      renderer.captureScreenshot(file)
      shots.push(fs.readFileSync(file))
      fs.rmSync(file, { force: true })
    }
    shoot("mounted")
    for (const [index, offset] of [0, 3, 20, 61, 140, 300, 90, 10, 0].entries()) {
      renderer.scrollTo(bin.id, offset, offset, "instant")
      renderer.flush()
      renderer.flush()
      shoot(`scrolled-${index}`)
    }
    const under = [20, 40, 100, 200, 235].flatMap((y) => [30, 130, 250].map((x) => renderer.getElementsAt(x, y)))
    return { shots, under, counters: renderer.getRetainedCounters(), mismatches: renderer.getRetentionMismatches() }
  } finally {
    root.unmount()
  }
}

describeNative("roots in a scroller with rounded corners", { timeout: TIMEOUT }, () => {
  for (const absolute of [false, true]) {
    it(`${absolute ? "an absolutely positioned" : "an in-flow"} scroller: the verifier finds what a build has, and the pictures are those of retention off`, () => {
      const retained = run(absolute, true)
      const built = run(absolute, false)
      expect(retained.counters.replays, JSON.stringify(retained.counters)).toBeGreaterThan(0)
      expect(retained.counters.verified, JSON.stringify(retained.counters)).toBeGreaterThan(0)
      expect(retained.mismatches).toEqual([])
      expect(retained.under).toEqual(built.under)
      expect(retained.shots.length).toBe(built.shots.length)
      retained.shots.forEach((shot, index) => expect(shot.equals(built.shots[index]), `picture ${index}`).toBe(true))
    })
  }
})
