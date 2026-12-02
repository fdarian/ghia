/**
 * With the Solid adapter loaded the document can be written before the first root exists: `createElement`
 * works, and `<html>`, `<head>` and `<body>` are Solid nodes nobody mounted yet. The first root of the
 * window mounts those very objects, with their children, attributes, style, listeners and observers.
 */
import { afterEach, describe, expect, it, vi } from "vitest"
import type { JSX } from "solid-js"
import { document, documentOf, getComputedStyle, registerNodeFactory } from "@ghia/native/host"
import { clearImportedStyles, updateStyle } from "@ghia/native/imported-styles"
import { SOLID_ADAPTER } from "../host.js"
import { solidNodeFactory } from "../pre-render-document.js"
import { createRoot, type Root } from "../root.js"
import { createTestRoot, hasNativeTestRenderer, TestRenderer, type TestRoot } from "../testing.js"

describe.skipIf(!hasNativeTestRenderer)("the document written before the first root, in Solid", () => {
  const roots: TestRoot[] = []

  afterEach(() => {
    while (roots.length > 0) roots.pop()?.unmount()
    clearImportedStyles()
  })

  function mount(ui: () => JSX.Element = () => <div style={{ width: 40, height: 20 }} />): TestRoot {
    const app = createTestRoot({ width: 400, height: 300 })
    roots.push(app)
    app.render(ui)
    return app
  }

  function forget(app: TestRoot): void {
    roots.splice(roots.indexOf(app), 1)
  }

  it("makes elements and text before any root", () => {
    const div = document.createElement("div")
    div.appendChild(document.createTextNode("hello"))
    expect(div.textContent).toBe("hello")
    expect(div.ownerDocument).toBe(document)
    expect(div.isConnected).toBe(false)
    const fragment = document.createDocumentFragment()
    fragment.appendChild(div)
    expect(fragment.childNodes.length).toBe(1)
  })

  it("has an html, head and body that are in the document and take children", () => {
    const html = document.documentElement
    expect(document.documentElement).toBe(html)
    expect(html.parentNode).toBe(document)
    expect(html.isConnected).toBe(true)
    expect([...html.children]).toEqual([document.head, document.body])
    expect(document.body.parentNode).toBe(html)
    expect([...document.childNodes]).toEqual([html])
    expect(document.contains(document.body)).toBe(true)
    expect(html.getRootNode()).toBe(document)
    expect(document.scrollingElement).toBe(html)
    const note = document.createElement("div")
    document.body.appendChild(note)
    expect(note.parentNode).toBe(document.body)
    expect(note.isConnected).toBe(true)
    expect(document.contains(note)).toBe(true)
    note.remove()
    expect(document.body.children.length).toBe(0)
  })

  it("finds an element by id before and after render", () => {
    const style = document.createElement("style")
    style.id = "theme"
    document.head.appendChild(style)
    expect(document.getElementById("theme")).toBe(style)
    expect(document.querySelector("head > style#theme")).toBe(style)
    mount()
    expect(document.getElementById("theme")).toBe(style)
    expect(document.querySelector("head > style#theme")).toBe(style)
  })

  it("keeps html, head, body and what was put in them as the mounted elements", () => {
    const html = document.documentElement
    const head = document.head
    const body = document.body
    const style = document.createElement("style")
    head.appendChild(style)
    mount()
    expect(document.documentElement).toBe(html)
    expect(document.head).toBe(head)
    expect(document.body).toBe(body)
    expect(style.parentNode).toBe(head)
    expect(head.parentNode).toBe(html)
    expect(html.parentNode).toBe(document)
    expect(html.isConnected).toBe(true)
    expect(style.isConnected).toBe(true)
    expect(style.ownerDocument).toBe(document)
    expect(document.childNodes[0]).toBe(html)
    expect([...html.children]).toEqual([head, body])
  })

  it("applies the sheet of a <style> appended to head before render", () => {
    const style = document.createElement("style")
    style.textContent = "body { opacity: 0.5 } .card { opacity: 0.25 }"
    document.head.appendChild(style)
    let card: HTMLElement | undefined
    mount(() => <div class="card" ref={(element) => (card = element as unknown as HTMLElement)} style={{ width: 40, height: 20 }} />)
    expect(getComputedStyle(document.body).opacity).toBe("0.5")
    expect(getComputedStyle(card!).opacity).toBe("0.25")
  })

  it("updates the sheet when textContent is written after render", () => {
    const style = document.createElement("style")
    style.textContent = "body { opacity: 0.5 }"
    document.head.appendChild(style)
    const app = mount()
    expect(getComputedStyle(document.body).opacity).toBe("0.5")
    style.textContent = "body { opacity: 0.75 }"
    app.renderer.flush()
    expect(getComputedStyle(document.body).opacity).toBe("0.75")
    style.remove()
    app.renderer.flush()
    expect(getComputedStyle(document.body).opacity).toBe("1")
  })

  it("applies a class written to <html> before render to a rule of a <style> in the app", () => {
    document.documentElement.classList.add("dark")
    mount(() => (
      <div>
        <style>{"html.dark body { opacity: 0.25 }"}</style>
        <div style={{ width: 40, height: 20 }} />
      </div>
    ))
    expect(getComputedStyle(document.body).opacity).toBe("0.25")
    document.documentElement.classList.remove("dark")
    roots[0].renderer.flush()
    expect(getComputedStyle(document.body).opacity).toBe("1")
  })

  it("applies a class on <html> to a rule of a <style> that was also written before render", () => {
    const style = document.createElement("style")
    style.textContent = "html.dark body { opacity: 0.25 }"
    document.head.appendChild(style)
    document.documentElement.classList.add("dark")
    mount()
    expect(getComputedStyle(document.body).opacity).toBe("0.25")
  })

  it("keeps data attributes, dataset writes and style", () => {
    document.documentElement.dataset.theme = "ink"
    document.body.setAttribute("data-page", "home")
    document.documentElement.style.colorScheme = "dark"
    document.body.style.opacity = "0.5"
    mount()
    expect(document.documentElement.dataset.theme).toBe("ink")
    expect(document.documentElement.getAttribute("data-theme")).toBe("ink")
    expect(document.body.getAttribute("data-page")).toBe("home")
    expect(document.documentElement.style.colorScheme).toBe("dark")
    expect(getComputedStyle(document.body).opacity).toBe("0.5")
  })

  it("moves the live lists when a class is written to <html>", () => {
    const dark = document.getElementsByClassName("dark")
    expect(dark.length).toBe(0)
    document.documentElement.classList.add("dark")
    expect(dark.length).toBe(1)
    expect(dark[0]).toBe(document.documentElement)
    document.documentElement.classList.remove("dark")
    expect(dark.length).toBe(0)
  })

  it("fires listeners added to <body> before render, with their options", () => {
    const seen: string[] = []
    document.body.addEventListener("keydown", (event) => seen.push(`bubble ${event.type}`))
    document.body.addEventListener("keydown", (event) => seen.push(`capture ${event.type}`), { capture: true })
    document.body.addEventListener("keydown", () => seen.push("once"), { once: true })
    mount()
    document.body.dispatchEvent(new Event("keydown", { bubbles: true }))
    document.body.dispatchEvent(new Event("keydown", { bubbles: true }))
    expect(seen).toEqual(["capture keydown", "bubble keydown", "once", "capture keydown", "bubble keydown"])
  })

  it("fires a keydown listener added to <body> before render on a key press", () => {
    let pressed = 0
    document.body.addEventListener("keydown", () => (pressed += 1))
    let button: HTMLElement | undefined
    const app = mount(() => (
      <button ref={(element) => (button = element as unknown as HTMLElement)} style={{ width: 60, height: 24 }}>
        Go
      </button>
    ))
    button!.focus()
    app.renderer.simulateKeystrokes("a")
    expect(pressed).toBeGreaterThan(0)
  })

  it("tells a MutationObserver on <body> from before render about a child the app adds", async () => {
    const records: Array<{ added: number; target: unknown }> = []
    const observer = new MutationObserver((list) => {
      for (const record of list) records.push({ added: record.addedNodes.length, target: record.target })
    })
    observer.observe(document.body, { childList: true })
    document.body.setAttribute("data-x", "1")
    mount()
    await Promise.resolve()
    observer.disconnect()
    expect(records.length).toBeGreaterThan(0)
    expect(records.every((record) => record.target === document.body)).toBe(true)
    expect(records.reduce((sum, record) => sum + record.added, 0)).toBe(1)
  })

  it("tells a MutationObserver on <html> from before render about an attribute written after", async () => {
    const names: string[] = []
    const observer = new MutationObserver((list) => list.forEach((record) => names.push(String(record.attributeName))))
    observer.observe(document.documentElement, { attributes: true })
    mount()
    document.documentElement.classList.add("wide")
    await Promise.resolve()
    observer.disconnect()
    expect(names).toEqual(["class"])
  })

  it("draws a div appended to <body> before render, before the app's own nodes", () => {
    const banner = document.createElement("div")
    banner.id = "banner"
    banner.style.width = "40px"
    banner.style.height = "10px"
    document.body.appendChild(banner)
    let box: HTMLElement | undefined
    const app = mount(() => <div ref={(element) => (box = element as unknown as HTMLElement)} style={{ width: 40, height: 20 }} />)
    expect(banner.parentNode).toBe(document.body)
    expect([...document.body.children]).toEqual([banner, box])
    expect(banner.getBoundingClientRect().height).toBe(10)
    expect(box!.getBoundingClientRect().top).toBe(10)
    expect(document.elementFromPoint(5, 5)).toBe(banner)
    banner.style.height = "30px"
    app.renderer.flush()
    expect(box!.getBoundingClientRect().top).toBe(30)
  })

  it("moves a node from before render into the app after it mounted", () => {
    const portal = document.createElement("div")
    document.body.appendChild(portal)
    let box: HTMLElement | undefined
    mount(() => <div ref={(element) => (box = element as unknown as HTMLElement)} style={{ width: 40, height: 20 }} />)
    box!.appendChild(portal)
    expect(portal.parentNode).toBe(box)
    expect(portal.isConnected).toBe(true)
  })

  it("is empty-valued for getComputedStyle before render, as for any element in no window", () => {
    const style = getComputedStyle(document.body)
    expect(style.opacity).toBe("")
  })

  it("gives a second window its own document, with nothing of the first's", () => {
    const style = document.createElement("style")
    style.textContent = "body { opacity: 0.5 }"
    document.head.appendChild(style)
    document.body.setAttribute("data-first", "1")
    mount()
    const second = mount()
    const other = documentOf(second.renderer)
    expect(other).not.toBe(document)
    expect(other.body).not.toBe(document.body)
    expect(other.body.hasAttribute("data-first")).toBe(false)
    expect(other.head.contains(style)).toBe(false)
    expect(other.documentElement.parentNode).toBe(other)
    expect(getComputedStyle(document.body).opacity).toBe("0.5")
    expect(getComputedStyle(other.body).opacity).toBe("1")
    expect(document.body.getAttribute("data-first")).toBe("1")
  })

  it("appends the imported sheets to head after what was written there before render", () => {
    updateStyle("app.css", "body { opacity: 0.5 }")
    const style = document.createElement("style")
    style.textContent = "body { opacity: 0.25 }"
    document.head.appendChild(style)
    mount()
    const sheets = [...document.head.children]
    expect(sheets.length).toBe(2)
    expect(sheets[0]).toBe(style)
    expect(sheets[1].textContent).toBe("body { opacity: 0.5 }")
    expect(getComputedStyle(document.body).opacity).toBe("0.5")
  })

  it("makes fresh elements after the last root unmounts, with nothing carried a second time", () => {
    const first = document.documentElement
    first.classList.add("dark")
    const app = mount()
    expect(document.documentElement).toBe(first)
    app.unmount()
    forget(app)
    const second = document.documentElement
    expect(second).not.toBe(first)
    expect(second.isConnected).toBe(true)
    expect(second.parentNode).toBe(document)
    expect(second.hasAttribute("class")).toBe(false)
    expect(first.isConnected).toBe(false)
    second.classList.add("light")
    mount()
    expect(document.documentElement).toBe(second)
    expect(document.documentElement.getAttribute("class")).toBe("light")
  })

  it("refuses, before it changes anything, a node of another window put in a window's tree before its root", () => {
    mount()
    const inner = document.createElement("div")
    document.body.appendChild(inner)
    const outer = document.createElement("section")
    outer.appendChild(inner)
    const preRender = new TestRenderer({ width: 400, height: 300 })
    try {
      const body = documentOf(preRender).body
      expect(() => body.appendChild(inner)).toThrow()
      expect(() => body.appendChild(outer)).toThrow()
      expect(inner.parentNode).toBe(outer)
      expect(outer.parentNode).toBeNull()
      expect(body.children.length).toBe(0)
      const own = documentOf(preRender).createElement("div")
      body.appendChild(own)
      expect(body.children.length).toBe(1)
      const app = createRoot(preRender)
      app.render(() => <div style={{ width: 40, height: 20 }} />)
      preRender.flush()
      expect(own.isConnected).toBe(true)
      app.unmount()
    } finally {
      preRender.dispose()
    }
  })

  describe("a node that outlives the root of its window", () => {
    const size = { width: 400, height: 300 }

    function render(app: Root, renderer: TestRenderer): void {
      app.render(() => <div style={{ width: 40, height: 20 }} />)
      renderer.flush()
    }

    function portalHost(renderer: TestRenderer): HTMLElement {
      const host = documentOf(renderer).createElement("div")
      host.style.width = "30px"
      host.style.height = "10px"
      return host
    }

    function nativeIdOf(node: object): number {
      return (node as { nativeId: number }).nativeId
    }

    it("is released with the root and appended again before the next render", () => {
      const renderer = new TestRenderer(size)
      try {
        const first = createRoot(renderer)
        render(first, renderer)
        const host = portalHost(renderer)
        documentOf(renderer).body.appendChild(host)
        expect(nativeIdOf(host)).toBeGreaterThan(0)
        first.unmount()
        renderer.flush()
        expect(host.isConnected).toBe(false)
        expect(nativeIdOf(host)).toBe(0)
        documentOf(renderer).body.appendChild(host)
        expect(host.isConnected).toBe(true)
        const second = createRoot(renderer)
        render(second, renderer)
        expect(host.isConnected).toBe(true)
        expect(nativeIdOf(host)).toBeGreaterThan(0)
        expect(host.getBoundingClientRect().width).toBe(30)
        second.unmount()
      } finally {
        renderer.dispose()
      }
    })

    it("is appended again after the next render and drawn", () => {
      const renderer = new TestRenderer(size)
      try {
        const first = createRoot(renderer)
        render(first, renderer)
        const host = portalHost(renderer)
        documentOf(renderer).body.appendChild(host)
        first.unmount()
        renderer.flush()
        const second = createRoot(renderer)
        render(second, renderer)
        documentOf(renderer).body.appendChild(host)
        renderer.flush()
        expect(host.isConnected).toBe(true)
        expect(nativeIdOf(host)).toBeGreaterThan(0)
        expect(host.getBoundingClientRect().width).toBe(30)
        expect(documentOf(renderer).elementFromPoint(5, 25)).toBe(host)
        second.unmount()
      } finally {
        renderer.dispose()
      }
    })

    it("is placed again after it was taken out of the document before the root unmounted", () => {
      const renderer = new TestRenderer(size)
      try {
        const first = createRoot(renderer)
        render(first, renderer)
        const host = portalHost(renderer)
        documentOf(renderer).body.appendChild(host)
        renderer.flush()
        host.remove()
        renderer.flush()
        first.unmount()
        renderer.flush()
        const second = createRoot(renderer)
        render(second, renderer)
        documentOf(renderer).body.appendChild(host)
        renderer.flush()
        expect(host.isConnected).toBe(true)
        expect(host.getBoundingClientRect().width).toBe(30)
        second.unmount()
      } finally {
        renderer.dispose()
      }
    })

    it("is placed in the tree of a second window", () => {
      const renderer = new TestRenderer(size)
      const other = mount()
      try {
        const first = createRoot(renderer)
        render(first, renderer)
        const host = portalHost(renderer)
        const label = documentOf(renderer).createTextNode("kept")
        host.appendChild(label)
        documentOf(renderer).body.appendChild(host)
        first.unmount()
        renderer.flush()
        documentOf(other.renderer).body.appendChild(host)
        other.renderer.flush()
        expect(host.isConnected).toBe(true)
        expect(host.textContent).toBe("kept")
        expect(host.getBoundingClientRect().width).toBe(30)
        expect(documentOf(other.renderer).elementFromPoint(5, 25)).toBe(host)
      } finally {
        renderer.dispose()
      }
    })
  })

  describe("the selection of a control kept in JS", () => {
    it("is dropped when the control mounts, so a later release starts from the default caret", async () => {
      const renderer = new TestRenderer({ width: 400, height: 300 })
      try {
        const root = createRoot(renderer)
        root.render(() => <div style={{ width: 40, height: 20 }} />)
        renderer.flush()
        const input = documentOf(renderer).createElement("input")
        input.setAttribute("value", "hello world")
        input.setSelectionRange(1, 2)
        documentOf(renderer).body.appendChild(input)
        renderer.flush()
        input.setSelectionRange(5, 8)
        input.remove()
        renderer.flush()
        await Promise.resolve()
        expect([input.selectionStart, input.selectionEnd]).toEqual([0, 0])
        root.unmount()
      } finally {
        renderer.dispose()
      }
    })
  })

  describe("a node in no window", () => {
    it("has no animations and no pointer capture", () => {
      const div = document.createElement("div")
      expect(div.getAnimations()).toEqual([])
      expect(div.hasPointerCapture(1)).toBe(false)
    })

    it("has no scroll position and scrolling does nothing, and none of it throws", () => {
      const div = document.createElement("div")
      div.scrollTop = 40
      div.scrollLeft = 40
      expect(() => {
        div.scrollTo(0, 40)
        div.scrollBy(0, 40)
        div.scrollIntoView()
      }).not.toThrow()
      expect(div.scrollTop).toBe(0)
      expect(div.scrollLeft).toBe(0)
      expect(div.scrollHeight).toBe(0)
      expect(div.clientHeight).toBe(0)
    })

    it("delivers click() to its listeners and its ancestors', as a browser's detached element does", () => {
      const outer = document.createElement("section")
      const div = document.createElement("div")
      outer.appendChild(div)
      const onInner = vi.fn()
      const onOuter = vi.fn()
      div.addEventListener("click", onInner)
      outer.addEventListener("click", onOuter)
      div.click()
      expect(onInner).toHaveBeenCalledTimes(1)
      expect(onOuter).toHaveBeenCalledTimes(1)
      const event = onInner.mock.calls[0][0] as MouseEvent
      expect(event.type).toBe("click")
      expect(event.target).toBe(div)
    })
  })

  it("gives the elements up when the root that bound them fails to start, and the next root has new ones", () => {
    const html = document.documentElement
    const failing = new TestRenderer({ width: 400, height: 300 })
    const setWindowKeyEvents = failing.setWindowKeyEvents.bind(failing)
    let refused = false
    failing.setWindowKeyEvents = (...args) => {
      if (refused) return setWindowKeyEvents(...args)
      refused = true
      throw new Error("refused")
    }
    expect(() => createRoot(failing)).toThrow("refused")
    failing.dispose()
    const fresh = document.documentElement
    expect(fresh).not.toBe(html)
    expect(fresh.parentNode).toBe(document)
    mount()
    expect(document.documentElement).toBe(fresh)
  })

  it("keeps the original error when releasing a root that failed to start throws too", () => {
    const renderer = new TestRenderer({ width: 400, height: 300 })
    try {
      let failed = false
      const setWindowKeyEvents = renderer.setWindowKeyEvents.bind(renderer)
      renderer.setWindowKeyEvents = (...args) => {
        if (failed) return setWindowKeyEvents(...args)
        failed = true
        throw new Error("refused")
      }
      const applyBatch = renderer.applyBatch
      vi.spyOn(renderer, "applyBatch").mockImplementation((...args) => {
        if (failed) throw new Error("flush refused")
        return applyBatch(...args)
      })
      document.head.appendChild(document.createElement("style"))
      const error = (() => {
        try {
          createRoot(renderer)
        } catch (thrown) {
          return thrown
        }
        throw new Error("the root started")
      })()

      expect(error).toBeInstanceOf(AggregateError)
      expect((error as AggregateError).message).toBe("refused")
      expect((error as AggregateError).errors.map((cause: Error) => cause.message)).toEqual(["refused", "flush refused"])
    } finally {
      renderer.dispose()
    }
  })

  it("tears the document down when the root fails after it bound the elements, so the next root draws what is appended", () => {
    const renderer = new TestRenderer({ width: 400, height: 300 })
    try {
      let calls = 0
      const setWindowKeyEvents = renderer.setWindowKeyEvents.bind(renderer)
      renderer.setWindowKeyEvents = (...args) => {
        if (calls++ === 0) throw new Error("refused once")
        return setWindowKeyEvents(...args)
      }
      const host = documentOf(renderer).createElement("div")
      host.style.width = "30px"
      host.style.height = "10px"
      documentOf(renderer).body.appendChild(host)
      expect(() => createRoot(renderer)).toThrow("refused once")

      const root = createRoot(renderer)
      root.render(() => <div style={{ width: 40, height: 20 }} />)
      renderer.flush()
      documentOf(renderer).body.appendChild(host)
      renderer.flush()
      expect(host.isConnected).toBe(true)
      expect(host.getBoundingClientRect().width).toBe(30)
      root.unmount()
    } finally {
      renderer.dispose()
    }
  })

  it("keeps what was written before render when the root that took the elements fails before it bound any", () => {
    // Elements the adapter refuses: the root's type check fails before it changes them.
    registerNodeFactory(SOLID_ADAPTER, {
      ...solidNodeFactory,
      createDocumentElements(owner) {
        const elements = solidNodeFactory.createDocumentElements(owner)
        return { html: elements.html, head: {} as never, body: elements.body }
      },
    })
    try {
      const html = document.documentElement
      const failing = new TestRenderer({ width: 400, height: 300 })
      expect(() => createRoot(failing)).toThrow("were not made by the Solid adapter")
      failing.dispose()
      expect(document.documentElement).toBe(html)
    } finally {
      registerNodeFactory(SOLID_ADAPTER, solidNodeFactory)
    }
    // The adapter evaluated again: what the old factory made and nobody bound is not the next root's.
    expect(document.documentElement.parentNode).toBe(document)
    mount()
  })

  it("registers the adapter's factory by importing only the register module, so a document read before the entry has Solid elements", async () => {
    registerNodeFactory(SOLID_ADAPTER, {
      ...solidNodeFactory,
      createElement() {
        throw new Error("the factory the register module replaces")
      },
    })
    try {
      vi.resetModules()
      await import("../register.js")
      const host = await import("../host.js")
      expect(document.createElement("div")).toBeInstanceOf(host.HostElement)
      expect(host.isHostElement(document.documentElement)).toBe(true)
      expect(host.isHostElement(document.body)).toBe(true)
    } finally {
      registerNodeFactory(SOLID_ADAPTER, solidNodeFactory)
    }
  })
})
