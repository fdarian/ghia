/**
 * An element whose `content-visibility` was `auto` and is `hidden` is entered by the frame that finds `hidden` with the key
 * of the `auto` it was, and the build forgets that state: the frames after ask another key, so the record the frame leaves
 * would never match and the root above it was replayed with a structure that a build of the same state does not have.
 * Verifier on, whatever GPUIX_RETAIN_VERIFY says: a replayed frame that differs from a build of its state is a mismatch.
 */
import React from "react"
import { expect, it } from "vitest"
import { createTestRoot } from "../testing.js"
import { describeNative } from "./retained-harness.js"

type Style = Record<string, string | number>

const Page = ({ target }: { target: Style }) => (
  <div testId="case" style={{ display: "block", position: "relative", width: 400 }}>
    <div testId="before" style={{ display: "block", width: 20, height: 11 }} />
    <div testId="target" style={{ display: "block", margin: "13px 0 0 100px", padding: "7px 9px", border: "3px solid #000", ...target }}>
      <div testId="child" style={{ display: "block", width: 50, height: 50, position: "fixed", top: 0, left: 0 }} />
    </div>
    <div testId="after" style={{ display: "block", width: 30, height: 13 }} />
  </div>
)

describeNative("a content-visibility that goes from auto to another value", () => {
  for (const [name, hidden] of [
    ["hidden", { contentVisibility: "hidden" }],
    ["hidden with a contain-intrinsic-size", { contentVisibility: "hidden", containIntrinsicSize: "60px" }],
    ["visible", { contentVisibility: "visible" }],
  ] as const) {
    it(`is replayed as a build of the state shows it (${name})`, () => {
      const root = createTestRoot({ width: 700, height: 900 })
      try {
        root.renderer.setRetainVerify(true)
        root.render(<Page target={{ contentVisibility: "auto" }} />)
        root.renderer.flush()
        root.render(<Page target={hidden} />)
        for (let frame = 0; frame < 3; frame++) root.renderer.flush()
        expect(root.renderer.getRetainedCounters().replays, "a frame replayed what it kept").toBeGreaterThan(0)
        expect(root.renderer.getRetentionMismatches().join("\n")).toBe("")
        expect(root.renderer.getRetainedCounters().mismatches).toBe(0)
      } finally {
        root.unmount()
      }
    })
  }
})
