import { registerNodeFactory, type Document, type PreRenderNodeFactory } from "@ghia/native/host"
import {
  createDocumentElements,
  createHostElement,
  createHostText,
  HostFragment,
  SOLID_ADAPTER,
  type HostDocumentElements,
  type HostElement,
} from "./host.js"

/**
 * What a document's `<html>` is in while its window has no root: the top of a tree nobody mounted,
 * whose `parentNode` is the document and which is connected to it. A root takes the `<html>` over
 * (`HostRoot.mountDocumentElements`), and the elements keep their identity and everything written into them.
 */
export class HostPreRenderRoot {
  readonly kind = "root" as const
  /** Made by `createDocumentElements`, which links them to this root before anything reads them. */
  html!: HostElement
  head!: HostElement
  body!: HostElement

  constructor(readonly document: Document) {}

  get childList(): HostElement["childList"] {
    return this.body.childList
  }
}

function createPreRenderDocumentElements(document: Document): HostDocumentElements {
  const root = new HostPreRenderRoot(document)
  const elements = createDocumentElements(root)
  root.html = elements.html
  root.head = elements.head
  root.body = elements.body
  return elements
}

/** What `document.createElement` makes nodes with, before a root mounts and after: the same nodes an app's JSX makes. */
export const solidNodeFactory: PreRenderNodeFactory = {
  createElement: createHostElement,
  createTextNode: createHostText,
  createDocumentFragment: () => new HostFragment(),
  createDocumentElements: createPreRenderDocumentElements,
}

registerNodeFactory(SOLID_ADAPTER, solidNodeFactory)
