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
  /** Every card and badge is a tab stop. */
  tabbable?: boolean
  /** Beside the badge, a `visibility: hidden` box in the card that holds a badge of its own at `auto` (a lift barrier below the card). */
  hidden?: boolean
}

/** The badge of each card as the page last rendered it, for `element.animate()`. */
const badgeElements: Record<string, HTMLElement> = {}

const BADGE = { position: "absolute", left: 100, top: 30, width: 40, height: 24, backgroundColor: "#22aa66" }

function Page({ scene }: { scene: Scene }) {
  return (
    <div testId="column" style={{ width: 200, flexDirection: "column", backgroundColor: "#ffffff" }}>
      {Array.from({ length: COUNT }, (_, index) => (
        <div
          key={index}
          testId={`card-${index}`}
          tabIndex={scene.tabbable ? 0 : undefined}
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
          <div
            testId={`badge-${index}`}
            tabIndex={scene.tabbable ? 0 : undefined}
            ref={(instance) => {
              if (instance) badgeElements[`badge-${index}`] = instance as unknown as HTMLElement
            }}
            style={{ ...BADGE, ...scene.badge }}
          />
          {scene.hidden ? (
            <div style={{ visibility: "hidden", width: 30, height: 10 }}>
              <div style={{ position: "absolute", left: 90, top: 14, width: 30, height: 30, backgroundColor: "#aa22aa" }} />
            </div>
          ) : null}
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

/**
 * Frames that record the page, so the cards are in the plan of the frames that follow: a card that no frame has visited since the one
 * that enabled patching, or since a frame replayed the box that holds it, is in no plan, and its hover is built whole
 * (`Unpatchable::Hover`, patch-frames.md "Hover patches").
 */
function warm(renderer) {
  for (let index = 0; index < COUNT; index++) {
    move(renderer, 20, CARD * index + 20)
    elapse(renderer, FRAME * 4)
    move(renderer, ...OFF)
    elapse(renderer, FRAME * 4)
  }
}

async function open(scene: Scene, patch: boolean, warmed = true) {
  const root = createTestRoot({ width: 300, height: 260 })
  const renderer = root.renderer
  renderer.clockPause()
  root.render(<Page scene={scene} />)
  renderer.dispatchNativeEvents()
  renderer.flush()
  renderer.setA11yActive(false)
  renderer.setPatchEnabled(patch)
  if (warmed) warm(renderer)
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

/** The reasons that a step added, as `Name:count`. */
function added(before: string, after: string): string {
  const was = JSON.parse(before)
  return Object.entries(JSON.parse(after))
    .filter((entry) => (entry[1] as number) > (was[entry[0]] ?? 0))
    .map((entry) => `${entry[0]}:${(entry[1] as number) - (was[entry[0]] ?? 0)}`)
    .join(" ")
}

function counters(renderer) {
  const patches = renderer.getPatchCounters()
  return {
    patchedFrames: patches.patchedFrames,
    refused: sum(patches.declines) + sum(patches.unpatchable),
    painted: renderer.getPaintedFrameCount(),
    declines: patches.declines,
    unpatchable: patches.unpatchable,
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
    reasons: `${added(before.declines, after.declines)} ${added(before.unpatchable, after.unpatchable)}`,
  }
}

const hashes: Record<string, string> = {}

const NAMED = [...Array.from({ length: COUNT }, (_, index) => `card-${index}`), ...Array.from({ length: COUNT }, (_, index) => `badge-${index}`), "tail"]

/** The test ids of what is at each point, topmost first, the order a click is delivered in: hit order is as much the page's as paint order. */
function hitsAt(renderer, points: Record<string, readonly [number, number]>) {
  const names = new Map(NAMED.map((name) => [renderer.findByTestId(name)?.id, name]))
  return Object.fromEntries(
    Object.entries(points).map(([key, point]) => [key, renderer.getElementsAt(...point).flatMap((id) => names.get(id) ?? [])]),
  )
}

const HIT_POINTS = { card: ON_CARD, overlap: ON_OVERLAP, badge: ON_BADGE, first: ON_FIRST } as const

/** The test ids of the tab stops in the order Tab visits them. */
function tabOrder(renderer): string[] {
  const names = new Map(NAMED.map((name) => [renderer.findByTestId(name)?.id, name]))
  const visited: string[] = []
  for (let press = 0; press < NAMED.length; press++) {
    renderer.simulateKeystrokes("Tab")
    visited.push(names.get(renderer.getFocusedElementId()) ?? "?")
  }
  return visited
}

/** The page at each instant of a walk of the pointer over the cards, their badges and the places where they overlap. */
function walk(renderer, name: string, scene: Scene, patch: boolean, withHits = false) {
  const shots: Record<string, string> = {}
  const hits: Record<string, ReturnType<typeof hitsAt>> = {}
  const counts: Record<string, ReturnType<typeof frames>> = {}
  const at = (step: string, point: readonly [number, number]) => {
    counts[step] = frames(renderer, () => move(renderer, ...point))
    shots[step] = picture(renderer, `${name}-${patch}-${step}`)
    // A hit read draws the window, which replays the column and leaves the cards out of the plan the next hover is patched from.
    if (withHits) hits[step] = hitsAt(renderer, HIT_POINTS)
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
  const tabs = scene.tabbable ? tabOrder(renderer) : []
  return { shots, hits, counts, tabs }
}

async function play(name: string, scene: Scene, patch: boolean, withHits = false) {
  const root = await open(scene, patch)
  try {
    const opened = picture(root.renderer, `${name}-${patch}-opened`)
    const walked = walk(root.renderer, name, scene, patch, withHits)
    return { ...walked, opened, mismatches: root.renderer.getRetainedCounters().mismatches }
  } finally {
    root.unmount()
  }
}

const SCENES: Record<string, Scene> = {
  card: { badge: {} },
  "zero-badge": { badge: { zIndex: 0 } },
  "transition-colour": { badge: { transition: "color 1s, background-color 1s" } },
  nested: { badge: {}, nested: true },
  hidden: { badge: {}, hidden: true },
  tabbable: { badge: {}, tabbable: true },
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
      const on = await play(name, scene, true, true)
      const off = await play(name, scene, false, true)
      const real = await play(`${name}-real`, { ...scene, real: true }, false, true)
      for (const step of Object.keys(off.shots)) {
        expect(on.shots[step] === off.shots[step], `patched ${step}`).toBe(true)
        expect(real.shots[step] === off.shots[step], `real context ${step}`).toBe(true)
        expect(on.hits[step], `hit order, patched ${step}`).toEqual(off.hits[step])
        expect(real.hits[step], `hit order, real context ${step}`).toEqual(off.hits[step])
      }
      expect(on.tabs, "tab order, patched").toEqual(off.tabs)
      expect(real.tabs, "tab order, real context").toEqual(off.tabs)
      expect(on.mismatches).toBe(0)
      // The hover is on screen.
      expect(off.shots.hover).not.toEqual(off.shots.leave)
    })

    unverified(`${name}: the hover and the leave are patched frames`, async () => {
      // A box that is hidden makes the patch decline for its hitboxes, which is not the pseudo context's: see the test of that scene below.
      if (scene.hidden) return
      const walk = await play(name, scene, true)
      for (const step of ["hover", "leave", "hover-overlap", "hover-badge", "leave-overlap", "hover-first", "hover-again"]) {
        expect(walk.counts[step].patched, `${step} ${walk.counts[step].reasons}`).toBe(1)
        expect(walk.counts[step].painted, `${step} builds no frame whole`).toBe(0)
        expect(walk.counts[step].refused, `${step} is refused by nothing`).toBe(0)
      }
    })
  }

  /**
   * A `visibility: hidden` box in the card holds what is in it in a lift barrier, whichever context is around it, so it changes no order
   * (the pictures, hit and tab order of the scene are those of the same page at `z-index: 0` above). A patch of a hidden box declines for
   * its hitboxes (a whole frame, as it does for a card that is a real context), which is the same with the card at `auto` or at 0.
   */
  unverified("hidden: the cards are refused for their hitboxes exactly as the same cards at z-index 0 are", async () => {
    const auto = await play("hidden-counts", SCENES.hidden, true)
    const real = await play("hidden-counts-real", { ...SCENES.hidden, real: true }, true)
    for (const step of Object.keys(auto.counts)) {
      expect(`${step} ${auto.counts[step].patched} ${auto.counts[step].painted}`).toBe(`${step} ${real.counts[step].patched} ${real.counts[step].painted}`)
    }
  })

  for (const [name, scene] of Object.entries(REFUSED)) {
    it(`${name}: is refused, and shows what patching off shows`, async () => {
      const on = await play(name, scene, true, true)
      const off = await play(name, scene, false, true)
      for (const step of Object.keys(off.shots)) {
        expect(on.shots[step] === off.shots[step], step).toBe(true)
        expect(on.hits[step], `hit order ${step}`).toEqual(off.hits[step])
      }
      expect(on.mismatches).toBe(0)
      expect(off.shots.hover).not.toEqual(off.shots.leave)
    })

    unverified(`${name}: no frame of the walk is a patch`, async () => {
      const walk = await play(name, scene, true)
      for (const step of ["hover", "leave", "hover-first", "hover-again"]) {
        expect(walk.counts[step].patched, step).toBe(0)
      }
    })
  }

  /**
   * A badge that a script gives a `z-index` with `element.animate()`: the style of the page says nothing of it, and the card paints it
   * as it is given (above what comes later in the tree) from the frame that starts the run, while it runs, and while it fills.
   */
  async function playScripted(keyframes: Record<string, unknown>[], patch: boolean, withHits = false) {
    const root = await open(SCENES.card, patch)
    const renderer = root.renderer
    try {
      const animations = Array.from({ length: COUNT }, (_, index) =>
        badgeElements[`badge-${index}`].animate(keyframes, { duration: 1000, fill: "forwards" }),
      )
      renderer.drawFrame()
      const started = picture(renderer, `scripted-${patch}-started`)
      const running = walk(renderer, "scripted-running", SCENES.card, patch, withHits)
      elapse(renderer, 1100)
      const filling = walk(renderer, "scripted-filling", SCENES.card, patch, withHits)
      for (const animation of animations) animation.cancel()
      elapse(renderer, FRAME)
      warm(renderer)
      // What shows is the page's own again. The cards are not patch roots from here for as long as the script holds the cancelled animation:
      // it stays in the store for play() and keeps its element dynamic (`Unpatchable::Outside`), whichever property it animated.
      const cancelled = walk(renderer, "scripted-cancelled", SCENES.card, patch)
      return { started, running, filling, cancelled, mismatches: renderer.getRetainedCounters().mismatches }
    } finally {
      root.unmount()
    }
  }

  for (const [name, keyframes] of [
    ["z-index", [{ zIndex: 5 }, { zIndex: 5 }]],
    ["visibility", [{ visibility: "visible" }, { visibility: "visible" }]],
  ] as const) {
    it(`a script's ${name} animation on the badges: what patching off shows, from the frame that starts it`, async () => {
      const on = await playScripted(keyframes as never, true, true)
      const off = await playScripted(keyframes as never, false, true)
      // A badge at `z-index: 5` is over what comes later in the tree (a visible one stays where it is).
      const painted =
        name === "z-index" ? await play("scripted-static", REFUSED["z-one"], false, true) : await play("scripted-static", SCENES.card, false, true)
      const plain = await play("scripted-plain", SCENES.card, false)
      expect(on.started === off.started, "the frame that starts it, patched").toBe(true)
      expect(on.started === painted.opened, "the frame that starts it shows it").toBe(true)
      for (const phase of ["running", "filling"] as const) {
        for (const step of Object.keys(painted.shots)) {
          expect(on[phase].shots[step] === off[phase].shots[step], `${phase} ${step}, patched`).toBe(true)
          expect(on[phase].shots[step] === painted.shots[step], `${phase} ${step} against the static page`).toBe(true)
          expect(on[phase].hits[step], `${phase} ${step} hit order`).toEqual(painted.hits[step])
        }
      }
      for (const step of Object.keys(plain.shots)) {
        expect(on.cancelled.shots[step] === off.cancelled.shots[step], `cancelled ${step}, patched`).toBe(true)
        expect(on.cancelled.shots[step] === plain.shots[step], `cancelled ${step} against the page with no run`).toBe(true)
      }
      expect(on.mismatches).toBe(0)
    })

    unverified(`a script's ${name} animation on the badges: no card is a patch root while it runs or fills`, async () => {
      const on = await playScripted(keyframes as never, true)
      for (const phase of ["running", "filling"] as const) {
        for (const step of ["hover", "leave", "hover-first", "hover-again"]) {
          expect(on[phase].counts[step].patched, `${phase} ${step}`).toBe(0)
        }
      }
    })
  }

  /**
   * The cards are patch roots below a box that is none (the column that holds them lifts them, so it is not one), and a plan holds a root
   * only when a frame built whole visited it: patching is enabled after the mount here, so no frame has, and the first hover is built
   * whole (`Unpatchable::Hover`, one refusal and one painted frame), which visits every card; the crossings after it are patches. The
   * perf gate's `hover-positioned-child` has the same one frame for the same rule, reached another way (frames that replay its
   * section, which holds twelve cards and is no root, take the cards out of the plan again). The cards are not warmed here.
   */
  unverified("the first hover of cards no frame has visited is built whole once, and the cards after it are patched", async () => {
    const root = await open(SCENES.card, true, false)
    const renderer = root.renderer
    try {
      const crossings: Record<string, ReturnType<typeof frames>> = {}
      const cross = (name: string, point: readonly [number, number]) => {
        crossings[name] = frames(renderer, () => move(renderer, ...point))
      }
      // The frames the mount left to draw, so the first crossing is the only frame it counts.
      elapse(renderer, FRAME * 2)
      cross("first", [20, 20])
      cross("second", [20, CARD + 20])
      cross("third", [20, CARD * 2 + 20])
      cross("fourth", [20, CARD * 3 + 20])
      cross("back", [20, CARD + 20])
      cross("leave", OFF)
      const whole = { patched: 0, painted: 1, refused: 1 }
      const patch = { patched: 1, painted: 0, refused: 0 }
      const counts = (crossing: ReturnType<typeof frames>) => ({ patched: crossing.patched, painted: crossing.painted, refused: crossing.refused })
      expect(Object.fromEntries(Object.entries(crossings).map((entry) => [entry[0], counts(entry[1])]))).toEqual({
        first: whole,
        second: patch,
        third: patch,
        fourth: patch,
        back: patch,
        leave: patch,
      })
    } finally {
      root.unmount()
    }
  })

  it("a badge at auto is under the card after it in the tree, and one at z-index 1 is over it", async () => {
    const auto = await play("order-auto", SCENES.card, false)
    const raised = await play("order-raised", REFUSED["z-one"], false)
    expect(auto.shots["hover-overlap"]).not.toEqual(raised.shots["hover-overlap"])
  })
})
