/**
 * The document before its window has a root: with no adapter registered it answers with JS-only
 * stand-ins, and a registered adapter makes `createElement` work and makes the document's
 * `<html>`, `<head>` and `<body>` its own nodes, which its first root takes as the mounted ones.
 */
import { afterEach, describe, expect, it, vi } from "vitest"
import { DOM_BINDING, HTMLElement, Text, type Document, type ElementBinding, type Node, type TextBinding } from "../dom/nodes.js"
import { defineDomMembers } from "../dom-members.js"
import { preRenderDocumentElements, registerNodeFactory, type PreRenderNodeFactory } from "../dom/pre-render-document.js"
import { bindPreRenderDocumentElements, document, documentOf, installElementSource, takePreRenderDocumentElements, type DocumentElements } from "../events/window-target.js"
import type { NativeRenderer } from "../host.js"
import { createRendererState } from "../renderer-state.js"
import "../dom-globals.js"

/** An element kept the way an adapter keeps one: it has no window until a root mounts it, and `top` is the document the tree it is in is in. */
class Fake extends HTMLElement {
  parent: Fake | null = null
  top: Document | null = null
  readonly kids: Array<Fake | FakeText> = []
  constructor(readonly type: string) {
    super()
  }
  [DOM_BINDING](): ElementBinding {
    const element = this
    return {
      get parent() {
        return (element.parent ?? element.top) as Node | null
      },
      children: element.kids as readonly Node[],
      get connected() {
        return rootOf(element) !== null
      },
      root: null,
      type: element.type,
      prop: () => undefined,
      propNames: () => [],
      style: {},
      assertSameWindow() {},
      insertBefore(child, before) {
        const node = child as unknown as Fake | FakeText
        node.parent?.kids.splice(node.parent.kids.indexOf(node), 1)
        const index = before === null ? element.kids.length : element.kids.indexOf(before as never)
        element.kids.splice(index, 0, node)
        node.parent = element
      },
      removeChild(child) {
        const node = child as unknown as Fake | FakeText
        element.kids.splice(element.kids.indexOf(node), 1)
        node.parent = null
      },
      createText: (data) => new FakeText(data) as unknown as Text,
      createElement: (type) => new Fake(type) as never,
      createFragment: () => {
        throw new Error("not used")
      },
    }
  }
}

class FakeText extends Text {
  parent: Fake | null = null
  constructor(public text: string) {
    super()
  }
  [DOM_BINDING](): TextBinding {
    return { parent: this.parent as Node | null, children: [], connected: false, root: null, data: this.text }
  }
}

function rootOf(node: Fake): Document | null {
  let current = node
  while (current.parent !== null) current = current.parent
  return current.top
}

defineDomMembers(Fake.prototype, (element: Fake) => ({
  listeners: undefined as never,
  style: {},
  connected: rootOf(element) !== null,
  prop: () => undefined,
  propNames: () => [],
}))

function documentElementsOf(owner: Document): DocumentElements {
  const html = new Fake("html")
  const head = new Fake("head")
  const body = new Fake("body")
  html.top = owner
  head.parent = html
  body.parent = html
  html.kids.push(head, body)
  return { html, head, body }
}

function factory(): PreRenderNodeFactory {
  return {
    createElement: (type) => new Fake(type),
    createTextNode: (data) => new FakeText(data) as unknown as Text,
    createDocumentFragment: () => {
      throw new Error("not used")
    },
    createDocumentElements: (owner) => documentElementsOf(owner),
  }
}

/** A root mounts: its own elements are the document's until it unmounts. */
function mountRoot(renderer: NativeRenderer, elements: DocumentElements): () => void {
  return installElementSource(renderer, () => undefined, () => elements)
}

