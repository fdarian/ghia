// @ts-nocheck
/**
 * A card that is `position: relative` with `z-index: auto` and paints on hover, holding an `absolute` badge, is a patch root: it paints as
 * a stacking context at 0 (CSS 2.1 Appendix E), so what it lifts stays in it, while nothing in it can have another `z-index`
 * (`layout/stacking.rs` `is_context_candidate`, `Retain::forms_pseudo_context`, patch-frames.md "Hover patches"). Where one can (a badge at
 * `z-index: 1` or -1, one that a hover, a run or a `var()` gives a `z-index`) the card is refused, as it was, because its badge sorts in
 * the context around it.
 *
 * Paint and hit order must be what they were whichever way the card is drawn: the pictures are those of patching off, and those of the
 * same page with the cards at `z-index: 0` (a real context). `GHIA_SHOT_HASHES=<file>` writes a hash of every picture, to compare two
 * builds of the addon.
 */

import crypto from "crypto"
import fs from "fs"
import React from "react"
import { afterAll, describe, expect, it } from "vitest"
import { createTestRoot, hasNativeTestRenderer } from "../testing"
import { SHOTS_DIR } from "./test-utils.js"

const describeNative = hasNativeTestRenderer ? describe : describe.skip
// Under the retention verifier a frame that replays roots is built a second time and a patch is compared with the frame built whole
// after it: the cases that count frames skip there, and every case checks `mismatches`.
const verifying = process.env.GPUIX_RETAIN_VERIFY !== undefined
const unverified = it.skipIf(verifying)

const CARD = 40
const COUNT = 4
const FRAME = 16
const TIMEOUT = 60_000

/** Over the card 1 and not its badge, over the badge of the card 1 where it overlaps the card 2, and outside every card. */
const ON_CARD = [20, CARD + 20] as const
const ON_OVERLAP = [120, CARD * 2 + 6] as const
const ON_BADGE = [120, CARD + 36] as const
const ON_FIRST = [20, 20] as const
const OFF = [250, 230] as const

type Scene = {
  /** What the badge of each card is given besides its place. */
  badge: Record<string, unknown>
  /** What the card is given besides its place and its hover. */
  card?: Record<string, unknown>
  /** Beside the badge, a box in the card that makes a context of its own and holds a badge of its own at `z-index: 5`. */
  nested?: boolean
  /** The cards are real contexts at 0: what the card at `auto` has to paint as. */
  real?: boolean
}

const BADGE = { position: "absolute", left: 100, top: 30, width: 40, height: 24, backgroundColor: "#22aa66" }

function Page({ scene }: { scene: Scene }) {
  return (
    <div testId="column" style={{ width: 200, flexDirection: "column", backgroundColor: "#ffffff" }}>
      {Array.from({ length: COUNT }, (_, index) => (
        <div
          key={index}
          testId={`card-${index}`}
          style={{
            position: "relative",
            ...(scene.real ? { zIndex: 0 } : {}),
            width: 150,
            height: CARD,
            flexShrink: 0,
            backgroundColor: "#223344",
            hover: { backgroundColor: "#664422" },
            ...scene.card,
          }}
        >
          <div testId={`badge-${index}`} style={{ ...BADGE, ...scene.badge }} />
          {scene.nested ? (
            <div style={{ position: "relative", opacity: 0.9, width: 30, height: 10 }}>
              <div style={{ position: "absolute", zIndex: 5, left: 90, top: 14, width: 30, height: 30, backgroundColor: "#aa22aa" }} />
            </div>
          ) : null}
        </div>
      ))}
      {/* In flow, over which the badge of the last card paints. */}
      <div testId="tail" style={{ width: 150, height: CARD, marginTop: -10, backgroundColor: "#aa2222" }} />
    </div>
  )
}

function move(renderer, x: number, y: number) {
  renderer.nativeSimulateMouseMove(x, y)
  renderer.dispatchNativeEvents()
  renderer.drawFrame()
}

function elapse(renderer, ms: number) {
  for (let left = ms; left > 0; left -= FRAME) {
    renderer.clockAdvance(Math.min(FRAME, left))
    renderer.drawFrame()
  }
}

async function open(scene: Scene, patch: boolean) {
  const root = createTestRoot({ width: 300, height: 260 })
  const renderer = root.renderer
  renderer.clockPause()
  root.render(<Page scene={scene} />)
  renderer.dispatchNativeEvents()
  renderer.flush()
  renderer.setA11yActive(false)
  renderer.setPatchEnabled(patch)
  // Frames that record the page, so the cards are known to the frames that follow: the first hover of a root that no frame has hovered
  // is built whole.
  for (let index = 0; index < COUNT; index++) {
    move(renderer, 20, CARD * index + 20)
    elapse(renderer, FRAME * 4)
    move(renderer, ...OFF)
    elapse(renderer, FRAME * 4)
  }
  renderer.dispatchNativeEvents()
  return root
}

