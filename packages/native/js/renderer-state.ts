import type { EventPayload } from "../index.js"
import { reportUncaught, type DomDispatchResult } from "./events/dispatch.js"
import { createDragDispatcher } from "./events/drag.js"
import { focusElementById, placeCaretOnFocusIn } from "./focus.js"
import type { Element } from "./dom/nodes.js"
import { CLIPBOARD_COMMAND_EVENT, isClipboardCommand, runClipboardCommand } from "./editing/clipboard-commands.js"
import { EDIT_INPUT_EVENT, endCompositionOnBlur, runNativeEditInput } from "./editing/native-input.js"
import { EDIT_POINTER_EVENT, runEditingPointer } from "./editing/pointer-selection.js"
import { handlesEvent, normalizeEventType, runRootEvent } from "./events/keyboard-defaults.js"
import { popoversOfRendererGone } from "./dom/popover.js"
import { hasScrollCaptureHandler, noteHandlerChange, noteHandlersDropped, watchScrollCaptureHandlers } from "./dom/viewport-scroll.js"
import { elementOf, GpuixEventTarget, knownWindowOf, notifyWindowEventTypes, trackFocusedElement, windowOf } from "./events/window-target.js"
import type { GpuixWindow } from "./events/window-targets.js"
import { deliverObservation } from "./observers.js"
import type {
  ElementIdAllocator,
  EventHandlerMap,
  HostEventHandler,
  KeyEvent,
  NativeRenderer,
  WindowEventHandler,
  WindowKeyEventHandler,
} from "./host.js"
import { shapeScrollEvent } from "./scroll.js"
import { deliverWindowActivity, runAsIncumbent } from "./window-lifecycle.js"
import { deliverWebAnimationEvent, isWebAnimationEvent } from "./web-animations.js"

export interface RendererRootHandlers {
  eventHandlers?: EventHandlerMap
  onWindowKeyDown?: WindowKeyEventHandler
  onWindowKeyUp?: WindowKeyEventHandler
  onSelectionChange?: WindowEventHandler
  onAppearanceChange?: WindowEventHandler
  /** See `WindowKeyEventHandlers.tabNavigation`. Defaults to true. */
  tabNavigation?: boolean
  onEvent?: (event: EventPayload) => void
  /**
   * Wraps each dispatch, for a framework that must flush around it. Synchronous
   * events need their outcome before native continues, so it has to call
   * `dispatch` before it returns.
   */
  schedule?: (dispatch: () => void) => void
  /**
   * Called after each event's handlers ran and `schedule` returned, whether or not anything listened,
   * for a framework that settles state after an event (React DOM's `restoreControlledState`).
   */
  afterEvent?: (event: EventPayload) => void
}

export interface RendererRootBinding {
  readonly ids: ElementIdAllocator
  readonly eventHandlers: EventHandlerMap
  readonly windowKeyEventId: number
  readonly windowSelectionEventId: number
  readonly windowAppearanceEventId: number
  detach(): boolean
}

/** What a synchronous handler tells native about an event. */
export interface SyncDispatchResult {
  defaultPrevented: boolean
  propagationStopped: boolean
  /** Set for a `keydown` whose default JS carried out (an edit of an editing host): native must not also type the key. */
  handled?: boolean
  /** Set for a `dragover`: what the drop would do. Native tells the OS, for a drag of files. */
  dropEffect?: DomDispatchResult["dropEffect"]
}

/**
 * One open overlay: a dialog, menu, popover or tooltip. Only the top layer
 * closes on Escape. A layer is above its parent and above every layer that
 * opened before it.
 */
export interface DismissLayer {
  /** The layer this one is nested in, such as the Dialog around a Select. */
  readonly parent?: DismissLayer
  /** Escape reached the window and no handler prevented it. */
  onEscapeKeyDown(event: KeyEvent): void
  /**
   * Element to focus when the layer opens, or null to leave focus. Called
   * only when the layer lands on top, so the innermost of several layers that
   * open together takes focus.
   */
  initialFocus?(): number | null
  /**
   * Element to focus when the layer closes, or null to leave focus.
   * `previous` is the focus from before the layer opened. Not called when the
   * parent layer closed first, because the parent restores for both.
   */
  finalFocus?(previous: number | null): number | null
}

