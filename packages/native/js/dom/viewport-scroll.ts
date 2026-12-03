/**
 * The scroll of the document, which is the scroll of its scrolling element `<html>` (CSSOM View): the members
 * of `window` that move and read it, and the `scroll` event of the viewport, which the DOM fires at the
 * document and not at `<html>`.
 */
import type { EventPayload } from "../../index.js"
import { dispatchAtDocument } from "../events/window-target.js"
import type { GpuixWindow, WindowViewport } from "../events/window-targets.js"
import type { ActiveRoot } from "../renderer-state.js"
import { SCROLL_OFFSET, type ScrollableElement, type ScrollToOptions } from "../scroll.js"

/** The scrolling element of the window's document, which is `<html>`. */
function scroller(window: GpuixWindow): ScrollableElement {
  return window.document.scrollingElement as unknown as ScrollableElement
}

/** `scrollTo(x, y)` and `scrollTo({ left, top, behavior })` are the element's, which reads either. */
function scrollWith(
  write: (x: number, y: number) => void,
  writeOptions: (options: ScrollToOptions | undefined) => void,
  xOrOptions: number | ScrollToOptions | undefined,
  y: number | undefined
): void {
  if (typeof xOrOptions === "number") write(xOrOptions, y as number)
  else writeOptions(xOrOptions)
}

export const viewport: WindowViewport = {
  scrollTo(window, xOrOptions, y) {
    const html = scroller(window)
    scrollWith((x, top) => html.scrollTo(x, top), (options) => html.scrollTo(options), xOrOptions, y)
  },
  scrollBy(window, xOrOptions, y) {
    const html = scroller(window)
    scrollWith((x, top) => html.scrollBy(x, top), (options) => html.scrollBy(options), xOrOptions, y)
  },
  scrollX: (window) => scroller(window).scrollLeft,
  scrollY: (window) => scroller(window).scrollTop,
  scrollOffset: (window) => scroller(window)[SCROLL_OFFSET](),
}

/**
 * Whether `event` is the scroll of the document: the one of the window's `<html>`. It is not
 * `<html>`'s event: no listener of `<html>` hears it, `document` does, and its window after it.
 */
export function isViewportScroll(root: ActiveRoot, event: EventPayload): boolean {
  if (event.eventType !== "scroll") return false
  const target = root.elementById(event.elementId)
  return target !== undefined && target === root.window.document.scrollingElement
}

/** Delivers the scroll of the document: `document` is the target and the event bubbles to the window. */
export function dispatchViewportScroll(root: ActiveRoot, event: EventPayload): void {
  dispatchAtDocument(root, { ...event, elementId: 0, path: undefined }, root.window)
}
