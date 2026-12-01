import type { GpuixDocument } from "../events/window-target.js"
import { WINDOW_HANDLER_TYPES } from "../events/window-targets.js"
import type { Element } from "./nodes.js"

/** The window whose handler `element`'s property is, if it is a `<body>` or `<frameset>` of a document a window owns. */
function reflectedWindow(element: Element) {
  const reflects = element.localName === "body" || element.localName === "frameset"
  // Not `ownerDocumentOf`, which answers the first window's document for a node no window owns: a `<body>` of a parsed
  // document (`DOMParser`) belongs to an inert document with no window, and its handlers are its own.
  return reflects ? (element.ownerDocument as GpuixDocument | null)?.window : undefined
}

/**
 * Defines on `target` (an element prototype) the `on<type>` properties of the window's events, for the elements that
 * reflect them. The `<body>` and `<frameset>` elements' are the window's (HTML, "Window-reflecting body element event
 * handler set"): `document.body.onscroll = handler` sets `window.onscroll`, and reads it back (`null` while there is
 * none). An element that is not one of them has no such property: the first write makes it an own data property of that
 * element, and nothing else changes.
 */
export function defineWindowHandlerMembers(target: object): void {
  for (const type of WINDOW_HANDLER_TYPES) {
    const name = `on${type}`
    Object.defineProperty(target, name, {
      configurable: true,
      get(this: Element) {
        return reflectedWindow(this)?.handlerOf(type)
      },
      set(this: Element, value: unknown) {
        const window = reflectedWindow(this)
        if (window !== undefined) {
          window.setHandler(type, value)
          return
        }
        Object.defineProperty(this, name, { value, writable: true, enumerable: true, configurable: true })
      },
    })
  }
}