export interface PushLayerOptions {
  /**
   * The focused element from before this layer's elements were committed.
   * Read it before the commit: once committed, an `autoFocus` inside the
   * layer may already have taken focus.
   */
  previousFocus?: number | null
}

interface LayerEntry {
  layer: DismissLayer
  previous: number | null
}

function isAncestor(ancestor: DismissLayer, layer: DismissLayer): boolean {
  for (let current = layer.parent; current; current = current.parent) {
    if (current === ancestor) return true
  }
  return false
}

/**
 * Sends an error thrown while a synchronous handler ran to `report`, and tells
 * native the event was not handled. Errors a DOM handler throws never get this
 * far: the dispatch reports them itself and carries on.
 */
export function reportSyncErrors(
  dispatch: (event: EventPayload) => SyncDispatchResult,
  report: (error: unknown) => void
): (event: EventPayload) => SyncDispatchResult {
  return (event) => {
    try {
      return dispatch(event)
    } catch (error) {
      report(error)
      return { defaultPrevented: false, propagationStopped: false }
    }
  }
}

/** What a motion value hears from the renderer's per-frame sampling. */
export interface MotionValueSink {
  change(value: unknown): void
  animationStart(): void
  animationComplete(): void
}

export interface RendererState {
  readonly ids: ElementIdAllocator
  attach(handlers?: RendererRootHandlers): RendererRootBinding
  /**
   * Handles an event native queued. Returns whether anything was there to
   * handle it.
   */
  dispatch(event: EventPayload): boolean
  /**
   * Handles an event native is waiting on and returns what its handlers
   * decided. The handler for `setSyncEventHandler`. Everything `dispatch` does,
   * but now: native acts on the outcome as soon as this returns.
   */
  dispatchSync(event: EventPayload): SyncDispatchResult
  /**
   * Where an error thrown by an event handler goes: the renderer's `onError`.
   * Without one it is reported as uncaught, like a DOM listener's.
   */
  reportError(error: unknown): void
  setErrorHandler(onError: ((error: unknown) => void) | undefined): void
  current(): RendererRootBinding | undefined
  /** Open a layer. Call the returned function when it closes. */
  pushLayer(layer: DismissLayer, options?: PushLayerOptions): () => void
  /**
   * Listen for the window environment `matchMedia` reads changing: the OS
   * accessibility preferences, or the appearance. Independent of any mounted
   * root. The renderer sends `mediaChange` only while a listener exists.
   */
  subscribeMedia(listener: () => void): () => void
  /**
   * Receive the `motionValue*` events of one value. Independent of any mounted
   * root. A renderer holds one sink per value id.
   */
  subscribeMotionValue(id: number, sink: MotionValueSink): () => void
}

export type ActiveRoot = RendererRootBinding & {
  handlers: RendererRootHandlers
  /** Where an error a handler of this root throws goes. See `RendererState.reportError`. */
  reportError(error: unknown): void
  /** The element the adapter installed for an id with `installElementSource`. */
  elementById(id: number): object | undefined
  /** Listens at the window level for this root only: the `onKeyDown` / `onKeyUp` options. */
  scoped: GpuixEventTarget
  /** The window of the root: the top of the event path of every event of its tree. */
  window: GpuixWindow
  /** The window object its events have as `view`: only a window other than the first has one of its own. */
  view: object | undefined
}

/** What native sends in the frame steps of a window that was asked for `requestAnimationFrame`. */
const ANIMATION_FRAME_EVENT = "animationframe"

/** What native sends when the window becomes or stops being the key one, while `window` listens for `focus` or `blur`: `value` is `"true"` or `"false"`. */
const WINDOW_ACTIVE_EVENT = "windowActive"

const STATE_KEY = Symbol.for("@ghia/native/renderer-states")

/** Register an open overlay on this renderer's layer stack. */
export function pushDismissLayer(
  renderer: NativeRenderer,
  layer: DismissLayer,
  options?: PushLayerOptions
): () => void {
  return createRendererState(renderer).pushLayer(layer, options)
}

