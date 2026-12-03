import { registerNodeFactory } from "@ghia/native/host"
import type { PreRenderNodeFactory, Text } from "@ghia/native/host"
import { createDocumentElements } from "./container-binding.js"
import { createDomElement, createDomFragment, createDomText } from "./dom-mutation.js"

/** The name React registers its node factory under, and the name its pre-render document elements are taken by. */
export const REACT_ADAPTER = "react"

/**
 * What `document.createElement` makes nodes with before a root mounts: the nodes JSX makes, with no
 * window until a root mounts them. The document's `<html>` is the top of a tree nobody mounted
 * whose `parentNode` is the document and which is connected to it; a root takes `<html>`, `<head>`
 * and `<body>` over (`installDocumentElements`), and they keep their identity and everything written into them.
 */
export const reactNodeFactory: PreRenderNodeFactory = {
  createElement: (type) => createDomElement(null, type),
  createTextNode: (data) => createDomText(null, data) as unknown as Text,
  createDocumentFragment: () => createDomFragment(null),
  createDocumentElements,
}

registerNodeFactory(REACT_ADAPTER, reactNodeFactory)
