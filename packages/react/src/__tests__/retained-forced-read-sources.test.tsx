// @ts-nocheck
/**
 * A read of geometry that the window has a change to show for runs a layout pass: it builds what changed and takes the
 * sources of the next frame like a frame does (`Sources::measured` and `Sources::relevance`). What it takes, a painted frame
 * after it must still act on: a container that was resized and an element a read forced and released. Each test puts a
 * forced read between two painted frames and expects the frame after it, its boxes and its picture to be those of a build of the
 * same state (and, under GPUIX_RETAIN_VERIFY, no mismatch).
 */

import React from "react"
import { expect, it } from "vitest"
import { describeNative, RED, setup } from "./retained-harness.js"

/** A line of text that a container query hides without moving anything. */
const Sign = ({ id, hideFrom }: { id: string; hideFrom: number }) => (
  <div testId={id} style={{ height: 14, width: 60, "@container": { [`(min-width: ${hideFrom}px)`]: { visibility: "hidden" } } }}>
    <div>{id}</div>
  </div>
)

/** Blocks of fixed boxes to give the frames something to replay. */
const Blocks = () => (
  <>
    {Array.from({ length: 10 }, (_, index) => (
      <div key={index} style={{ width: 120, height: 16, flexShrink: 0, backgroundColor: "#335577" }}>
        <div>{`block ${index}`}</div>
      </div>
    ))}
  </>
)

describeNative("a forced read between two painted frames", () => {
  const passes = (renderer) => renderer.getLayoutPassCount()

  for (const readAfterFrame of [false, true]) {
    it(`leaves a container's resize to the next frame (the read ${readAfterFrame ? "follows the frame that recorded it" : "comes first"})`, () => {
      const render = (width: number, tail: number) => (
        <div testId="container" style={{ containerType: "inline-size", width }}>
          <Blocks />
          <Sign id="sign" hideFrom={400} />
          <div testId="tail" style={{ height: tail, width: 10 }} />
        </div>
      )
      const { renderer, render: rerender, settle, bounds, snapshot, expectWhatABuildShows, finish, unmount } = setup(render(300, 0))
      try {
        settle()
        expect(renderer.getPaintedText()).toContain("sign")
        renderer.setInlineDraws(false)
        try {
          if (readAfterFrame) {
            rerender(render(600, 0))
            renderer.drawFrame()
          }
          rerender(render(600, 30))
          const before = passes(renderer)
          expect(bounds("tail").height).toBe(30)
          expect(passes(renderer) - before, "the read ran a layout pass").toBeGreaterThan(0)
          renderer.drawFrame()
          expect(renderer.getPaintedText(), "the container is wide now").not.toContain("sign")
        } finally {
          renderer.setInlineDraws(true)
        }
        settle()
        expectWhatABuildShows("forced-read-container", ["container", "tail"])
        finish(false)
      } finally {
        unmount()
      }
    })
  }

  it("keeps what two reads of different content-visibility hosts forced, between two painted frames", () => {
    const scene = (lift: number, grow: number) => (
      <div style={{ width: 640, display: "flex", flexDirection: "column" }}>
        <div testId="lift" style={{ height: 20 + lift, flexShrink: 0 }} />
        <Blocks />
        <div testId="held-a" style={{ contentVisibility: "hidden", containIntrinsicSize: "30px", flexShrink: 0 }}>
          <div testId="in-a" style={{ height: 40 + grow, width: 40, backgroundColor: RED }} />
        </div>
        <div testId="held-b" style={{ contentVisibility: "hidden", containIntrinsicSize: "30px", flexShrink: 0 }}>
          <div testId="in-b" style={{ height: 50, width: 40, backgroundColor: RED }} />
        </div>
        <div testId="after" style={{ height: 20, flexShrink: 0 }} />
      </div>
    )
    const { renderer, render: rerender, settle, bounds, expectWhatABuildShows, finish, unmount } = setup(scene(0, 0))
    try {
      settle()
      renderer.setInlineDraws(false)
      try {
        // A change that moves a box ends the pass a read shares with the reads after it, so each of these starts its own.
        rerender(scene(10, 0))
        expect(bounds("in-a").height, "the read forces the first host").toBe(40)
        rerender(scene(20, 5))
        expect(bounds("in-b").height, "the read forces the second, and releases the first").toBe(50)
        renderer.drawFrame()
      } finally {
        renderer.setInlineDraws(true)
      }
      settle()
      expectWhatABuildShows("forced-read-hosts", ["held-a", "held-b", "after"])
      finish(false)
    } finally {
      unmount()
    }
  })
})
