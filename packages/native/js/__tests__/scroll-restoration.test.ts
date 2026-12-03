/**
 * A traversal restores the scroll position its entry had when it was left, once `popstate` has been heard and the
 * mutations of its handlers are applied, unless the entry's `history.scrollRestoration` is `manual`. Real overflow in the
 * test renderer: the document is 1300 px high in a window of 400, so it scrolls to 900.
 */
import { afterEach, beforeEach, describe, expect, it } from "vitest"
import "../dom-globals.js"
import { hasNativeTestRenderer, encodeWireBatchForTest } from "../testing.js"
import { frames, noMismatches, offset, open, type Page } from "./fixtures/viewport-page.js"

const LAST_BOX = 12
const tick = () => new Promise((resolve) => setTimeout(resolve, 0))

const scrollTo = (page: Page, top: number) => {
  window.scrollTo(0, top)
  frames(page)
}

/** Sets the height of the last 400 px box, which is all of the document's range beyond 900 px of content. */
const resize = (page: Page, height: number) => {
  page.renderer.applyBatch(encodeWireBatchForTest([["setStyle", LAST_BOX, { height, flexShrink: 0, backgroundColor: "#3333cc" }]]))
  frames(page)
}

/** Goes `delta` entries, lets the task that traverses run, and the frame that restores. */
const go = async (page: Page, delta: number) => {
  history.go(delta)
  await tick()
  frames(page)
}

