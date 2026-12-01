/**
 * The window scrolls its document: `window.scrollTo`, `scrollBy`, `scroll`, `scrollX`, `scrollY` and the offsets act on
 * `<html>`, and the viewport's `scroll` event goes to `document` and its window, never to `<html>`. A capture-phase listener
 * hears the scroll of every element. Every test runs under the retention verifier, with real overflow in the test renderer.
 */
import { describe, expect, it } from "vitest"
import "../dom-globals.js"
import type { NodeRoot, Text } from "../dom/nodes.js"
import { forgetElementSource, installElementSource, syncWindowEventListeners, windowOf, document } from "../events/window-target.js"
import type { NativeRenderer } from "../host.js"
import { createRendererState } from "../renderer-state.js"
import { defineScrollMembers } from "../scroll.js"
import { TestRenderer, encodeWireBatchForTest, hasNativeTestRenderer } from "../testing.js"
import { Piece, PieceText } from "./fixtures/piece-nodes.js"

type Op = unknown[]

const HTML = 1
const HEAD = 2
const BODY = 3
const SCROLLER = 20
const SCROLLER_CONTENT = 21

/** An element with the scroll members a mounted host element has, bound to its native id. */
class ScrollPiece extends Piece {
  renderer: TestRenderer | undefined
  nativeId = 0
}

defineScrollMembers(ScrollPiece.prototype, (piece: ScrollPiece) => {
  if (piece.renderer === undefined) throw new Error("The element is not mounted")
  return { renderer: piece.renderer as unknown as NativeRenderer, id: piece.nativeId }
})

