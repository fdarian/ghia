/** One 400 x 400 window with a document that overflows, for the tests of the document's scroll. */
import { expect } from "vitest"
import "../../dom-globals.js"
import type { NodeRoot, Text } from "../../dom/nodes.js"
import { forgetElementSource, installElementSource, syncWindowEventListeners } from "../../events/window-target.js"
import type { NativeRenderer } from "../../host.js"
import { createRendererState } from "../../renderer-state.js"
import { defineScrollMembers } from "../../scroll.js"
import { TestRenderer, encodeWireBatchForTest } from "../../testing.js"
import { Piece, PieceText } from "./piece-nodes.js"

type Op = unknown[]

export const HTML = 1
export const HEAD = 2
export const BODY = 3
export const SCROLLER = 20
export const SCROLLER_CONTENT = 21

/** An element with the scroll members a mounted host element has, bound to its native id. */
export class ScrollPiece extends Piece {
  renderer: TestRenderer | undefined
  nativeId = 0
}

defineScrollMembers(ScrollPiece.prototype, (piece: ScrollPiece) => {
  if (piece.renderer === undefined) throw new Error("The element is not mounted")
  return { renderer: piece.renderer as unknown as NativeRenderer, id: piece.nativeId }
})

export type Page = {
  renderer: TestRenderer
  html: ScrollPiece
  body: ScrollPiece
  scroller: ScrollPiece
  /** The ids of the elements native sent a `scroll` event for. */
  reported: number[]
  /** Makes a `<div>` under `parentId`, natively and in the JS tree, with its listeners attached. Native sees it with the next frame. */
  create(id: number, parentId: number, style?: Record<string, unknown>): ScrollPiece
  /** Moves the element under another parent, natively and in the JS tree. */
  move(id: number, parentId: number): void
  /** Removes the element and everything below it, natively and from the JS tree, as a handler's commit does. */
  remove(id: number): void
  detach(): void
}

const box = (id: number, height: number, style: Record<string, unknown> = {}): Op[] => [
  ["createElement", id, "div"],
  ["appendChild", BODY, id],
  ["setStyle", id, { height, flexShrink: 0, ...style }],
]

/**
 * One window of 400 x 400: a 100 px scroller of 300 px of content, then three boxes of 400 px, the second 900 px wide. The
 * document is 1300 px high and 900 px wide.
 */
