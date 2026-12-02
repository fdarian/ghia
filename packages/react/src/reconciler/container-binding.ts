/// Nodes the document made before any root exists have no window and no native id. A node gets
/// both when it is placed under a node of a window, or when a root mounts it as its `<html>`.

import { crossRootError, ROOT_ELEMENT_TYPES } from "@ghia/native/host"
import type { Document } from "@ghia/native/host"
import type { Container, Instance } from "../types/host.js"
import { nextId } from "./host-config.js"
import {
  containerOf,
  createHostElement,
  linkChild,
  stateFor,
  UNBOUND_NATIVE_ID,
  type HostFragment,
  type HostNode,
} from "./host-nodes.js"

/** The id a node made in `container` has: none yet when it was made before any root. */
export function idIn(container: Container | null): number {
  return container === null ? UNBOUND_NATIVE_ID : nextId(container)
}

/**
 * Makes `node` and what is under it that has no window yet belong to `container`, each with an id
 * of its own. Throws, before anything changes, if a node under it belongs to another window.
 */
export function bindSubtree(container: Container, node: HostNode | HostFragment): void {
  // A node of a window holds only nodes of that window: placing a node in one binds it.
  if (containerOf(node) !== null) return
  assertBindable(container, node)
  assign(container, node)
}

function assertBindable(container: Container, node: HostNode | HostFragment): void {
  const owner = containerOf(node)
  if (owner !== null) {
    if (owner.nativeRenderer !== container.nativeRenderer) throw crossRootError()
    return
  }
  for (const child of stateFor(node).children) assertBindable(container, child)
}

function assign(container: Container, node: HostNode | HostFragment): void {
  const state = stateFor(node)
  state.container = container
  state.preRenderDocument = null
  node.nativeId = nextId(container)
  for (const child of state.children) {
    if (containerOf(child) === null) assign(container, child)
    if ("elementType" in node && "elementType" in child) child.parentId = node.nativeId
  }
}

/**
 * An `<html>` holding a `<head>` and a `<body>`, made by no root: the document's, when `document`
 * is given, in which they are connected, else the ones a root makes for itself.
 */
export function createDocumentElements(document: Document | null): { html: Instance; head: Instance; body: Instance } {
  const html = createHostElement(UNBOUND_NATIVE_ID, ROOT_ELEMENT_TYPES.html, {}, null)
  const head = createHostElement(UNBOUND_NATIVE_ID, ROOT_ELEMENT_TYPES.head, {}, null)
  const body = createHostElement(UNBOUND_NATIVE_ID, ROOT_ELEMENT_TYPES.body, {}, null)
  stateFor(html).preRenderDocument = document
  linkChild(html, head)
  linkChild(html, body)
  return { html, head, body }
}
