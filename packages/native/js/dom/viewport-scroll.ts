/**
 * The scroll of the document, which is the scroll of its scrolling element `<html>` (CSSOM View): the members
 * of `window` that move and read it, and the `scroll` event of the viewport, which the DOM fires at the
 * document and not at `<html>`.
 */
import type { EventPayload } from "../../index.js"
import type { EventHandlerMap } from "../host.js"
import { dispatchAtDocument } from "../events/window-target.js"
import type { GpuixWindow, WindowViewport } from "../events/window-targets.js"
import type { ActiveRoot } from "../renderer-state.js"
import type { ScrollableElement, ScrollToOptions } from "../scroll.js"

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

/** The key of a capture-phase handler of `scroll` in the handler map, see `captureHandlerKey`. */
const SCROLL_CAPTURE = "scrollCapture"

type CaptureHandlers = {
  readonly elements: Set<number>
  readonly watchers: Set<() => void>
}

/** The elements of each handler map (one per root) that have a capture-phase `scroll` handler. */
const captureHandlers = new WeakMap<EventHandlerMap, CaptureHandlers>()

function captureHandlersOf(eventHandlers: EventHandlerMap): CaptureHandlers {
  let found = captureHandlers.get(eventHandlers)
  if (found === undefined) {
    found = { elements: new Set(), watchers: new Set() }
    captureHandlers.set(eventHandlers, found)
  }
  return found
}

/**
 * The handler map gained or lost the handler under `key` of an element. A capture-phase `scroll`
 * listener anywhere in the window makes every scroller report, so the watchers of the map are told
 * when the first one appears and when the last goes.
 */
export function noteHandlerChange(eventHandlers: EventHandlerMap, elementId: number, key: string, present: boolean): void {
  if (key !== SCROLL_CAPTURE) return
  const tracked = captureHandlersOf(eventHandlers)
  const had = tracked.elements.size > 0
  if (present) tracked.elements.add(elementId)
  else tracked.elements.delete(elementId)
  if (had !== tracked.elements.size > 0) for (const watcher of [...tracked.watchers]) watcher()
}

/** `elementId` is gone from the handler map with all its handlers. */
export function noteHandlersDropped(eventHandlers: EventHandlerMap, elementId: number): void {
  if (eventHandlers.get(elementId)?.has(SCROLL_CAPTURE)) noteHandlerChange(eventHandlers, elementId, SCROLL_CAPTURE, false)
}

/** Whether an element of the map has a capture-phase `scroll` handler. */
export function hasScrollCaptureHandler(eventHandlers: EventHandlerMap): boolean {
  const tracked = captureHandlers.get(eventHandlers)
  return tracked !== undefined && tracked.elements.size > 0
}

/** Calls `onChange` when `hasScrollCaptureHandler` of the map changes. Returns how to stop. */
export function watchScrollCaptureHandlers(eventHandlers: EventHandlerMap, onChange: () => void): () => void {
  const watchers = captureHandlersOf(eventHandlers).watchers
  watchers.add(onChange)
  return () => {
    watchers.delete(onChange)
  }
}