export function open(): Page {
  const reported: number[] = []
  const renderer = new TestRenderer({
    width: 400,
    height: 400,
    // A scroll is delivered in the steps of a frame, as a synchronous event.
    dispatchSyncEvent(event) {
      if (event.eventType === "scroll") reported.push(event.elementId)
      return createRendererState(renderer as unknown as NativeRenderer).dispatchSync(event)
    },
  })
  renderer.clockPause()
  renderer.setRetainPlanning(true)
  renderer.setRetainEnabled(true)
  renderer.setRetainVerify(true)
  renderer.setScrollbarStyle("overlay")
  renderer.setPatchEnabled(true)
  renderer.applyBatch(
    encodeWireBatchForTest([
      ["createElement", HTML, "html"],
      ["setRoot", HTML],
      ["createElement", HEAD, "head"],
      ["appendChild", HTML, HEAD],
      ["createElement", BODY, "body"],
      ["appendChild", HTML, BODY],
      ["createElement", SCROLLER, "div"],
      ["appendChild", BODY, SCROLLER],
      ["setStyle", SCROLLER, { height: 100, flexShrink: 0, overflow: "auto" }],
      ["createElement", SCROLLER_CONTENT, "div"],
      ["appendChild", SCROLLER, SCROLLER_CONTENT],
      ["setStyle", SCROLLER_CONTENT, { height: 300, flexShrink: 0, backgroundColor: "#cccccc" }],
      ...box(10, 400, { backgroundColor: "#cc3333" }),
      ...box(11, 400, { width: 900, backgroundColor: "#33cc33" }),
      ...box(12, 400, { backgroundColor: "#3333cc" }),
    ])
  )
  for (let frame = 0; frame < 3; frame++) renderer.flush()

  const html = new ScrollPiece("html")
  const head = new Piece("head")
  const body = new ScrollPiece("body")
  const scroller = new ScrollPiece("div")
  const content = new Piece("div")
  const root: NodeRoot = { nativeRenderer: renderer }
  html.rootOf = renderer
  for (const [parent, child] of [[html, head], [html, body], [body, scroller], [scroller, content]] as const) {
    child.parent = parent
    parent.kids.push(child)
  }
  for (const node of [html, head, body, scroller, content]) node.root = root
  for (const [piece, id] of [[html, HTML], [body, BODY], [scroller, SCROLLER]] as const) {
    piece.renderer = renderer
    piece.nativeId = id
  }
  const ids = new Map<number, Piece>([[HTML, html], [HEAD, head], [BODY, body], [SCROLLER, scroller], [SCROLLER_CONTENT, content]])
  const binding = createRendererState(renderer as unknown as NativeRenderer).attach()
  const stop = installElementSource(
    renderer,
    (id) => ids.get(id),
    () => ({ html, head, body }),
    {
      createElement: (type) => new Piece(type),
      createTextNode: (data) => new PieceText(data) as unknown as Text,
      createDocumentFragment: () => {
        throw new Error("not used")
      },
    }
  )
  const stopListeners = syncWindowEventListeners(renderer)
  const mutations = {
    setEventListener: (id: number, type: string, listening: boolean) => {
      renderer.applyBatch(encodeWireBatchForTest([["setEventListener", id, type, listening]]))
    },
    flushMutations: () => {},
  }
  for (const [piece, id] of [[html, HTML], [body, BODY], [scroller, SCROLLER]] as const) {
    piece.listeners.attach({ eventHandlers: binding.eventHandlers, renderer: mutations, elementId: id })
  }
  for (let frame = 0; frame < 2; frame++) renderer.flush()
  const send = (ops: Op[]) => renderer.applyBatch(encodeWireBatchForTest(ops))
  return {
    renderer,
    html,
    body,
    scroller,
    reported,
    create(id, parentId, style = {}) {
      const parent = ids.get(parentId)
      if (!(parent instanceof Piece)) throw new Error(`No element ${parentId}`)
      send([["createElement", id, "div"], ["appendChild", parentId, id], ["setStyle", id, style]])
      const piece = new ScrollPiece("div")
      piece.renderer = renderer
      piece.nativeId = id
      piece.parent = parent
      parent.kids.push(piece)
      piece.root = root
      ids.set(id, piece)
      piece.listeners.attach({ eventHandlers: binding.eventHandlers, renderer: mutations, elementId: id })
      return piece
    },
    move(id, parentId) {
      const piece = ids.get(id)
      const parent = ids.get(parentId)
      if (!(piece instanceof Piece) || !(parent instanceof Piece) || piece.parent === null) throw new Error(`Cannot move ${id}`)
      send([["appendChild", parentId, id]])
      piece.parent.kids.splice(piece.parent.kids.indexOf(piece), 1)
      piece.parent = parent
      parent.kids.push(piece)
    },
    remove(id) {
      const piece = ids.get(id)
      if (!(piece instanceof Piece) || piece.parent === null) throw new Error(`Cannot remove ${id}`)
      piece.parent.kids.splice(piece.parent.kids.indexOf(piece), 1)
      piece.parent = null
      const forget = (node: Piece) => {
        for (const [key, value] of ids) if (value === node) ids.delete(key)
        for (const kid of node.kids) if (kid instanceof Piece) forget(kid)
      }
      forget(piece)
      send([["detachChild", id], ["destroyElement", id]])
    },
    detach() {
      stopListeners()
      stop()
      binding.detach()
      forgetElementSource(renderer)
      renderer.dispose()
    },
  }
}

export const offset = (page: Page, id = HTML) => page.renderer.getScrollOffset(id)?.[1] ?? 0
export const noMismatches = (page: Page) => expect(page.renderer.getRetainedCounters().mismatches).toBe(0)
export const frames = (page: Page, count = 2) => {
  for (let frame = 0; frame < count; frame++) page.renderer.flush()
}