function allStates(): WeakMap<NativeRenderer, RendererState> {
  const existing = Reflect.get(globalThis, STATE_KEY) as
    | WeakMap<NativeRenderer, RendererState>
    | undefined
  if (existing) return existing
  const states = new WeakMap<NativeRenderer, RendererState>()
  Reflect.set(globalThis, STATE_KEY, states)
  return states
}

export function createRendererState(renderer: NativeRenderer): RendererState {
  const existing = allStates().get(renderer)
  if (existing) return existing

  const ids = { nextElementId: 0 }
  let generation = 0
  let active: ActiveRoot | undefined
  const layers: LayerEntry[] = []
  const dispatchDrag = createDragDispatcher(() => {
    if (!renderer.cancelDrag) throw new Error("This renderer does not support cancelDrag")
    renderer.cancelDrag()
  })

  const runEvent = (root: ActiveRoot, event: EventPayload): DomDispatchResult =>
    runRootEvent(root, event, {
      renderer,
      topLayer: () => layers.at(-1)?.layer,
      dispatchDrag,
    })

  let removeFrameSource: (() => void) | undefined
  let stopWatchingScrollCapture: (() => void) | undefined
  let onError: ((error: unknown) => void) | undefined
  const mediaListeners = new Set<() => void>()
  const motionValueSinks = new Map<number, MotionValueSink>()

  const settleAfter = (root: ActiveRoot, event: EventPayload) => {
    try {
      root.handlers.afterEvent?.(event)
    } catch (error) {
      state.reportError(error)
    }
  }

  /**
   * An edit the platform's text input made in an editing host. It runs as a handler does, so the
   * framework flushes what its `input` listeners changed, and it is no DOM event: nothing hears it.
   */
  const runNativeInput = (root: ActiveRoot, received: EventPayload) => {
    const host = root.elementById(received.elementId)
    // The host left the tree after native queued the edit: there is nowhere to put it.
    if (host === undefined) return
    let ran = false
    const run = () => {
      ran = true
      runNativeEditInput(received, host as Element, renderer)
    }
    if (root.handlers.schedule) root.handlers.schedule(run)
    else run()
    if (!ran) {
      throw new Error("The schedule handler did not run the edit before returning. Text from the input method needs its result now, so schedule must call it synchronously.")
    }
  }

  /**
   * Copy, cut, paste or select all that no text control took (`src/events/clipboard.rs`). It runs as a
   * handler does, and its answer is whether native has nothing left to do.
   */
  const runNativeClipboardCommand = (root: ActiveRoot, received: EventPayload): boolean => {
    if (!isClipboardCommand(received.value)) {
      throw new Error(`A clipboardcommand of ${String(received.value)} is not one this version knows`)
    }
    const command = received.value
    let handled: boolean | undefined
    const run = () => {
      handled = runClipboardCommand(command, renderer)
    }
    if (root.handlers.schedule) root.handlers.schedule(run)
    else run()
    if (handled === undefined) {
      throw new Error("The schedule handler did not run the clipboard command before returning. Its answer is needed now, so schedule must call it synchronously.")
    }
    return handled
  }

  /**
   * A press, drag or release of the primary button in an editing host. The selection it makes is the
   * state the next event of the same press reads, so it runs before this returns, like an edit.
   */
  const runNativePointer = (root: ActiveRoot, received: EventPayload) => {
    let ran = false
    const run = () => {
      ran = true
      runEditingPointer(received, root.elementById(received.elementId) as Element | undefined, renderer)
    }
    if (root.handlers.schedule) root.handlers.schedule(run)
    else run()
    if (!ran) {
      throw new Error("The schedule handler did not run the pointer event before returning. The selection of a press is read by the next event, so schedule must call it synchronously.")
    }
  }

  /** The callbacks run as a handler does, so the framework flushes what they changed before the frame builds. */
  const runFrameCallbacks = (event: EventPayload) => {
    if (event.timelineTime === undefined) {
      throw new Error("An animationframe event arrived without its timelineTime")
    }
    const time = event.timelineTime
    const run = () => windowOf(renderer).animationFrames.run(time, (error) => state.reportError(error))
    if (active?.handlers.schedule) active.handlers.schedule(run)
    else run()
  }

  const state: RendererState = {
    ids,
    attach(handlers = {}) {
      if (active) {
        throw new Error(
          "This renderer already drives a mounted GPUIX root. One renderer owns one window, one native root id, and one event map, so a second root would silently take both over. Unmount the first root first."
        )
      }
      generation += 1
      const eventHandlers = handlers.eventHandlers ?? new Map()
      const scoped = new GpuixEventTarget()
      if (handlers.onWindowKeyDown) {
        const onKeyDown = handlers.onWindowKeyDown
        scoped.addEventListener("keydown", (event) => onKeyDown(event as KeyEvent, renderer))
      }
      if (handlers.onWindowKeyUp) {
        const onKeyUp = handlers.onWindowKeyUp
        scoped.addEventListener("keyup", (event) => onKeyUp(event as KeyEvent, renderer))
      }
      const binding: ActiveRoot = {
        ids,
        handlers,
        eventHandlers,
        reportError: (error) => state.reportError(error),
        elementById: (id) => elementOf(renderer, id),
        scoped,
        window: windowOf(renderer),
        get view() {
          const view = this.window.view
          return view === globalThis ? undefined : view
        },
        windowKeyEventId: generation,
        windowSelectionEventId: generation,
        windowAppearanceEventId: generation,
        detach() {
          if (active !== binding) return false
          active = undefined
          popoversOfRendererGone(renderer)
          removeFrameSource?.()
          removeFrameSource = undefined
          stopWatchingScrollCapture?.()
          stopWatchingScrollCapture = undefined
          binding.window.elementScrollCapture = () => false
          binding.window.attached = false
          binding.window.syncResize()
          return true
        },
      }
      active = binding
      binding.window.attached = true
      binding.window.syncResize()
      removeFrameSource = binding.window.animationFrames.attach(renderer)
      binding.window.elementScrollCapture = () => hasScrollCaptureHandler(eventHandlers)
      stopWatchingScrollCapture = watchScrollCaptureHandlers(eventHandlers, notifyWindowEventTypes)
      return binding
    },
    dispatch(received) {
      if (received.eventType === ANIMATION_FRAME_EVENT) {
        // Not a DOM event: no app listener, `on*` prop or `onEvent` hears it.
        runFrameCallbacks(received)
        return false
      }
      if (received.eventType === "mediaChange") {
        for (const listener of [...mediaListeners]) listener()
        return mediaListeners.size > 0
      }
      if (received.eventType === WINDOW_ACTIVE_EVENT) {
        const run = () => deliverWindowActivity(windowOf(renderer), received.value === "true")
        if (active?.handlers.schedule) active.handlers.schedule(run)
        else run()
        return false
      }
      if (received.eventType.startsWith("motionValue")) {
        const sink = motionValueSinks.get(received.elementId)
        if (!sink) return false
        switch (received.eventType) {
          case "motionValueChange":
            if (received.value === undefined) {
              throw new Error("A motionValueChange event arrived without its value")
            }
            sink.change(JSON.parse(received.value))
            return true
          case "motionValueAnimationStart":
            sink.animationStart()
            return true
          case "motionValueAnimationComplete":
            sink.animationComplete()
            return true
        }
      }
      if (isWebAnimationEvent(received.eventType)) {
        // Not a DOM event: no app listener, `on*` prop or `onEvent` hears it.
        deliverWebAnimationEvent(renderer, received)
        return false
      }
      const root = active
      if (!root) return false
      if (received.eventType === EDIT_INPUT_EVENT) {
        runNativeInput(root, received)
        return true
      }
      if (received.eventType === EDIT_POINTER_EVENT) {
        runNativePointer(root, received)
        return true
      }
      if (received.eventType === CLIPBOARD_COMMAND_EVENT) {
        runNativeClipboardCommand(root, received)
        return true
      }
      if (received.eventType === "focusin") {
        const focused = elementOf(renderer, received.elementId)
        trackFocusedElement(renderer, "focusin", focused)
        placeCaretOnFocusIn(focused)
      } else if (received.eventType === "focusout") {
        trackFocusedElement(renderer, "focusout", elementOf(renderer, received.elementId))
      } else if (received.eventType === "blur") {
        endCompositionOnBlur(elementOf(renderer, received.elementId))
      }
      const event = shapeScrollEvent(normalizeEventType(received))
      if (deliverObservation(renderer, event)) return true
      if (!handlesEvent(root, event)) {
        settleAfter(root, event)
        return false
      }
      const run = () => {
        runEvent(root, event)
        root.handlers.onEvent?.(received)
      }
      if (root.handlers.schedule) root.handlers.schedule(run)
      else run()
      settleAfter(root, event)
      return true
    },
    dispatchSync(received) {
      if (received.eventType === ANIMATION_FRAME_EVENT) {
        runFrameCallbacks(received)
        return { defaultPrevented: false, propagationStopped: false }
      }
      const root = active
      if (received.eventType === EDIT_INPUT_EVENT) {
        if (root) runNativeInput(root, received)
        return { defaultPrevented: false, propagationStopped: false }
      }
      if (received.eventType === EDIT_POINTER_EVENT) {
        if (root) runNativePointer(root, received)
        return { defaultPrevented: false, propagationStopped: false }
      }
      if (received.eventType === CLIPBOARD_COMMAND_EVENT) {
        const handled = root ? runNativeClipboardCommand(root, received) : false
        return { defaultPrevented: false, propagationStopped: false, handled }
      }
      if (received.eventType === "focusin") {
        const focused = elementOf(renderer, received.elementId)
        trackFocusedElement(renderer, "focusin", focused)
        placeCaretOnFocusIn(focused)
      } else if (received.eventType === "focusout") {
        trackFocusedElement(renderer, "focusout", elementOf(renderer, received.elementId))
      } else if (received.eventType === "blur") {
        endCompositionOnBlur(elementOf(renderer, received.elementId))
      }
      const event = shapeScrollEvent(normalizeEventType(received))
      if (!root || !handlesEvent(root, event)) {
        if (root) settleAfter(root, event)
        // Nobody can accept a drop here, and native would otherwise leave the OS its default.
        return event.eventType === "dragover"
          ? { defaultPrevented: false, propagationStopped: false, dropEffect: "none" }
          : { defaultPrevented: false, propagationStopped: false }
      }
      let result: SyncDispatchResult | undefined
      const run = () => {
        result = runEvent(root, event)
        root.handlers.onEvent?.(received)
      }
      // `attach` runs inside the frame, where no renderer call can be made (see `<nativeview>`): a
      // framework flush there would call one. A state write in `onAttach` is a later batch.
      if (root.handlers.schedule && received.eventType !== "attach") root.handlers.schedule(run)
      else run()
      if (!result) {
        throw new Error(
          "The schedule handler did not run the dispatch before returning. A synchronous event needs its outcome now, so schedule must call it synchronously."
        )
      }
      settleAfter(root, event)
      return result
    },
    reportError: (error) => (onError ?? reportUncaught)(error),
    setErrorHandler(handler) {
      onError = handler
    },
    current: () => active,
    subscribeMedia(listener) {
      mediaListeners.add(listener)
      if (mediaListeners.size === 1) {
        try {
          renderer.setWindowMediaChange?.(true)
        } catch (error) {
          mediaListeners.delete(listener)
          throw error
        }
      }
      return () => {
        if (!mediaListeners.delete(listener)) return
        if (mediaListeners.size === 0) renderer.setWindowMediaChange?.(false)
      }
    },
    subscribeMotionValue(id, sink) {
      if (motionValueSinks.has(id)) {
        throw new Error(`Motion value ${id} already has a sink on this renderer`)
      }
      motionValueSinks.set(id, sink)
      return () => {
        if (motionValueSinks.get(id) === sink) motionValueSinks.delete(id)
      }
    },
    pushLayer(layer, options = {}) {
      const entry: LayerEntry = {
        layer,
        previous: options.previousFocus ?? renderer.getFocusedElementId?.() ?? null,
      }
      // A framework can open a nested layer before its parent in one commit
      // (React runs child effects first), so nesting decides, not call order.
      const firstChild = layers.findIndex((open) => isAncestor(layer, open.layer))
      if (firstChild < 0) {
        layers.push(entry)
        const target = layer.initialFocus?.() ?? null
        if (target !== null) focusElementById(renderer, target)
      } else {
        layers.splice(firstChild, 0, entry)
        // The children opened in the same commit and captured the same
        // pre-open focus. Closing one alone must return into this layer.
        const inside = layer.initialFocus?.() ?? null
        for (const child of layers.slice(firstChild + 1)) {
          if (isAncestor(layer, child.layer) && child.previous === entry.previous) {
            child.previous = inside
          }
        }
      }
      return () => {
        const index = layers.indexOf(entry)
        if (index < 0) return
        layers.splice(index, 1)
        // A parent that closed first already restored focus for its subtree.
        if (layer.parent && !layers.some((open) => open.layer === layer.parent)) return
        const target = layer.finalFocus?.(entry.previous) ?? null
        if (target !== null) focusElementById(renderer, target)
      }
    },
  }
  // The handlers of an event run as the window it happened in: `postMessage` names it as the sender.
  const dispatchEvent = state.dispatch
  const dispatchSyncEvent = state.dispatchSync
  state.dispatch = (received) => {
    const window = knownWindowOf(renderer)
    return window === undefined ? dispatchEvent(received) : runAsIncumbent(window, () => dispatchEvent(received))
  }
  state.dispatchSync = (received) => {
    const window = knownWindowOf(renderer)
    return window === undefined ? dispatchSyncEvent(received) : runAsIncumbent(window, () => dispatchSyncEvent(received))
  }
  allStates().set(renderer, state)
  return state
}

