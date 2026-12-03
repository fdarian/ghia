/// Changes to a React root's tree made by code that is not React: `document.createElement`,
/// `appendChild`, `remove`, `textContent = ...`. They go through the same mirror
/// (`linkChild`/`unlinkChild`), native calls and `MutationObserver` records as React's own
/// placements, so a node React made and a node code made sit in one tree.

import {
  attributesWritten,
  DocumentFragment,
  bumpTreeVersion,
  crossRootError,
  documentOf,
  forwardsCustomProp,
  hasMutationObservers,
  queueCharacterDataMutation,
  recordAttributeChanges,
  runAll,
  serializeCustomProp,
} from "@ghia/native/host"
import type { Document, DomNodeFactory, StyleDesc, Text } from "@ghia/native/host"
import type { Container, ElementType, Instance, TextInstance } from "../types/host.js"
import { adopt, assertPlacement, attachHostMethods, markUnmounted, materialize, sendLiveStyle } from "./host-config.js"
import { bindSubtree, idIn, unbindSubtree } from "./container-binding.js"
import {
  boundContainer,
  createHostElement,
  createHostFragment,
  createHostText,
  isInTree,
  linkChild,
  liveContainerOf,
  preRenderDocumentOf,
  propOf,
  stateFor,
  unlinkChild,
  type HostFragment,
  type HostNode,
  type HostParent,
} from "./host-nodes.js"

/**
 * Nodes taken out of the tree by code, whose native element is released at the next flush
 * unless they are in the document again by then. Keyed by the window's `<html>`, which every
 * container of a window (a portal's included) shares.
 */
const detachedByWindow = new WeakMap<Instance, Set<HostNode>>()

function detachedOf(container: Container): Set<HostNode> {
  const existing = detachedByWindow.get(container.html)
  if (existing) return existing
  const created = new Set<HostNode>()
  detachedByWindow.set(container.html, created)
  return created
}

/** What makes the nodes of `document.createElement` for a root's window; before a root, the nodes are made with no window (`pre-render-document.ts`). */
export function createDomFactory(container: Container): DomNodeFactory {
  return {
    createElement: (type) => createDomElement(container, type),
    createTextNode: (data) => createDomText(container, data) as unknown as Text,
    createDocumentFragment: () => createDomFragment(container),
  }
}

export function createDomElement(container: Container | null, type: string): Instance {
  const instance = createHostElement(idIn(container), type as ElementType, {}, container)
  // Code reaches this node with no ref to hand its members out.
  attachHostMethods(instance)
  return instance
}

export function createDomFragment(container: Container | null): HostFragment {
  return createHostFragment(idIn(container), container)
}

export function createDomText(container: Container | null, data: string): TextInstance {
  return createHostText(idIn(container), data, container)
}

/**
 * A node that has no window yet fits any window: it belongs to the first one it is placed in. A parent in the
 * pre-render tree of a document is already that window's: it refuses a node, or a node under it, of another.
 */
export function assertSameWindow(parent: HostParent, child: HostNode): void {
  const parentContainer = liveContainerOf(parent)
  if (parentContainer === null) {
    const document = preRenderDocumentOf(parent)
    if (document !== null) assertInDocument(document, child)
    return
  }
  const childContainer = liveContainerOf(child)
  if (childContainer === null) return
  if (childContainer.nativeRenderer !== parentContainer.nativeRenderer) throw crossRootError()
}

function assertInDocument(document: Document, node: HostNode): void {
  const owner = liveContainerOf(node)
  if (owner !== null) {
    if (documentOf(owner.nativeRenderer) !== document) throw crossRootError()
    return
  }
  for (const child of stateFor(node).children) assertInDocument(document, child)
}

/**
 * Places `child` in `parent` before `before`, or last, as `insertBefore` does. A node that is in
 * the document is moved natively, not made again.
 */
export function insertDomNode(parent: HostParent, child: HostNode, before: HostNode | null): void {
  assertSameWindow(parent, child)
  const parentState = stateFor(parent)
  // A fragment takes anything: the placement is checked where its children end up.
  const element = parent instanceof DocumentFragment ? undefined : parent
  if (element !== undefined) assertPlacement(element, child)
  const parentContainer = liveContainerOf(parent)
  if (parentContainer !== null) bindSubtree(parentContainer, child)
  adopt(element, child)
  linkChild(parent, child, before ?? undefined)
  if (!parentState.mounted) {
    // The parent has no native element (code made it, or native released it), so what is moved
    // into it leaves native's tree too.
    retire(child)
    return
  }
  const container = boundContainer(parentState)
  materialize(child)
  detachedOf(container).delete(child)
  if (before === null) container.renderer.appendChild(parent.nativeId, child.nativeId)
  else container.renderer.insertBefore(parent.nativeId, child.nativeId, before.nativeId)
}