describe.skipIf(!hasNativeTestRenderer)("history.scrollRestoration", () => {
  beforeEach(() => {
    history.scrollRestoration = "auto"
  })

  afterEach(() => {
    history.scrollRestoration = "auto"
    window.onpopstate = null
  })

  it("restores the position each entry was left at, going back and forward", async () => {
    const page = open()
    try {
      scrollTo(page, 100)
      history.pushState({ page: "b" }, "", "/b")
      scrollTo(page, 300)
      history.pushState({ page: "c" }, "", "/c")
      scrollTo(page, 500)

      await go(page, -1)
      expect(history.state).toEqual({ page: "b" })
      expect(offset(page)).toBe(300)
      expect(window.scrollY).toBe(300)
      await go(page, -1)
      expect(offset(page)).toBe(100)
      await go(page, 2)
      expect(history.state).toEqual({ page: "c" })
      expect(offset(page)).toBe(500)
      noMismatches(page)
    } finally {
      page.detach()
    }
  })

  it("restores the horizontal position too", async () => {
    const page = open()
    try {
      window.scrollTo(40, 100)
      frames(page)
      history.pushState(null, "", "/wide")
      window.scrollTo(0, 0)
      frames(page)
      await go(page, -1)
      expect([window.scrollX, window.scrollY]).toEqual([40, 100])
    } finally {
      page.detach()
    }
  })

  it("saves a position with one read of the offset: no scroll metrics are read, and a write not yet drawn is kept", async () => {
    const page = open()
    try {
      const metricsOf: number[] = []
      const real = page.renderer.getScrollMetrics.bind(page.renderer)
      page.renderer.getScrollMetrics = (id: number) => {
        metricsOf.push(id)
        return real(id)
      }
      window.scrollTo(0, 200)
      history.pushState(null, "", "/b")
      history.replaceState(null, "", "/b2")
      expect(metricsOf).toEqual([])

      scrollTo(page, 0)
      await go(page, -1)
      expect(offset(page)).toBe(200)
    } finally {
      page.detach()
    }
  })

  it("restores after popstate was heard, and not before", async () => {
    const page = open()
    const seen: number[] = []
    try {
      scrollTo(page, 200)
      history.pushState(null, "", "/b")
      scrollTo(page, 0)
      window.onpopstate = () => seen.push(window.scrollY)
      history.back()
      await tick()
      expect(seen).toEqual([0])
      expect(window.scrollY).toBe(0)
      frames(page)
      expect(window.scrollY).toBe(200)
    } finally {
      page.detach()
    }
  })

  it("restores into the content the handlers of popstate made, clamped to its range", async () => {
    const page = open()
    try {
      scrollTo(page, 900)
      history.pushState(null, "", "/b")
      scrollTo(page, 0)
      window.onpopstate = () => resize(page, 100)
      await go(page, -1)
      // The document is 1000 px high by now: the farthest position is 600.
      expect(offset(page)).toBe(600)
      noMismatches(page)
    } finally {
      page.detach()
    }
  })

  it("clamps a position the content no longer reaches", async () => {
    const page = open()
    try {
      scrollTo(page, 800)
      history.pushState(null, "", "/b")
      resize(page, 100)
      scrollTo(page, 0)
      await go(page, -1)
      expect(offset(page)).toBe(600)
    } finally {
      page.detach()
    }
  })

  it("restores nothing in manual mode, which belongs to the entry it was set on", async () => {
    const page = open()
    try {
      scrollTo(page, 100)
      history.pushState(null, "", "/b")
      history.scrollRestoration = "manual"
      expect(history.scrollRestoration).toBe("manual")
      scrollTo(page, 300)
      history.pushState(null, "", "/c")
      // A new entry has the mode of the one it follows.
      expect(history.scrollRestoration).toBe("manual")
      scrollTo(page, 50)

      await go(page, -1)
      expect(history.scrollRestoration).toBe("manual")
      expect(offset(page)).toBe(50)
      await go(page, -1)
      expect(history.scrollRestoration).toBe("auto")
      expect(offset(page)).toBe(100)
      scrollTo(page, 70)
      await go(page, 1)
      expect(history.scrollRestoration).toBe("manual")
      expect(offset(page)).toBe(70)
    } finally {
      page.detach()
    }
  })

  it("restores nothing when a handler of popstate sets manual, and restores when one sets auto", async () => {
    const page = open()
    try {
      scrollTo(page, 200)
      history.pushState(null, "", "/b")
      scrollTo(page, 0)
      window.onpopstate = () => {
        history.scrollRestoration = "manual"
      }
      await go(page, -1)
      expect(offset(page)).toBe(0)

      // The entry traversed to is in manual mode now, and a handler sets it back before the frame that restores it.
      scrollTo(page, 40)
      history.pushState(null, "", "/c")
      scrollTo(page, 0)
      window.onpopstate = () => {
        history.scrollRestoration = "auto"
      }
      await go(page, -1)
      expect(offset(page)).toBe(40)
      noMismatches(page)
    } finally {
      page.detach()
    }
  })

  it("an entry left while the viewport has no scroll handle keeps the position it had, not 0", async () => {
    const page = open()
    try {
      scrollTo(page, 200)
      history.replaceState(null, "", "/a2")
      const real = page.renderer.getScrollOffset.bind(page.renderer)
      page.renderer.getScrollOffset = () => null
      history.pushState(null, "", "/b")
      page.renderer.getScrollOffset = real

      scrollTo(page, 300)
      await go(page, -1)
      expect(offset(page)).toBe(200)
    } finally {
      page.detach()
    }
  })

  it("keeps the position of an entry replaceState replaces", async () => {
    const page = open()
    try {
      scrollTo(page, 100)
      history.replaceState({ replaced: true }, "", "/a2")
      expect(offset(page)).toBe(100)
      history.pushState(null, "", "/b")
      scrollTo(page, 300)

      await go(page, -1)
      expect(history.state).toEqual({ replaced: true })
      expect(location.pathname).toBe("/a2")
      expect(offset(page)).toBe(100)
    } finally {
      page.detach()
    }
  })

  it("keeps the position of the entry traversed to when popstate replaces its state", async () => {
    const page = open()
    try {
      scrollTo(page, 100)
      history.pushState(null, "", "/b")
      scrollTo(page, 300)
      window.onpopstate = () => history.replaceState({ fixed: true }, "", location.href)
      await go(page, -1)
      expect(history.state).toEqual({ fixed: true })
      expect(offset(page)).toBe(100)
    } finally {
      page.detach()
    }
  })

  it("restores only the last of two traversals that wait for the same frame", async () => {
    const page = open()
    try {
      scrollTo(page, 100)
      history.pushState(null, "", "/b")
      scrollTo(page, 300)
      history.pushState(null, "", "/c")
      scrollTo(page, 500)
      history.back()
      await tick()
      history.back()
      await tick()
      frames(page)
      expect(offset(page)).toBe(100)
      history.forward()
      await tick()
      history.pushState(null, "", "/d")
      frames(page)
      // The push left /b before its restoration ran: /d is not scrolled to /b's position.
      expect(offset(page)).toBe(100)
      history.back()
      await tick()
      frames(page)
      expect(offset(page)).toBe(300)
    } finally {
      page.detach()
    }
  })

  it("a fragment navigation is left like any entry", async () => {
    const page = open()
    try {
      scrollTo(page, 250)
      location.hash = "top"
      scrollTo(page, 600)
      await go(page, -1)
      expect(location.hash).toBe("")
      expect(offset(page)).toBe(250)
    } finally {
      page.detach()
    }
  })
})