/** The frame that was drawn last as it is: `captureScreenshot` refreshes the window and would capture a frame built whole. */
function picture(renderer, name: string): string {
  const file = `${SHOTS_DIR}/hover-positioned-patch-${process.pid}-${name}.png`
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

const hashes: Record<string, string> = {}

/** The page at each instant of a walk of the pointer over the cards, their badges and the places where they overlap. */
async function play(name: string, scene: Scene, patch: boolean) {
  const root = await open(scene, patch)
  const renderer = root.renderer
  const shots: Record<string, string> = {}
  const counts: Record<string, ReturnType<typeof frames>> = {}
  try {
    const at = (step: string, point: readonly [number, number]) => {
      counts[step] = frames(renderer, () => move(renderer, ...point))
      shots[step] = picture(renderer, `${name}-${patch}-${step}`)
      hashes[`${name}/${patch ? "patch" : "whole"}/${step}`] = crypto.createHash("sha1").update(shots[step]).digest("hex")
    }
    at("hover", ON_CARD)
    at("leave", OFF)
    // Over the badge of the card 0 where the card 1 is, and over the badge of the card 1 where the card 2 is: the card that is
    // later in the tree is on top of a badge that is at `auto`.
    at("hover-overlap", ON_OVERLAP)
    at("hover-badge", ON_BADGE)
    at("leave-overlap", OFF)
    at("hover-first", ON_FIRST)
    at("hover-again", ON_CARD)
    return { shots, counts, mismatches: renderer.getRetainedCounters().mismatches }
  } finally {
    root.unmount()
  }
}

const SCENES: Record<string, Scene> = {
  card: { badge: {} },
  "zero-badge": { badge: { zIndex: 0 } },
  "transition-colour": { badge: { transition: "color 1s, background-color 1s" } },
  nested: { badge: {}, nested: true },
}

/** The cards are refused: something in them can have a `z-index` other than 0. */
const REFUSED: Record<string, Scene> = {
  "z-one": { badge: { zIndex: 1 } },
  "z-below": { badge: { zIndex: -1 } },
  "z-hover": { badge: { hover: { zIndex: 3 } } },
  "z-transition-all": { badge: { zIndex: 0, transition: "all 1s" } },
  "z-card": { badge: {}, card: { focus: { zIndex: 2 } } },
}

afterAll(() => {
  if (process.env.GHIA_SHOT_HASHES) fs.writeFileSync(process.env.GHIA_SHOT_HASHES, JSON.stringify(hashes, null, 2))
})

describeNative("a relative card that paints on hover, holding an absolute badge", { timeout: TIMEOUT }, () => {
  for (const [name, scene] of Object.entries(SCENES)) {
    it(`${name}: shows what patching off shows, and what the same cards at z-index 0 show`, async () => {
      const on = await play(name, scene, true)
      const off = await play(name, scene, false)
      const real = await play(`${name}-real`, { ...scene, real: true }, false)
      for (const step of Object.keys(off.shots)) {
        expect(on.shots[step] === off.shots[step], `patched ${step}`).toBe(true)
        expect(real.shots[step] === off.shots[step], `real context ${step}`).toBe(true)
      }
      expect(on.mismatches).toBe(0)
      // The hover is on screen.
      expect(off.shots.hover).not.toEqual(off.shots.leave)
    })

    unverified(`${name}: the hover and the leave are patched frames`, async () => {
      const { counts } = await play(name, scene, true)
      if (process.env.SHOW_COUNTS) console.log(name, JSON.stringify(counts))
      for (const step of ["hover", "leave", "hover-overlap", "hover-badge", "leave-overlap", "hover-first", "hover-again"]) {
        expect(counts[step].patched, step).toBe(1)
        expect(counts[step].painted, `${step} builds no frame whole`).toBe(0)
        expect(counts[step].refused, `${step} is refused by nothing`).toBe(0)
      }
    })
  }

  for (const [name, scene] of Object.entries(REFUSED)) {
    it(`${name}: is refused, and shows what patching off shows`, async () => {
      const on = await play(name, scene, true)
      const off = await play(name, scene, false)
      for (const step of Object.keys(off.shots)) expect(on.shots[step] === off.shots[step], step).toBe(true)
      expect(on.mismatches).toBe(0)
      expect(off.shots.hover).not.toEqual(off.shots.leave)
    })

    unverified(`${name}: no frame of the walk is a patch`, async () => {
      const { counts } = await play(name, scene, true)
      for (const step of ["hover", "leave", "hover-first", "hover-again"]) {
        expect(counts[step].patched, step).toBe(0)
      }
    })
  }

  it("a badge at auto is under the card after it in the tree, and one at z-index 1 is over it", async () => {
    const auto = await play("order-auto", SCENES.card, false)
    const raised = await play("order-raised", REFUSED["z-one"], false)
    expect(auto.shots["hover-overlap"]).not.toEqual(raised.shots["hover-overlap"])
  })
})