describe("the document before a root", () => {
  const cleanups: Array<() => void> = []

  afterEach(() => {
    while (cleanups.length > 0) cleanups.pop()?.()
    // A mount and an unmount of a root drop what the document made while it had none.
    mountRoot({} as NativeRenderer, documentElementsOf(document as unknown as Document))()
  })

  function register(name: string): void {
    cleanups.push(registerNodeFactory(name, factory()))
  }

  describe("with no adapter registered", () => {
    it("answers with stand-ins that take no children, and createElement throws", () => {
      expect(() => document.createElement("div")).toThrow(/needs a mounted Ghia root/)
      expect(() => document.createTextNode("x")).toThrow(/needs a mounted Ghia root/)
      const body = document.body
      expect(document.body).toBe(body)
      expect(body.parentNode?.parentNode).toBe(document)
      expect(() => body.appendChild(new Fake("div") as never)).toThrow(/no root mounted/)
    })
  })

  describe("with one adapter registered", () => {
    it("makes nodes, and answers with its own html, head and body, one object every read", () => {
      register("fake")
      const div = document.createElement("div")
      expect(div).toBeInstanceOf(Fake)
      expect(div.ownerDocument).toBe(document)
      const html = document.documentElement
      expect(html).toBeInstanceOf(Fake)
      expect(document.documentElement).toBe(html)
      expect(html.parentNode).toBe(document)
      expect(html.isConnected).toBe(true)
      expect(html.ownerDocument).toBe(document)
      expect(document.childNodes).toEqual([html])
      expect([...html.children]).toEqual([document.head, document.body])
      expect(document.body.parentNode).toBe(html)
      expect(document.contains(document.body)).toBe(true)
      expect(html.getRootNode()).toBe(document)
      expect(document.head.ownerDocument).toBe(document)
    })

    it("takes children before a root exists", () => {
      register("fake")
      const div = document.createElement("div")
      document.body.appendChild(div)
      expect(div.parentNode).toBe(document.body)
      expect(div.isConnected).toBe(true)
      expect(document.contains(div)).toBe(true)
      document.body.removeChild(div)
      expect(div.parentNode).toBeNull()
    })

    it("hands the elements to the adapter that made them, and keeps them as the root's", () => {
      register("fake")
      const renderer = {} as NativeRenderer
      const html = document.documentElement
      const body = document.body
      expect(takePreRenderDocumentElements(renderer, "other")).toBeUndefined()
      const taken = takePreRenderDocumentElements(renderer, "fake")
      expect(taken?.html).toBe(html)
      expect(taken?.body).toBe(body)
      // Until the root is installed the document still answers with them.
      expect(document.documentElement).toBe(html)
      cleanups.push(mountRoot(renderer, taken as DocumentElements))
      expect(document.documentElement).toBe(html)
      expect(document.body).toBe(body)
      expect(takePreRenderDocumentElements({} as NativeRenderer, "fake")).toBeUndefined()
    })

    it("makes new elements after the last root unmounts", () => {
      register("fake")
      const first = document.documentElement
      const renderer = {} as NativeRenderer
      const remove = mountRoot(renderer, takePreRenderDocumentElements(renderer, "fake") as DocumentElements)
      expect(document.documentElement).toBe(first)
      remove()
      const second = document.documentElement
      expect(second).not.toBe(first)
      expect(second.parentNode).toBe(document)
      expect(document.documentElement).toBe(second)
    })

    it("takes nothing for a window that has not made its elements, and a second window has its own", () => {
      register("fake")
      const first = {} as NativeRenderer
      const second = {} as NativeRenderer
      const html = document.documentElement
      cleanups.push(mountRoot(first, takePreRenderDocumentElements(first, "fake") as DocumentElements))
      expect(takePreRenderDocumentElements(second, "fake")).toBeUndefined()
      const other = documentOf(second)
      expect(other).not.toBe(document)
      const otherHtml = other.documentElement
      expect(otherHtml).not.toBe(html)
      expect(otherHtml.parentNode).toBe(other)
      expect(takePreRenderDocumentElements(second, "fake")?.html).toBe(otherHtml)
      expect(document.documentElement).toBe(html)
    })

    it("gives the claimed elements up when the root that bound them is detached before it is installed, and hands new ones to the next root", () => {
      register("fake")
      const renderer = {} as NativeRenderer
      const html = document.documentElement
      const binding = createRendererState(renderer).attach()
      expect(takePreRenderDocumentElements(renderer, "fake")?.html).toBe(html)
      bindPreRenderDocumentElements(renderer)
      expect(binding.detach()).toBe(true)
      const fresh = document.documentElement
      expect(fresh).not.toBe(html)
      expect(fresh.parentNode).toBe(document)
      const second = createRendererState(renderer).attach()
      expect(takePreRenderDocumentElements(renderer, "fake")?.html).toBe(fresh)
      cleanups.push(mountRoot(renderer, takePreRenderDocumentElements(renderer, "fake") as DocumentElements))
      second.detach()
    })

    it("hands the same elements to the next root when the root that took them failed before it bound any", () => {
      register("fake")
      const renderer = {} as NativeRenderer
      const html = document.documentElement
      const body = document.body
      const child = document.createElement("div")
      body.appendChild(child)
      const binding = createRendererState(renderer).attach()
      expect(takePreRenderDocumentElements(renderer, "fake")?.html).toBe(html)
      expect(binding.detach()).toBe(true)
      expect(document.documentElement).toBe(html)
      expect(child.parentNode).toBe(body)
      const second = createRendererState(renderer).attach()
      expect(takePreRenderDocumentElements(renderer, "fake")?.html).toBe(html)
      cleanups.push(mountRoot(renderer, takePreRenderDocumentElements(renderer, "fake") as DocumentElements))
      second.detach()
    })

    it("keeps what the document made when a root that took nothing is detached", () => {
      register("fake")
      const renderer = {} as NativeRenderer
      const html = document.documentElement
      createRendererState(renderer).attach().detach()
      expect(document.documentElement).toBe(html)
    })

    it("keeps the stand-ins a document made before the adapter registered until a root carries them", () => {
      const standIn = document.documentElement
      register("fake")
      expect(document.documentElement).toBe(standIn)
      expect(takePreRenderDocumentElements({} as NativeRenderer, "fake")).toBeUndefined()
    })
  })

  describe("with several adapters registered", () => {
    it("throws from createElement naming them, and answers with the stand-ins", () => {
      register("first")
      register("second")
      expect(() => document.createElement("div")).toThrow(/first, second/)
      expect(() => document.createTextNode("x")).toThrow(/first, second/)
      expect(document.documentElement).not.toBeInstanceOf(Fake)
      expect(document.documentElement.parentNode).toBe(document)
    })
  })

  describe("when the adapter is evaluated again", () => {
    it("drops the elements nobody claimed that the replaced factory made", () => {
      register("fake")
      const stale = document.documentElement
      register("fake")
      const fresh = document.documentElement
      expect(fresh).not.toBe(stale)
      expect(document.documentElement).toBe(fresh)
      expect(fresh.parentNode).toBe(document)
    })

    it("hands a root only the elements of the factory registered now", () => {
      register("fake")
      const stale = document.documentElement
      register("fake")
      const renderer = {} as NativeRenderer
      expect(takePreRenderDocumentElements(renderer, "fake")).toBeUndefined()
      expect(document.documentElement).not.toBe(stale)
    })

    it("keeps the elements a root claimed", () => {
      register("fake")
      const html = document.documentElement
      const renderer = {} as NativeRenderer
      expect(takePreRenderDocumentElements(renderer, "fake")?.html).toBe(html)
      register("fake")
      expect(document.documentElement).toBe(html)
    })

    it("keeps the elements while the same factory is registered again", () => {
      const same = factory()
      cleanups.push(registerNodeFactory("fake", same))
      const html = document.documentElement
      cleanups.push(registerNodeFactory("fake", same))
      expect(document.documentElement).toBe(html)
    })
  })

  it("prefers the factory of a live root over the registered one", () => {
    register("fake")
    const made: string[] = []
    const renderer = {} as NativeRenderer
    cleanups.push(
      installElementSource(renderer, () => undefined, () => documentElementsOf(document as unknown as Document), {
        createElement: (type) => {
          made.push(type)
          return new Fake(type)
        },
        createTextNode: (data) => new FakeText(data) as unknown as Text,
        createDocumentFragment: () => {
          throw new Error("not used")
        },
      })
    )
    document.createElement("span")
    expect(made).toEqual(["span"])
  })

  it("is claimed through another copy of the module: ghia dev's runner and the global document each load one", async () => {
    register("fake")
    const made = preRenderDocumentElements(document as unknown as Document, true)
    vi.resetModules()
    const other = await import("../dom/pre-render-document.js")
    expect(other.claimPreRenderDocumentElements(document as unknown as Document, "fake")).toBe(made)
  })

  it("agrees on the document through another copy of the node module, which registered nothing itself", async () => {
    register("fake")
    const element = document.createElement("div")
    vi.resetModules()
    const other = await import("../dom/nodes.js")
    expect(other.runtimeDocument()).toBe(document)
    expect(other.ownerDocumentOf(element)).toBe(document)
    expect(other.makerDocumentOf(element)).toBe(document)
  })
})
