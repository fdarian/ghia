/**
 * The document before its window has a root. An adapter that registers a node factory at import
 * (`registerNodeFactory`) lets `document.createElement` work before the first `render()`, and
 * makes the document's `<html>`, `<head>` and `<body>` of its own nodes, in no window: the nodes
 * everything written before `render()` goes into. When the window's first root mounts, the adapter
 * takes those elements (`takePreRenderDocumentElements`) and mounts them, so a reference held
 * before `render()` is the mounted element. With no adapter loaded the document falls back to the
 * JS-only stand-ins (`stand-in-document.ts`).
 */

import type { DocumentElements, DomNodeFactory } from "../events/window-target.js"
import { adoptSubtree, type Document, type Node } from "./nodes.js"

/** What an adapter registers: the nodes of `document.createElement`, and the elements the document has while no root of its window is mounted. */
export type PreRenderNodeFactory = DomNodeFactory & {
  /**
   * An `<html>` holding a `<head>` and a `<body>`, never mounted, whose `parentNode` is `document` and
   * which are connected to it, as a mounted root's are. Called once per document and per time it has no root.
   */
  createDocumentElements(document: Document): DocumentElements
}

/**
 * Kept on `globalThis`, like the element sources: an adapter evaluated again (`bun --hot`, two
 * copies of the package) registers under its name once.
 */
const FACTORIES_KEY = Symbol.for("@ghia/native/node-factories")
const factories: Map<string, PreRenderNodeFactory> = (() => {
  const existing = Reflect.get(globalThis, FACTORIES_KEY) as Map<string, PreRenderNodeFactory> | undefined
  if (existing) return existing
  const created = new Map<string, PreRenderNodeFactory>()
  Reflect.set(globalThis, FACTORIES_KEY, created)
  return created
})()

/**
 * `factory` is the one that made the elements: after an adapter is evaluated again (`ghia dev`'s full reload, `bun --hot`)
 * and registers a new factory under its name, elements nobody claimed are the old copy's and are dropped.
 */
type PreRender = {
  adapter: string
  factory: PreRenderNodeFactory
  elements: DocumentElements
  /** A root took them to mount. They are still unbound until the adapter says it started to bind them. */
  claimed: boolean
  /** The adapter started to bind them to its root, so a root that fails afterwards cannot hand them to the next one. */
  bound: boolean
}

/**
 * By document: made on the first read while the document has no root, and kept until the adapter's root mounts them.
 * Kept on `globalThis` like the factories: `ghia dev` runs the app's copy of this module (inlined by Vite's module runner)
 * beside the one that installed the global `document` for the injected scripts, and a script that writes to the head
 * before `render()` reads the one and the root takes from the other.
 */
const MADE_KEY = Symbol.for("@ghia/native/pre-render-elements")
const made: WeakMap<object, PreRender> = (() => {
  const existing = Reflect.get(globalThis, MADE_KEY) as WeakMap<object, PreRender> | undefined
  if (existing) return existing
  const created = new WeakMap<object, PreRender>()
  Reflect.set(globalThis, MADE_KEY, created)
  return created
})()

/**
 * Registers the way an adapter (`"solid"`, `"react"`) makes nodes while no root is mounted. An app
 * loads one adapter; the function returns the unregistration, for a test.
 */
export function registerNodeFactory(name: string, factory: PreRenderNodeFactory): () => void {
  // Elements the replaced factory made and no root claimed are dropped by `liveRecord` on the next read of their document.
  factories.set(name, factory)
  return () => {
    if (factories.get(name) === factory) factories.delete(name)
  }
}

/** The factory `document.createElement` uses with no root mounted: the one adapter that registered. */
export function registeredNodeFactory(method: string): DomNodeFactory {
  const entries = [...factories]
  const names = entries.map((entry) => entry[0])
  if (entries.length === 0) {
    throw new Error(`document.${method} needs a mounted Ghia root. Call it after render().`)
  }
  if (entries.length > 1) {
    throw new Error(
      `document.${method} cannot tell which adapter makes the node: ${names.join(", ")} are all loaded. An app loads one adapter.`
    )
  }
  return entries[0][1]
}

/**
 * The elements `document` answers with while it has no root: those an adapter made, or `undefined`
 * when none is registered (or several are) and, unless `mayMake`, when none was made yet.
 */
export function preRenderDocumentElements(document: Document, mayMake: boolean): DocumentElements | undefined {
  const known = liveRecord(document)
  if (known !== undefined) return known.elements
  if (!mayMake || factories.size !== 1) return undefined
  const [adapter, factory] = [...factories][0]
  const elements = factory.createDocumentElements(document)
  adoptSubtree(elements.html as Node, document)
  made.set(document, { adapter, factory, elements, claimed: false, bound: false })
  return elements
}

/** The record of `document`, unless it is unclaimed elements of a factory that is not the registered one any more: those are dropped. */
function liveRecord(document: Document): PreRender | undefined {
  const known = made.get(document)
  if (known === undefined) return undefined
  if (!known.claimed && factories.get(known.adapter) !== known.factory) {
    made.delete(document)
    return undefined
  }
  return known
}

/**
 * The elements `document` has while it has no root, if `adapter` made them, for the root that mounts them.
 * The document keeps answering with them until `releasePreRenderDocumentElements`, but they are the
 * claiming root's now: if it fails before it is installed, `releaseClaimedPreRenderDocumentElements` drops them.
 */
export function claimPreRenderDocumentElements(document: Document, adapter: string): DocumentElements | undefined {
  const known = liveRecord(document)
  if (known === undefined || known.adapter !== adapter) return undefined
  known.claimed = true
  return known.elements
}

/** The adapter is about to bind the claimed elements to its root, which changes them: from now on they cannot go to another root. */
export function bindClaimedPreRenderDocumentElements(document: Document): void {
  const known = made.get(document)
  if (known?.claimed) known.bound = true
}

/**
 * The root that claimed the document's elements is gone without being installed. If the adapter bound them to
 * it they are its own and the document makes new ones; else nothing changed them, and the next root takes them.
 */
export function releaseClaimedPreRenderDocumentElements(document: Document): void {
  const known = made.get(document)
  if (known?.claimed !== true) return
  if (known.bound) made.delete(document)
  else known.claimed = false
}

/** A root of the document's window is mounted: the next time it has none, it makes new ones. */
export function releasePreRenderDocumentElements(document: Document): void {
  made.delete(document)
}
