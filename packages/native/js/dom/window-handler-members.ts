import type { GpuixDocument } from "../events/window-target.js"
import { WINDOW_HANDLER_TYPES } from "../events/window-targets.js"
import type { Element } from "./nodes.js"

/** The window whose handler `element`'s property is. Only a `<body>` or `<frameset>` has the property. */
function reflectedWindow(element: Element) {
  // Not `ownerDocumentOf`, which answers the first window's document for a node no window owns: a `<body>` of a parsed
  // document (`DOMParser`) belongs to an inert document with no window, and its handlers are its own.
  return (element.ownerDocument as GpuixDocument | null)?.window
}

/**
 * Defines on `element` the `on<type>` properties of the window's events, if it is a `<body>` or `<frameset>` (HTML,
 * "Window-reflecting body element event handler set"): `document.body.onscroll = handler` sets `window.onscroll`, and
 * reads it back (`null` while there is none). The properties are own ones of those elements, not of the prototype every
 * element shares, so any other element has no `onscroll` at all: `"onscroll" in div` is false and a write makes a plain
 * own property. Called by an element's constructor with its tag.
 */
export function defineWindowHandlerMembers(element: object, tag: string): void {
  if (tag !== "body" && tag !== "frameset") return
  for (const type of WINDOW_HANDLER_TYPES) {
    Object.defineProperty(element, `on${type}`, {
      configurable: true,
      get(this: Element) {
        const window = reflectedWindow(this)
        // A document with no browsing context (a `DOMParser` one) answers null until a write makes an own property.
        return window === undefined ? null : window.handlerOf(type)
      },
      set(this: Element, value: unknown) {
        const window = reflectedWindow(this)
        if (window === undefined) {
          Object.defineProperty(this, `on${type}`, { value, writable: true, enumerable: true, configurable: true })
          return
        }
        window.setHandler(type, value)
      },
    })
  }
}
