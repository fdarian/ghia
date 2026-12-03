/**
 * With the React adapter loaded the document can be written before the first root exists: `createElement`
 * works, and `<html>`, `<head>` and `<body>` are React host nodes nobody mounted yet. The first root of the
 * window mounts those very objects, with their children, attributes, style, listeners and observers.
 */
import { afterEach, describe, expect, it, vi } from "vitest"
import type { ReactNode } from "react"
import { document, documentOf, getComputedStyle, registerNodeFactory } from "@ghia/native/host"
import { clearImportedStyles, updateStyle } from "@ghia/native/imported-styles"
import { REACT_ADAPTER, reactNodeFactory } from "../reconciler/pre-render-document.js"
import { containerOf } from "../reconciler/host-nodes.js"
import { createPortal } from "../reconciler/portal.js"
import { createRoot, flushSync } from "../reconciler/reconciler.js"
import type { PublicInstance } from "../types/host.js"
import { createTestRoot, hasNativeTestRenderer, TestRenderer, type TestRoot } from "../testing.js"

describe.skipIf(!hasNativeTestRenderer)("the document written before the first root, in React", () => {
  const roots: TestRoot[] = []

  afterEach(() => {
    while (roots.length > 0) roots.pop()?.unmount()
    clearImportedStyles()
  })

  function mount(ui: ReactNode = <div style={{ width: 40, height: 20 }} />): TestRoot {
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

  it("reflects the window's handlers on the pre-render <body>, before and after the root mounts", () => {
    const handler = () => {}
    try {
      expect(document.body.onscroll).toBeNull()
      document.body.onscroll = handler
      expect(window.onscroll).toBe(handler)
      expect(document.body.onscroll).toBe(handler)
      expect("onscroll" in document.documentElement).toBe(false)
      mount()
      expect(window.onscroll).toBe(handler)
      expect(document.body.onscroll).toBe(handler)
    } finally {
      window.onscroll = null
    }
  })

  it("applies the sheet of a <style> appended to head before render", () => {
    const style = document.createElement("style")
    style.textContent = "body { opacity: 0.5 } .card { opacity: 0.25 }"
    document.head.appendChild(style)
    let card: HTMLElement | undefined
    mount(<div className="card" ref={(element) => (card = (element as unknown as HTMLElement | null) ?? card)} style={{ width: 40, height: 20 }} />)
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
    mount(
      <div>
        <style>{"html.dark body { opacity: 0.25 }"}</style>
        <div style={{ width: 40, height: 20 }} />
      </div>
    )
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
    const app = mount(
      <button ref={(element) => (button = (element as unknown as HTMLElement | null) ?? button)} style={{ width: 60, height: 24 }}>
        Go
      </button>
    )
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
    const app = mount(<div ref={(element) => (box = (element as unknown as HTMLElement | null) ?? box)} style={{ width: 40, height: 20 }} />)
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
    mount(<div ref={(element) => (box = (element as unknown as HTMLElement | null) ?? box)} style={{ width: 40, height: 20 }} />)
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

  it("gives a node made before any root its id and window when it is placed under one", () => {
    const div = document.createElement("div")
    const label = document.createTextNode("hello")
    div.appendChild(label)
    const unbound = (div as unknown as { nativeId: number }).nativeId
    expect(unbound).toBe(0)
    expect(div.isConnected).toBe(false)
    mount()
    document.body.appendChild(div)
    expect((div as unknown as { nativeId: number }).nativeId).toBeGreaterThan(0)
    expect((label as unknown as { nativeId: number }).nativeId).toBeGreaterThan(0)
    expect(div.isConnected).toBe(true)
    expect(div.getBoundingClientRect().width).toBeGreaterThan(0)
  })

  it("keeps the window a node was first placed under: another window refuses it", () => {
    const div = document.createElement("div")
    mount()
    const second = mount()
    document.body.appendChild(div)
    expect(() => documentOf(second.renderer).body.appendChild(div)).toThrow()
    expect(div.parentNode).toBe(document.body)
  })

  it("refuses, before it changes anything, a tree that holds a node of another window", () => {
    mount()
    const second = mount()
    const inner = document.createElement("div")
    document.body.appendChild(inner)
    const outer = document.createElement("section")
    outer.appendChild(inner)
    const children = documentOf(second.renderer).body.children.length
    expect(() => documentOf(second.renderer).body.appendChild(outer)).toThrow()
    expect(outer.parentNode).toBeNull()
    expect(documentOf(second.renderer).body.children.length).toBe(children)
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
      flushSync(() => app.render(<div style={{ width: 40, height: 20 }} />))
      preRender.flush()
      expect(own.isConnected).toBe(true)
      app.unmount()
    } finally {
      preRender.dispose()
    }
  })

  describe("a node that outlives the root of its window", () => {
    const size = { width: 400, height: 300 }

    function render(app: ReturnType<typeof createRoot>, renderer: TestRenderer): void {
      flushSync(() => app.render(<div style={{ width: 40, height: 20 }} />))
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

    it("portals into a host that outlived its root through the next root's container", () => {
      const renderer = new TestRenderer(size)
      try {
        const host = portalHost(renderer)
        const onClick = vi.fn()
        const App = () => createPortal(<button style={{ width: 30, height: 10 }} onClick={onClick} />, host as unknown as PublicInstance)
        documentOf(renderer).body.appendChild(host)
        const first = createRoot(renderer)
        flushSync(() => first.render(<App />))
        renderer.flush()
        renderer.nativeSimulateClick(5, 5)
        expect(onClick).toHaveBeenCalledTimes(1)
        first.unmount()
        renderer.flush()

        documentOf(renderer).body.appendChild(host)
        const second = createRoot(renderer)
        flushSync(() => second.render(<App />))
        renderer.flush()
        const button = host.firstElementChild!
        expect(documentOf(renderer).elementFromPoint(5, 5)).toBe(button)
        renderer.nativeSimulateClick(5, 5)
        expect(onClick).toHaveBeenCalledTimes(2)
        second.unmount()
      } finally {
        renderer.dispose()
      }
    })

    it("reports a node released at the unmount as in no window", () => {
      const renderer = new TestRenderer(size)
      try {
        const first = createRoot(renderer)
        render(first, renderer)
        const host = portalHost(renderer)
        documentOf(renderer).body.appendChild(host)
        renderer.flush()
        host.remove()
        first.unmount()
        renderer.flush()
        expect(containerOf(host as never)).toBeNull()
        expect(nativeIdOf(host)).toBe(0)
      } finally {
        renderer.dispose()
      }
    })

    it("lets a panel whose root unmounted take a node of a live window, as a node in no window does", () => {
      const renderer = new TestRenderer(size)
      const other = mount()
      try {
        const first = createRoot(renderer)
        render(first, renderer)
        const panel = portalHost(renderer)
        documentOf(renderer).body.appendChild(panel)
        renderer.flush()
        panel.remove()
        renderer.flush()
        first.unmount()
        renderer.flush()
        const node = documentOf(other.renderer).createElement("div")
        documentOf(other.renderer).body.appendChild(node)
        other.renderer.flush()
        panel.appendChild(node)
        expect(node.parentNode).toBe(panel)
        expect(node.isConnected).toBe(false)
      } finally {
        renderer.dispose()
      }
    })

    it("refuses a node of a live window in a panel kept from a closed root once the panel is in another window's pre-render tree", () => {
      const live = new TestRenderer(size)
      const preRender = new TestRenderer(size)
      try {
        const first = createRoot(live)
        render(first, live)
        const panel = portalHost(live)
        documentOf(live).body.appendChild(panel)
        live.flush()
        panel.remove()
        live.flush()
        first.unmount()
        live.flush()
        const second = createRoot(live)
        render(second, live)
        const node = documentOf(live).createElement("div")
        documentOf(live).body.appendChild(node)
        live.flush()

        documentOf(preRender).body.appendChild(panel)
        expect(() => panel.appendChild(node)).toThrow(expect.objectContaining({ name: "HierarchyRequestError" }))
        expect(node.parentNode).toBe(documentOf(live).body)
        const root = createRoot(preRender)
        render(root, preRender)
        expect(panel.isConnected).toBe(true)
        root.unmount()
        second.unmount()
      } finally {
        live.dispose()
        preRender.dispose()
      }
    })

    it("has its input members read the window it is in now", () => {
      const renderer = new TestRenderer(size)
      try {
        const first = createRoot(renderer)
        render(first, renderer)
        const input = documentOf(renderer).createElement("input")
        documentOf(renderer).body.appendChild(input)
        renderer.flush()
        input.focus()
        // Handing the element out as `activeElement` attaches the members of its type.
        expect(documentOf(renderer).activeElement).toBe(input)
        first.unmount()
        renderer.flush()
        const second = createRoot(renderer)
        render(second, renderer)
        documentOf(renderer).body.appendChild(input)
        renderer.flush()
        input.focus()
        expect(documentOf(renderer).activeElement).toBe(input)
        input.value = "abc"
        input.setSelectionRange(1, 2)
        expect(input.selectionStart).toBe(1)
        expect(input.selectionEnd).toBe(2)
        second.unmount()
      } finally {
        renderer.dispose()
      }
    })
  })

  describe("a node made by document.createElement", () => {
    it("has the members of its type before any root, answering from JS", () => {
      const input = document.createElement("input")
      input.value = "hello"
      expect([input.selectionStart, input.selectionEnd]).toEqual([5, 5])
      input.select()
      expect([input.selectionStart, input.selectionEnd]).toEqual([0, 5])
      input.setSelectionRange(1, 3)
      expect([input.selectionStart, input.selectionEnd]).toEqual([1, 3])
      const img = document.createElement("img") as unknown as { setImage(bytes: Uint8Array): void }
      expect(() => img.setImage(new Uint8Array([1]))).not.toThrow()
      expect(() => (document.createElement("form") as HTMLFormElement).requestSubmit()).toThrow()
    })

    it("has them in a live root without a ref handing the node out", () => {
      const renderer = new TestRenderer({ width: 400, height: 300 })
      try {
        const root = createRoot(renderer)
        flushSync(() => root.render(<div style={{ width: 40, height: 20 }} />))
        renderer.flush()
        const input = documentOf(renderer).createElement("input")
        input.value = "abc"
        documentOf(renderer).body.appendChild(input)
        renderer.flush()
        input.select()
        expect([input.selectionStart, input.selectionEnd]).toEqual([0, 3])
        root.unmount()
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
        flushSync(() => root.render(<div style={{ width: 40, height: 20 }} />))
        renderer.flush()
        const input = documentOf(renderer).createElement("input")
        input.setAttribute("value", "hello world")
        input.setSelectionRange(1, 2)
        documentOf(renderer).body.appendChild(input)
        renderer.flush()
        input.setSelectionRange(5, 8)
        input.remove()
        // Nodes code took out are released in a microtask.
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
    const style = document.createElement("style")
    style.textContent = "body { opacity: 0.5 }"
    document.head.appendChild(style)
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
    expect(getComputedStyle(document.body).opacity).toBe("1")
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
      flushSync(() => root.render(<div style={{ width: 40, height: 20 }} />))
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

  it("stops the window listeners of a root that failed to start after it turned them on", () => {
    const renderer = new TestRenderer({ width: 400, height: 300 })
    try {
      const keyEvents: boolean[] = []
      const setWindowKeyEvents = renderer.setWindowKeyEvents.bind(renderer)
      renderer.setWindowKeyEvents = (...args) => {
        keyEvents.push(args[0])
        return setWindowKeyEvents(...args)
      }
      let appearanceCalls = 0
      renderer.setWindowAppearanceChange = () => {
        if (appearanceCalls++ === 0) throw new Error("refused")
      }
      expect(() => createRoot(renderer)).toThrow("refused")

      expect(keyEvents).toEqual([true, false])
    } finally {
      renderer.dispose()
    }
  })

  it("keeps what was written before render when the root that took the elements fails before it bound any", () => {
    // Elements the adapter refuses: the root's type check fails before it changes them.
    registerNodeFactory(REACT_ADAPTER, {
      ...reactNodeFactory,
      createDocumentElements(owner) {
        const elements = reactNodeFactory.createDocumentElements(owner)
        return { html: elements.html, head: {} as never, body: elements.body }
      },
    })
    try {
      const html = document.documentElement
      const failing = new TestRenderer({ width: 400, height: 300 })
      expect(() => createRoot(failing)).toThrow("were not made by the React adapter")
      failing.dispose()
      expect(document.documentElement).toBe(html)
    } finally {
      registerNodeFactory(REACT_ADAPTER, reactNodeFactory)
    }
    expect(document.documentElement.parentNode).toBe(document)
    mount()
  })

  it("registers the adapter's factory by importing only the register module, so a document read before the entry has React elements", async () => {
    registerNodeFactory(REACT_ADAPTER, {
      ...reactNodeFactory,
      createElement() {
        throw new Error("the factory the register module replaces")
      },
    })
    try {
      vi.resetModules()
      await import("../register.js")
      const nodes = await import("../reconciler/host-nodes.js")
      expect(nodes.isHostInstance(document.createElement("div"))).toBe(true)
      expect(nodes.isHostInstance(document.documentElement)).toBe(true)
      expect(nodes.isHostInstance(document.body)).toBe(true)
    } finally {
      registerNodeFactory(REACT_ADAPTER, reactNodeFactory)
    }
  })
})