/**
 * Takes `child` out of `parent`. Native lets the element go, with what is in it, at the next
 * flush, unless the node is in the document again by then: code keeps what it removes.
 */
export function removeDomNode(parent: HostParent, child: HostNode): void {
  unlinkChild(child)
  adopt(undefined, child)
  retire(child)
}

function retire(node: HostNode): void {
  const state = stateFor(node)
  if (!state.mounted) return
  const container = boundContainer(state)
  detachedOf(container).add(node)
  // Native is told now: a layout read before the flush must not lay out what the DOM took out.
  container.renderer.detachChild(node.nativeId)
  container.renderer.requestFlush()
}

/**
 * Releases the native elements of the nodes code took out of the document and did not put back, each one even when another throws.
 * At the root's teardown the nodes go back to what a node no root mounted is as well, so a node code holds does not keep the closed window.
 */
export function releaseDetachedNodes(container: Container, tearingDown = false): void {
  const detached = detachedByWindow.get(container.html)
  if (detached === undefined || detached.size === 0) return
  const nodes = [...detached]
  detached.clear()
  runAll(nodes, (node) => {
    if (isInTree(node)) return
    try {
      releaseNative(node)
    } finally {
      if (tearingDown) unbindSubtree(node)
    }
  }, "Releasing detached nodes failed")
}

function releaseNative(node: HostNode): void {
  const state = stateFor(node)
  if (!state.mounted) return
  // If markUnmounted throws partway, the descendants it did not reach keep `mounted = true` while
  // their native element is destroyed: accepted, the alternative is leaking the native tree.
  try {
    markUnmounted(node)
  } finally {
    boundContainer(state).renderer.destroyElement(node.nativeId)
  }
}

export function setDomTextData(text: TextInstance, data: string): void {
  if (text.text === data) return
  const previous = text.text
  text.text = data
  queueCharacterDataMutation(text, previous)
  const state = stateFor(text)
  if (state.mounted) boundContainer(state).renderer.setText(text.nativeId, data)
}

/**
 * Code's write of the whole style of an element: it is the live style from now on, and native is
 * sent it as it is sent React's own style change.
 */
export function setDomStyle(instance: Instance, next: StyleDesc): void {
  const state = stateFor(instance)
  const apply = () => {
    state.codeStyle = next
  }
  if (hasMutationObservers()) recordAttributeChanges(instance, () => ["style"], apply)
  else {
    apply()
    bumpTreeVersion()
  }
  // A burst of writes (a drag writing the transform on every pointer move) is one `setStyle` for the next flush.
  // The element may have been released, or React may have sent this style, by the time the flush runs it.
  if (state.mounted) {
    boundContainer(state).renderer.deferWrite(instance, () => {
      if (state.mounted) sendLiveStyle(instance, state)
    })
  }
}

/** Code's write of one prop (`el.id = ...`): React's next render of the same prop overwrites it. */
export function setDomProp(instance: Instance, name: string, value: string | number | boolean | undefined): void {
  const state = stateFor(instance)
  const apply = () => {
    state.propOverrides ??= new Map()
    state.propOverrides.set(name, value)
  }
  if (hasMutationObservers()) recordAttributeChanges(instance, () => [name], apply)
  else {
    apply()
    bumpTreeVersion()
  }
  if (state.mounted && forwardsCustomProp(instance.elementType, name)) {
    boundContainer(state).renderer.setCustomProp(instance.nativeId, name, serializeCustomProp(name, value))
  }
  if (state.mounted) {
    // The attribute store natively reads is the one a framework prop writes, so a code write goes there too.
    for (const [attribute, text] of attributesWritten(instance.elementType, name, value, (prop) => propOf(instance, prop))) {
      boundContainer(state).renderer.setAttribute(instance.nativeId, attribute, text)
    }
  }
  // A write from code is applied before the call returns: `setAttribute` reads the element's state at once.
  if (state.mounted) boundContainer(state).renderer.flushMutations()
}

