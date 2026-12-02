/**
 * The window scrolls its document: `window.scrollTo`, `scrollBy`, `scroll`, `scrollX`, `scrollY` and the offsets act on
 * `<html>`, and the viewport's `scroll` event goes to `document` and its window, never to `<html>`. A capture-phase listener
 * hears the scroll of every element. Every test runs under the retention verifier, with real overflow in the test renderer.
 */
import { describe, expect, it } from "vitest"
import "../dom-globals.js"
import { windowOf, document } from "../events/window-target.js"
import type { NativeRenderer } from "../host.js"
import { hasNativeTestRenderer } from "../testing.js"
import { BODY, frames, HTML, noMismatches, offset, open, SCROLLER, type Page } from "./fixtures/viewport-page.js"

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

  it("reaches document.onscroll, which a null or a value that is no function removes", () => {
    const page = open()
    const heard: Heard[] = []
    const later: Heard[] = []
    document.onscroll = hear(heard)
    try {
      expect(document.onscroll).toBeTypeOf("function")
      window.scrollTo(0, 100)
      frames(page)
      expect(heard).toEqual([{ type: "scroll", target: document, currentTarget: document, phase: 2, bubbles: true }])

      document.onscroll = hear(later)
      window.scrollTo(0, 200)
      frames(page)
      expect([heard.length, later.length]).toEqual([1, 1])

      document.onscroll = null
      expect(document.onscroll).toBeNull()
      window.scrollTo(0, 300)
      frames(page)
      expect([heard.length, later.length]).toEqual([1, 1])
      expect(page.reported).toEqual([HTML, HTML])

      document.onscroll = hear(later)
      document.onscroll = 5
      expect(document.onscroll).toBeNull()
      window.scrollTo(0, 400)
      frames(page)
      expect(later).toHaveLength(1)
      noMismatches(page)
    } finally {
      document.onscroll = null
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

describe.skipIf(!hasNativeTestRenderer)("a scroll event names the tree as it is when it is sent", () => {
  const SECOND = 40
  const SECOND_CONTENT = 41

  it("a scroller removed in the frame of its scroll is dropped, and nothing throws", () => {
    const page = open()
    const heard: Heard[] = []
    const capture = hear(heard)
    window.addEventListener("scroll", capture, true)
    try {
      frames(page)
      page.scroller.scrollTop = 40
      page.remove(SCROLLER)
      frames(page)
      expect(page.reported).toEqual([])
      expect(heard).toEqual([])
      noMismatches(page)
    } finally {
      window.removeEventListener("scroll", capture, true)
      page.detach()
    }
  })

  it("an ancestor removed in the frame of its scroller's scroll takes the event with it", () => {
    const page = open()
    const heard: Heard[] = []
    const capture = hear(heard)
    const holder = page.create(30, BODY)
    page.move(SCROLLER, 30)
    window.addEventListener("scroll", capture, true)
    try {
      frames(page)
      page.scroller.scrollTop = 40
      page.remove(30)
      frames(page)
      expect(page.reported).toEqual([])
      expect(heard).toEqual([])
      expect(holder.parentNode).toBeNull()
      noMismatches(page)
    } finally {
      window.removeEventListener("scroll", capture, true)
      page.detach()
    }
  })

  it("a scroller moved in the frame of its scroll is heard by its new ancestors and not its old", () => {
    const page = open()
    const old: Heard[] = []
    const now: Heard[] = []
    const oldCapture = hear(old)
    const newCapture = hear(now)
    const holder = page.create(30, HTML)
    page.body.addEventListener("scroll", oldCapture as never, true)
    holder.addEventListener("scroll", newCapture as never, true)
    try {
      frames(page)
      page.scroller.scrollTop = 40
      page.move(SCROLLER, 30)
      frames(page)
      expect(page.reported).toEqual([SCROLLER])
      expect(old).toEqual([])
      expect(now).toEqual([{ type: "scroll", target: page.scroller, currentTarget: holder, phase: 1, bubbles: false }])
      noMismatches(page)
    } finally {
      page.body.removeEventListener("scroll", oldCapture as never, true)
      holder.removeEventListener("scroll", newCapture as never, true)
      page.detach()
    }
  })

  it("a scroller below an element that listens reports, and stops when the listener goes", () => {
    const page = open()
    const heard: Heard[] = []
    const capture = hear(heard)
    const holder = page.create(30, BODY)
    page.move(SCROLLER, 30)
    holder.addEventListener("scroll", capture as never, true)
    try {
      frames(page)
      page.scroller.scrollTop = 40
      frames(page)
      expect(heard).toHaveLength(1)
      holder.removeEventListener("scroll", capture as never, true)
      frames(page)
      page.scroller.scrollTop = 80
      frames(page)
      expect(page.reported).toEqual([SCROLLER])
      noMismatches(page)
    } finally {
      holder.removeEventListener("scroll", capture as never, true)
      page.detach()
    }
  })

  it("a bubble listener of an ancestor makes no scroller below it report, since the scroll does not bubble to it", () => {
    const page = open()
    const heard: Heard[] = []
    const bubble = hear(heard)
    page.body.addEventListener("scroll", bubble as never)
    try {
      frames(page)
      page.scroller.scrollTop = 40
      frames(page)
      page.scroller.scrollTop = 80
      frames(page)
      expect(page.reported).toEqual([])
      expect(heard).toEqual([])
      noMismatches(page)
    } finally {
      page.body.removeEventListener("scroll", bubble as never)
      page.detach()
    }
  })

  it("an element's capture listener makes only the scrollers it or its descendants are, report", () => {
    const page = open()
    const heard: Heard[] = []
    const capture = hear(heard)
    const other = page.create(SECOND, BODY, { height: 100, flexShrink: 0, overflow: "auto" })
    page.create(SECOND_CONTENT, SECOND, { height: 300, flexShrink: 0 })
    page.scroller.addEventListener("scroll", capture as never, true)
    try {
      frames(page)
      page.scroller.scrollTop = 40
      other.scrollTop = 40
      frames(page)
      expect(page.reported).toEqual([SCROLLER])
      expect(heard).toHaveLength(1)
      noMismatches(page)
    } finally {
      page.scroller.removeEventListener("scroll", capture as never, true)
      page.detach()
    }
  })
})

describe.skipIf(!hasNativeTestRenderer)("document.body reflects the window's event handlers", () => {
  it("body.onscroll is window.onscroll, set from either and heard with the window as this", () => {
    const page = open()
    const heard: Heard[] = []
    const thisOf: unknown[] = []
    const record = hear(heard)
    const handler = function (this: unknown, event: Event) {
      thisOf.push(this)
      record(event)
    }
    try {
      expect(page.body.onscroll).toBeNull()
      page.body.onscroll = handler
      expect(window.onscroll).toBe(handler)
      expect(page.body.onscroll).toBe(handler)
      window.scrollTo(0, 100)
      frames(page)
      expect(heard).toEqual([{ type: "scroll", target: document, currentTarget: window, phase: 3, bubbles: true }])
      expect(thisOf).toEqual([window])

      page.body.onscroll = null
      expect(window.onscroll).toBeNull()
      window.scrollTo(0, 200)
      frames(page)
      expect(heard).toHaveLength(1)
      expect(page.reported).toEqual([HTML])

      window.onscroll = handler
      expect(page.body.onscroll).toBe(handler)
      noMismatches(page)
    } finally {
      window.onscroll = null
      page.detach()
    }
  })

  it("the body of a parsed document keeps its own handlers and leaves the window's", () => {
    const page = open()
    const handler = () => {}
    try {
      const parsed = new DOMParser().parseFromString("<body>text</body>", "text/html")
      expect(parsed.body.onscroll).toBeNull()
      expect(parsed.body.onblur).toBeNull()
      parsed.body.onscroll = handler
      expect(parsed.body.onscroll).toBe(handler)
      expect(window.onscroll).toBeNull()
      expect(page.body.onscroll).toBeNull()
      window.scrollTo(0, 100)
      frames(page)
      expect(page.reported).toEqual([])
    } finally {
      window.onscroll = null
      page.detach()
    }
  })

  it("the other window handlers reflect too, and an element that is not the body keeps its own", () => {
    const page = open()
    const resize = () => {}
    const blur = () => {}
    try {
      page.body.onresize = resize
      page.body.onblur = blur
      expect([window.onresize, window.onblur]).toEqual([resize, blur])

      // Any other element has no such property: an own one comes with the first write, as it would on a plain object.
      const own = () => {}
      expect("onscroll" in page.scroller).toBe(false)
      expect("onscroll" in document.createElement("div")).toBe(false)
      expect("onfocus" in page.html).toBe(false)
      expect(page.scroller.onscroll).toBeUndefined()
      expect(Object.hasOwn(page.scroller, "onscroll")).toBe(false)
      page.scroller.onscroll = own
      expect(page.scroller.onscroll).toBe(own)
      expect(Object.hasOwn(page.scroller, "onscroll")).toBe(true)
      expect(Object.getOwnPropertyDescriptor(page.scroller, "onscroll")).toMatchObject({ writable: true, enumerable: true, configurable: true })
      expect(window.onscroll).toBeNull()
      expect(page.html.onblur).toBeUndefined()
    } finally {
      window.onresize = null
      window.onblur = null
      page.detach()
    }
  })
})
