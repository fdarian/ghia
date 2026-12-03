import type { WindowEventListener } from "./event-target.js"

/** The value of an `on<type>` property: the handler, or `null` while there is none. */
export type EventHandlerProperty = ((this: object, event: Event) => unknown) | null

/** What an `on<type>` property holds: the handler it was set to and the one listener that calls it. */
export type HandlerSlot = { handler: EventHandlerProperty; listener: WindowEventListener | null }

type ListenerTarget = {
  addEventListener(type: string, listener: WindowEventListener): void
  removeEventListener(type: string, listener: WindowEventListener): void
}

export function newHandlerSlot(): HandlerSlot {
  return { handler: null, listener: null }
}

/**
 * Sets an `on<type>` property of `target`: one listener, added when a handler is set and none is, calls the current
 * handler as `receiver()`, and is removed when the handler is unset, as the HTML standard deactivates an event
 * handler. A value that is not a function unsets it.
 */
export function setEventHandler(
  slot: HandlerSlot,
  value: unknown,
  type: string,
  target: ListenerTarget,
  receiver: () => object
): void {
  slot.handler = typeof value === "function" ? (value as EventHandlerProperty) : null
  if (slot.handler === null) {
    if (slot.listener !== null) target.removeEventListener(type, slot.listener)
    slot.listener = null
    return
  }
  if (slot.listener !== null) return
  const listener: WindowEventListener = (event) => {
    slot.handler?.call(receiver(), event as unknown as Event)
  }
  slot.listener = listener
  target.addEventListener(type, listener)
}