export function registerEventHandler(
  eventHandlers: EventHandlerMap,
  elementId: number,
  eventType: string,
  handler: HostEventHandler
): void {
  const handlers = eventHandlers.get(elementId) ?? new Map()
  handlers.set(eventType, handler)
  eventHandlers.set(elementId, handlers)
  noteHandlerChange(eventHandlers, elementId, eventType, true)
}

export function unregisterEventHandler(
  eventHandlers: EventHandlerMap,
  elementId: number,
  eventType: string
): void {
  const handlers = eventHandlers.get(elementId)
  if (!handlers) return
  handlers.delete(eventType)
  if (handlers.size === 0) eventHandlers.delete(elementId)
  noteHandlerChange(eventHandlers, elementId, eventType, false)
}

export function unregisterEventHandlers(
  eventHandlers: EventHandlerMap,
  elementId: number
): void {
  noteHandlersDropped(eventHandlers, elementId)
  eventHandlers.delete(elementId)
}

/** Anything a framework hands out for a mounted host element. */
export interface FocusableNode {
  readonly nativeId: number
}

/**
 * Where an overlay moves focus when it opens or closes, like Base UI's
 * `initialFocus` / `finalFocus`:
 *
 * - `true` or unset: the overlay's default target
 * - `false`: focus does not move
 * - an element or a ref to one: that element
 * - a function: returns one of the above; `null` means the default
 */
type FocusTargetValue<Node extends FocusableNode> =
  | boolean
  | Node
  | { readonly current: Node | null }

export type FocusTarget<Node extends FocusableNode = FocusableNode> =
  | FocusTargetValue<Node>
  | (() => FocusTargetValue<Node> | null | undefined)

/** Resolve a `FocusTarget` to an element id, or null when focus must stay. */
export function resolveFocusTarget<Node extends FocusableNode>(
  target: FocusTarget<Node> | undefined,
  fallback: () => number | null
): number | null {
  const value = typeof target === "function" ? target() : target
  if (value === undefined && typeof target === "function") return null
  if (value === undefined || value === null || value === true) return fallback()
  if (value === false) return null
  if ("current" in value) return value.current?.nativeId ?? fallback()
  return value.nativeId
}
