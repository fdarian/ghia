import type { GpuixDocument } from "../events/window-target.js"
import { WINDOW_HANDLER_TYPES, type WindowHandlerType } from "../events/window-targets.js"
import { ownerDocumentOf, type Element } from "./nodes.js"

/**
 * What the other elements hold under these names. They have no handler property of their own yet, so the value is only kept,
 * as a plain property would.
 */
const kept = new WeakMap<object, Map<WindowHandlerType, unknown>>()

/** The window whose handler `element`'s property is, if it is a `<body>`: `onscroll`, `onresize`, `onfocus` and the rest of HTML's window-reflecting set. */
function reflectedWindow(element: Element) {
  return element.localName === "body" ? (ownerDocumentOf(element) as GpuixDocument).window : undefined
}

/**
 * Defines on `target` (an element prototype) the `on<type>` properties of the window's events. The `<body>` element's
 * are the window's (HTML, "Window-reflecting body element event handler set"): `document.body.onscroll = handler` sets
 * `window.onscroll`, and reads it back.
 */
export function defineWindowHandlerMembers(target: object): void {
  for (const type of WINDOW_HANDLER_TYPES) {
    Object.defineProperty(target, `on${type}`, {
      configurable: true,
      get(this: Element) {
        const window = reflectedWindow(this)
        return window === undefined ? kept.get(this)?.get(type) : window.handlerOf(type)
      },
      set(this: Element, value: unknown) {
        const window = reflectedWindow(this)
        if (window !== undefined) {
          window.setHandler(type, value)
          return
        }
        const own = kept.get(this) ?? new Map<WindowHandlerType, unknown>()
        kept.set(this, own)
        own.set(type, value)
      },
    })
  }
}