type Page = {
  renderer: TestRenderer
  html: ScrollPiece
  body: ScrollPiece
  scroller: ScrollPiece
  /** The ids of the elements native sent a `scroll` event for. */
  reported: number[]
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
function open(): Page {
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
  return {
    renderer,
    html,
    body,
    scroller,
    reported,
    detach() {
      stopListeners()
      stop()
      binding.detach()
      forgetElementSource(renderer)
      renderer.dispose()
    },
  }
}

const offset = (page: Page, id = HTML) => page.renderer.getScrollOffset(id)?.[1] ?? 0
const noMismatches = (page: Page) => expect(page.renderer.getRetainedCounters().mismatches).toBe(0)
const frames = (page: Page, count = 2) => {
  for (let frame = 0; frame < count; frame++) page.renderer.flush()
}

type Heard = { type: string; target: unknown; currentTarget: unknown; phase: number; bubbles: boolean }

const hear = (heard: Heard[]) => (event: Event) => {
  heard.push({
    type: event.type,
    target: event.target,
    currentTarget: event.currentTarget,
    phase: event.eventPhase,
    bubbles: event.bubbles,
  })
}

describe.skipIf(!hasNativeTestRenderer)("the window scrolls its document", () => {
  it("scrollTo, scroll and scrollBy move <html>, with both signatures", () => {
    const page = open()
    try {
      expect(page.html.scrollHeight).toBe(1300)
      globalThis.scrollTo(0, 120)
      frames(page)
      expect(offset(page)).toBe(120)
      expect(page.html.scrollTop).toBe(120)

      window.scrollTo({ top: 300 })
      frames(page)
      expect(page.html.scrollTop).toBe(300)
      expect(page.html.scrollLeft).toBe(0)

      window.scroll(20, 50)
      frames(page)
      expect([page.html.scrollLeft, page.html.scrollTop]).toEqual([20, 50])

      window.scroll({ left: 30, top: 60, behavior: "instant" })
      frames(page)
      expect([page.html.scrollLeft, page.html.scrollTop]).toEqual([30, 60])

      window.scrollBy(10, 15)
      frames(page)
      expect([page.html.scrollLeft, page.html.scrollTop]).toEqual([40, 75])

      window.scrollBy({ top: -25 })
      frames(page)
      expect([page.html.scrollLeft, page.html.scrollTop]).toEqual([40, 50])
      noMismatches(page)
    } finally {
      page.detach()
    }
  })

  it("scrollX, scrollY, pageXOffset and pageYOffset follow a wheel and a programmatic scroll", () => {
    const page = open()
    try {
      expect([window.scrollX, window.scrollY, window.pageXOffset, window.pageYOffset]).toEqual([0, 0, 0, 0])
      page.renderer.nativeSimulateScrollWheel(200, 250, 0, 90)
      frames(page)
      expect(window.scrollY).toBeGreaterThan(0)
      expect(window.scrollY).toBe(offset(page))
      expect(window.pageYOffset).toBe(window.scrollY)

      window.scrollTo(75, 200)
      expect([window.scrollX, window.scrollY, window.pageXOffset, window.pageYOffset]).toEqual([75, 200, 75, 200])
      expect([window.visualViewport?.pageLeft, window.visualViewport?.pageTop]).toEqual([75, 200])
      noMismatches(page)
    } finally {
      page.detach()
    }
  })

  it("answers for its own window: a second window's members act on its own document", () => {
    const first = open()
    const second = open()
    try {
      const secondWindow = windowOf(second.renderer as unknown as NativeRenderer)
      expect(secondWindow).not.toBe(windowOf(first.renderer as unknown as NativeRenderer).view)
      secondWindow.scrollTo(0, 200)
      expect([secondWindow.scrollY, secondWindow.pageYOffset]).toEqual([200, 200])
      expect(offset(second)).toBe(200)
      expect(offset(first)).toBe(0)
      expect(window.scrollY).toBe(0)

      window.scrollBy(0, 50)
      expect([window.scrollY, secondWindow.scrollY]).toEqual([50, 200])
      expect([offset(first), offset(second)]).toEqual([50, 200])
    } finally {
      first.detach()
      second.detach()
    }
  })
})

describe.skipIf(!hasNativeTestRenderer)("the scroll event of the viewport", () => {
  it("goes once to document and its window with the document as target, and not to <html>", () => {
    const page = open()
    const onDocument: Heard[] = []
    const onWindow: Heard[] = []
    const onHtml: Heard[] = []
    const documentListener = hear(onDocument)
    const windowListener = hear(onWindow)
    const htmlListener = hear(onHtml)
    document.addEventListener("scroll", documentListener)
    window.addEventListener("scroll", windowListener)
    page.html.addEventListener("scroll", htmlListener as never)
    try {
      page.renderer.nativeSimulateScrollWheel(200, 250, 0, 90)
      frames(page)
      expect(onDocument).toEqual([{ type: "scroll", target: document, currentTarget: document, phase: 2, bubbles: true }])
      expect(onWindow).toEqual([{ type: "scroll", target: document, currentTarget: window, phase: 3, bubbles: true }])
      expect(onHtml).toEqual([])

      window.scrollTo(0, 400)
      frames(page)
      expect(onDocument).toHaveLength(2)
      expect(onWindow).toHaveLength(2)
      expect(onHtml).toEqual([])
      noMismatches(page)
    } finally {
      document.removeEventListener("scroll", documentListener)
      window.removeEventListener("scroll", windowListener)
      page.html.removeEventListener("scroll", htmlListener as never)
      page.detach()
    }
  })

  it("reaches window.onscroll", () => {
    const page = open()
    const heard: Heard[] = []
    const record = hear(heard)
    window.onscroll = record
    try {
      window.scrollTo(0, 100)
      frames(page)
      expect(heard).toHaveLength(1)
      expect(heard[0].target).toBe(document)
      window.onscroll = null
      window.scrollTo(0, 200)
      frames(page)
      expect(heard).toHaveLength(1)
    } finally {
      window.onscroll = null
      page.detach()
    }
  })

  it("is reported by native only while document or window listens, and stops with the last listener", () => {
    const page = open()
    try {
      window.scrollTo(0, 100)
      frames(page)
      expect(page.reported).toEqual([])

      const listener = () => {}
      document.addEventListener("scroll", listener)
      window.scrollTo(0, 150)
      frames(page)
      expect(page.reported).toEqual([])
      window.scrollTo(0, 200)
      frames(page)
      expect(page.reported).toEqual([HTML])

      window.addEventListener("scroll", listener, true)
      document.removeEventListener("scroll", listener)
      window.scrollTo(0, 250)
      frames(page)
      expect(page.reported).toEqual([HTML, HTML])

      window.removeEventListener("scroll", listener, true)
      window.scrollTo(0, 300)
      frames(page)
      window.scrollTo(0, 350)
      frames(page)
      expect(page.reported).toEqual([HTML, HTML])
      noMismatches(page)
    } finally {
      page.detach()
    }
  })

  it("does not reach a listener of <html> that is the only one, and native need not report for it", () => {
    const page = open()
    const heard: Heard[] = []
    const listener = hear(heard)
    page.html.addEventListener("scroll", listener as never)
    try {
      window.scrollTo(0, 100)
      frames(page)
      expect(heard).toEqual([])
    } finally {
      page.html.removeEventListener("scroll", listener as never)
      page.detach()
    }
  })
})

describe.skipIf(!hasNativeTestRenderer)("capture listeners hear every scroller", () => {
  const scrollScroller = (page: Page, top: number) => {
    page.scroller.scrollTop = top
    frames(page)
  }

  it("a div's scroll is reported for nobody that does not listen, and for a document capture listener", () => {
    const page = open()
    const heard: Heard[] = []
    const capture = hear(heard)
    try {
      scrollScroller(page, 40)
      expect(page.reported).toEqual([])

      document.addEventListener("scroll", capture, true)
      // The first paint with a reporter is its baseline, as for a listener of the element itself.
      frames(page)
      scrollScroller(page, 80)
      expect(page.reported).toEqual([SCROLLER])
      expect(heard).toEqual([{ type: "scroll", target: page.scroller, currentTarget: document, phase: 1, bubbles: false }])

      document.removeEventListener("scroll", capture, true)
      scrollScroller(page, 120)
      scrollScroller(page, 160)
      expect(page.reported).toEqual([SCROLLER])
      expect(heard).toHaveLength(1)
      noMismatches(page)
    } finally {
      document.removeEventListener("scroll", capture, true)
      page.detach()
    }
  })

  it("a bubble listener of document hears the viewport and no element", () => {
    const page = open()
    const heard: Heard[] = []
    const bubble = hear(heard)
    document.addEventListener("scroll", bubble)
    try {
      scrollScroller(page, 40)
      scrollScroller(page, 80)
      expect(page.reported).toEqual([])
      expect(heard).toEqual([])
    } finally {
      document.removeEventListener("scroll", bubble)
      page.detach()
    }
  })

  it("a window capture listener hears a div's scroll and the viewport's, in the capture phase for the div", () => {
    const page = open()
    const heard: Heard[] = []
    const capture = hear(heard)
    window.addEventListener("scroll", capture, true)
    try {
      scrollScroller(page, 40)
      scrollScroller(page, 80)
      window.scrollTo(0, 100)
      frames(page)
      const fromScroller = { type: "scroll", target: page.scroller, currentTarget: window, phase: 1, bubbles: false }
      expect(heard).toEqual([
        fromScroller,
        fromScroller,
        { type: "scroll", target: document, currentTarget: window, phase: 1, bubbles: true },
      ])
      noMismatches(page)
    } finally {
      window.removeEventListener("scroll", capture, true)
      page.detach()
    }
  })

  it("an ancestor's capture listener hears a div's scroll, and is dropped with the last one", () => {
    const page = open()
    const heard: Heard[] = []
    const capture = hear(heard)
    page.body.addEventListener("scroll", capture as never, true)
    try {
      scrollScroller(page, 40)
      scrollScroller(page, 80)
      const fromScroller = { type: "scroll", target: page.scroller, currentTarget: page.body, phase: 1, bubbles: false }
      expect(heard).toEqual([fromScroller, fromScroller])
      expect(page.reported).toEqual([SCROLLER, SCROLLER])

      page.body.removeEventListener("scroll", capture as never, true)
      scrollScroller(page, 120)
      scrollScroller(page, 160)
      expect(heard).toHaveLength(2)
      expect(page.reported).toEqual([SCROLLER, SCROLLER])
      noMismatches(page)
    } finally {
      page.body.removeEventListener("scroll", capture as never, true)
      page.detach()
    }
  })

  it("an element's own listener hears its scroll, and a bubble listener of an ancestor does not", () => {
    const page = open()
    const own: Heard[] = []
    const ancestor: Heard[] = []
    const ownListener = hear(own)
    const ancestorListener = hear(ancestor)
    page.scroller.addEventListener("scroll", ownListener as never)
    page.body.addEventListener("scroll", ancestorListener as never)
    try {
      scrollScroller(page, 40)
      scrollScroller(page, 80)
      const atTarget = { type: "scroll", target: page.scroller, currentTarget: page.scroller, phase: 2, bubbles: false }
      expect(own).toEqual([atTarget, atTarget])
      expect(ancestor).toEqual([])
    } finally {
      page.scroller.removeEventListener("scroll", ownListener as never)
      page.body.removeEventListener("scroll", ancestorListener as never)
      page.detach()
    }
  })
})
