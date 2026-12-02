/// Host config for React's reconciler — mutation-based protocol.
///
/// Each reconciler callback (createInstance, appendChild, commitUpdate, etc.)
/// makes a direct napi call to the Rust retained tree. No JSON serialization
/// of the full element tree. Only changed elements cross the FFI boundary.

import { createContext } from "react"
import { DefaultEventPriority } from "react-reconciler/constants.js"
import type { HostEventHandler, StyleDesc } from "@ghia/native/host"
import {
  applyStyleChange,
  assertSvgPlacement,
  createWebviewMethods,
  eventTypesWithOverrides,
  isReservedProp,
  sameMutationValue,
  serializeCustomProp,
  applyWrittenInputState,
  attributesOfProps,
  assignSelectionMember,
  bumpTreeVersion,
  forwardsCustomProp,
  hasLiveRanges,
  hasMutationObservers,
  liveRangesReplaceData,
  queueCharacterDataMutation,
  readTextControlSelection,
  recordAttributeChanges,
  requestFormSubmit,
  selectTextControl,
  setTextControlSelectionRange,
  splitMotionStyle,
  syncNativeviewListeners,
  throwThenAlways,
  UnmountedTextSelection,
  bindPreRenderDocumentElements,
  takePreRenderDocumentElements,
  writePopoverAttribute,
  writtenInputValue,
} from "@ghia/native/host"

const NoEventPriority = 0

/**
 * React DOM listens to `focusin` and `focusout` for `onFocus` and `onBlur`, so
 * they bubble, and so do their `…Capture` twins. React has no `onFocusIn` or `onFocusOut`. `onInput` and `onChange`
 * depend on the element: see `fieldHandlers`.
 */
const EVENT_TYPE_BY_PROP = eventTypesWithOverrides({
  onFocus: "focusin",
  onBlur: "focusout",
  onFocusIn: null,
  onFocusOut: null,
  onFocusCapture: "focusinCapture",
  onBlurCapture: "focusoutCapture",
  onFocusInCapture: null,
  onFocusOutCapture: null,
  onInput: null,
  onChange: null,
  // A `<nativeview>`'s handlers take the pointer and nothing, not an event: see `syncNativeviewListeners`.
  onAttach: null,
  onDetach: null,
})
import { diffAttributes, diffCustomProps } from "./custom-props.js"
import { fieldHandlers } from "./field-events.js"
import type {
  Container,
  ElementType,
  FormInstance,
  HostContext,
  ImgInstance,
  Instance,
  MutationRenderer,
  Props,
  PublicInstance,
  TextControlInstance,
  TextInstance,
  WebviewInstance,
} from "../types/host.js"
import { syncMotionBindings } from "./motion-bindings.js"
import { listenersOf, unregisterEventHandlers } from "./event-registry.js"
import { bindSubtree, createDocumentElements, unbindSubtree } from "./container-binding.js"
import { insertDomNode } from "./dom-mutation.js"
import { REACT_ADAPTER } from "./pre-render-document.js"
import {
  boundContainer,
  containerFor,
  createHostElement,
  createHostText,
  isInTree,
  isHostInstance,
  linkChild,
  liveContainerFor,
  liveContainerOf,
  livePropEntries,
  liveStyleOf,
  mountedContainerOf,
  propOf,
  stateFor,
  UNBOUND_NATIVE_ID,
  unlinkChild,
  type HostNode,
  type HostNodeState,
} from "./host-nodes.js"

let currentUpdatePriority = NoEventPriority

/** The members every instance has sit on its prototype; the ones of its type are attached when its ref is handed out or code makes the node (`document.createElement`), not when JSX does. */
export function attachHostMethods(instance: Instance): PublicInstance {
  const state = stateFor(instance)
  if (!state.typeMembersAttached) {
    attachTypeMembers(instance)
    state.typeMembersAttached = true
  }
  return instance as PublicInstance
}

/** The window an element is mounted in, for the members of its type that call native: an element in no window or not mounted throws, as in Solid. */
function mountedContainerFor(instance: Instance): Container {
  const container = mountedContainerOf(instance)
  if (container === null) throw new Error("The element is not mounted in a window")
  return container
}

/**
 * What the members of an element's type call native with. Read when called: a node that left its window
 * with the root and was placed in another has a new id and a new window.
 */
function hostOf(instance: Instance) {
  return {
    get id() {
      return instance.nativeId
    },
    get nativeRenderer() {
      return mountedContainerFor(instance).nativeRenderer
    },
    flushMutations: () => mountedContainerFor(instance).renderer.flushMutations(),
    inputType: () => propOf(instance, "type"),
  }
}

function attachTypeMembers(instance: Instance): void {
  if (instance.elementType === "input" || instance.elementType === "textarea") {
    attachTextControlMethods(instance as TextControlInstance)
  } else if (instance.elementType === "form") {
    const form = instance as FormInstance
    form.requestSubmit = (submitter) => requestFormSubmit(hostOf(form), submitter)
  } else if (instance.elementType === "webview") {
    Object.assign(instance as WebviewInstance, createWebviewMethods(hostOf(instance)))
  } else if (instance.elementType === "img") {
    const img = instance as ImgInstance
    img.setImage = (bytes) => {
      mountedContainerOf(img)?.nativeRenderer.setImage?.(img.nativeId, bytes as Buffer)
    }
    img.setImagePixels = (width, height, pixels, options) => {
      mountedContainerOf(img)?.nativeRenderer.setImagePixels?.(
        img.nativeId,
        width,
        height,
        pixels as Buffer,
        options?.format,
      )
    }
  }
}

/** The selection a control keeps in JS until it is mounted, which native holds after: see `UnmountedTextSelection`. */
const unmountedSelections = new WeakMap<Instance, UnmountedTextSelection>()

function unmountedSelectionOf(control: TextControlInstance): UnmountedTextSelection {
  let selection = unmountedSelections.get(control)
  if (selection === undefined) {
    selection = new UnmountedTextSelection({
      inputType: () => propOf(control, "type"),
      text: () => {
        const written = writtenInputValue(control) ?? propOf(control, "value") ?? propOf(control, "defaultValue")
        return written === undefined ? "" : String(written)
      },
      valueWritten: () => writtenInputValue(control) !== undefined || propOf(control, "value") !== undefined,
    })
    unmountedSelections.set(control, selection)
  }
  return selection
}

function attachTextControlMethods(control: TextControlInstance): void {
  const textHost = hostOf(control)
  const mounted = () => mountedContainerOf(control) !== null
  control.select = () => (mounted() ? selectTextControl(textHost) : unmountedSelectionOf(control).select())
  control.setSelectionRange = (start, end, direction) =>
    mounted() ? setTextControlSelectionRange(textHost, start, end, direction) : unmountedSelectionOf(control).setRange(start, end, direction)
  Object.defineProperties(control, {
    selectionStart: {
      get: () => (mounted() ? readTextControlSelection(textHost) : unmountedSelectionOf(control).read()).start,
      set: (value: unknown) => assignSelectionMember(control, "selectionStart", value),
    },
    selectionEnd: {
      get: () => (mounted() ? readTextControlSelection(textHost) : unmountedSelectionOf(control).read()).end,
      set: (value: unknown) => assignSelectionMember(control, "selectionEnd", value),
    },
    selectionDirection: {
      get: () => (mounted() ? readTextControlSelection(textHost) : unmountedSelectionOf(control).read()).direction,
      set: (value: unknown) => assignSelectionMember(control, "selectionDirection", value),
    },
  })
}

export function adopt(parent: Instance | undefined, child: Instance | TextInstance): void {
  if (!("elementType" in child)) return
  if (parent !== undefined && parent.nativeId !== UNBOUND_NATIVE_ID) child.parentId = parent.nativeId
  else delete child.parentId
}

/**
 * A parent code took out of the document and a flush released has no native element. What React
 * places in it is only linked, as code's own placement does, so no native orphan is made.
 */
function isReleased(parent: Instance): boolean {
  return !stateFor(parent).mounted && !isInTree(parent)
}

function rendererFor(node: HostNode): MutationRenderer {
  return containerFor(node).renderer
}

export function nextId(container: Container): number {
  return ++container.ids.nextElementId
}

/** SVG shapes, `<text>` among them, exist only inside an `<svg>`; every other element goes anywhere. */
export function assertPlacement(parent: Instance | undefined, child: Instance | TextInstance): void {
  if ("elementType" in child) assertSvgPlacement(parent?.elementType, child.elementType)
}

// ── Event wiring helpers ─────────────────────────────────────────────

function syncEventListeners(container: Container, instance: Instance): void {
  const listeners = listenersOf(instance)
  listeners.attach({ eventHandlers: container.eventHandlers, renderer: container.renderer }, instance.nativeId)
  if (instance.elementType === "nativeview") syncNativeviewProps(container, instance.nativeId, instance.props as Record<string, unknown>)
  const record = instance.props as Record<string, unknown>
  for (const propName in record) {
    const eventType = EVENT_TYPE_BY_PROP.get(propName)
    const handler = record[propName]
    if (eventType && handler) listeners.setProp(eventType, handler as HostEventHandler)
  }
  const fields = fieldHandlers(instance.elementType, instance.props)
  if (fields.input) listeners.setProp("input", fields.input)
  if (fields.change) listeners.setProp("change", fields.change)
}

function syncNativeviewProps(
  container: Container,
  id: number,
  props: Record<string, unknown>
): void {
  syncNativeviewListeners(
    container.eventHandlers,
    container.renderer,
    id,
    props.onAttach,
    props.onDetach
  )
}

function diffNativeviewProps(
  container: Container,
  id: number,
  oldProps: Props,
  newProps: Props
): void {
  const previous = oldProps as Record<string, unknown>
  const next = newProps as Record<string, unknown>
  if (previous.onAttach === next.onAttach && previous.onDetach === next.onDetach) return
  syncNativeviewProps(container, id, next)
}

/**
 * Walks the props an element has, not every event GPUIX knows: this runs for
 * each re-rendered host element, and most have a few props and no handlers.
 */
function diffEventListeners(instance: Instance, oldProps: Props, newProps: Props): void {
  const listeners = listenersOf(instance)
  const previous = oldProps as Record<string, unknown>
  const next = newProps as Record<string, unknown>
  for (const propName in next) {
    const eventType = EVENT_TYPE_BY_PROP.get(propName)
    if (!eventType) continue
    const oldHandler = previous[propName]
    const newHandler = next[propName]
    if (oldHandler && !newHandler) {
      listeners.setProp(eventType, undefined)
    } else if (newHandler && newHandler !== oldHandler) {
      listeners.setProp(eventType, newHandler as HostEventHandler)
    }
  }
  for (const propName in previous) {
    if (propName in next) continue
    const eventType = EVENT_TYPE_BY_PROP.get(propName)
    if (eventType && previous[propName]) listeners.setProp(eventType, undefined)
  }
  if (previous.onInput === next.onInput && previous.onChange === next.onChange && previous.type === next.type) return
  const before = fieldHandlers(instance.elementType, oldProps)
  const after = fieldHandlers(instance.elementType, newProps)
  if (before.input !== after.input) listeners.setProp("input", after.input)
  if (before.change !== after.change) listeners.setProp("change", after.change)
}

// ── Style helper ─────────────────────────────────────────────────────

const NO_STYLE = {}

/** Sends the live style of an element that has a native element, unless native has it already. */
export function sendLiveStyle(instance: Instance, state: HostNodeState): void {
  const style = liveStyleOf(instance)
  if (state.sent.writesStyle(style)) boundContainer(state).renderer.setStyle(instance.nativeId, style, state.sent.styleJson)
}

/**
 * Whether two `style` props reach Rust as the same payload. An absent style and
 * an empty one are the same, and so are two objects holding the same values
 * (a motion value counts as the same only when it is the same value, as it is
 * bound by identity):
 * `style={{ ... }}` is a new object on every render, so reference equality
 * alone would resend every styled element on every commit.
 *
 * Like React DOM, this does not see a style object mutated in place and passed
 * again. Pass a new object when a style changes.
 */
function sameStyle(left: Props["style"], right: Props["style"]): boolean {
  return left === right || sameMutationValue(left ?? NO_STYLE, right ?? NO_STYLE)
}

// ── Custom prop forwarding ───────────────────────────────────────────

// Props that are handled by the reconciler directly (not forwarded as custom props).
/** Send all custom props to Rust for non-built-in element types. */
function syncCustomProps(
  renderer: MutationRenderer,
  id: number,
  type: string,
  props: Iterable<readonly [string, unknown]>
): void {
  for (const [key, value] of props) {
    if (isReservedProp(key)) continue
    if (!forwardsCustomProp(type, key)) continue
    renderer.setCustomProp(id, key, serializeCustomProp(key, value as Parameters<typeof serializeCustomProp>[1]))
  }
}

function syncAttributes(
  renderer: MutationRenderer,
  id: number,
  type: string,
  props: Iterable<readonly [string, unknown]>
): void {
  if (!renderer.forwardsAttributes) return
  for (const [name, text] of attributesOfProps(props, type)) {
    renderer.setAttribute(id, name, text)
  }
}

/**
 * Materialize a render-phase host node only after React places its subtree in
 * the commit phase. Abandoned concurrent renders stay as collectable JS
 * objects and never enter the native mutation queue.
 */
export function materialize(node: HostNode): ReturnType<typeof stateFor> {
  const state = stateFor(node)
  if (state.mounted) return state

  const container = boundContainer(state)
  const renderer = container.renderer
  if ("elementType" in node) {
    renderer.createElement(node.nativeId, node.elementType)
    container.instances.set(node.nativeId, node)
    state.sent.reset()
    sendLiveStyle(node, state)
    syncMotionBindings(container, node.nativeId, node.props.style, node.elementType)
    syncEventListeners(container, node)
    const liveProps = livePropEntries(node)
    syncCustomProps(renderer, node.nativeId, node.elementType, liveProps)
    syncAttributes(renderer, node.nativeId, node.elementType, liveProps)
  } else {
    renderer.createElement(node.nativeId, "#text")
    renderer.setText(node.nativeId, node.text)
  }
  state.mounted = true
  if ("elementType" in node && (node.elementType === "input" || node.elementType === "textarea")) {
    // Native holds the selection from here: the one kept in JS while it was released would come back after the next release.
    if (state.typeMembersAttached) unmountedSelections.delete(node)
    applyWrittenInputState(node)
  }

  // Its children are the ones React gave it as initial children, and any that code placed in it
  // while it had no native element.
  for (const child of state.children) {
    materialize(child)
    renderer.appendChild(node.nativeId, child.nativeId)
  }
  return state
}

/**
 * Marks a node whose native element is gone, and everything inside it, as not mounted, so a
 * later placement creates it again.
 */
export function markUnmounted(node: HostNode): void {
  const state = stateFor(node)
  state.mounted = false
  for (const child of state.children) markUnmounted(child)
}

function destroyNative(container: Container, node: HostNode): void {
  markUnmounted(node)
  const destroyed = container.renderer.destroyElement(node.nativeId)
  for (const id of destroyed) {
    unregisterEventHandlers(container.eventHandlers, id)
  }
}

/** What a `ref` gives for the mounted element `id`, or `undefined` once it is gone. */
export function publicInstanceById(container: Container, id: number): PublicInstance | undefined {
  const instance = container.instances.get(id)
  return instance && attachHostMethods(instance)
}

/**
 * Mounts the window's `<html>`, `<head>` and `<body>` as the native root, so a root's content and a
 * portal into `document.body` go through the same `body`. They are the ones the document had before
 * this root, with everything written into them, else new ones. `base` is the container before it has them.
 */
export function installDocumentElements(base: Omit<Container, "html" | "head" | "body">): Container {
  // `html`, `head` and `body` are assigned below, before anything reads them.
  const container = base as Container
  const taken = takePreRenderDocumentElements(container.nativeRenderer, REACT_ADAPTER)
  const elements = taken === undefined ? createDocumentElements(null) : hostDocumentElements(taken)
  bindSubtree(container, elements.html)
  if (taken !== undefined) bindPreRenderDocumentElements(container.nativeRenderer)
  const html = elements.html
  const head = elements.head
  const body = elements.body
  container.html = html
  container.head = head
  container.body = body
  try {
    materialize(html)
    materialize(head)
    materialize(body)
    container.renderer.appendChild(html.nativeId, head.nativeId)
    container.renderer.appendChild(html.nativeId, body.nativeId)
    container.renderer.setRoot(html.nativeId)
  } catch (error) {
    // The elements are bound to this container now: a root that does not start must not leave nodes code holds bound to it.
    return throwThenAlways(error, () => destroyDocumentElements(container))
  }
  return container
}

function hostDocumentElements(elements: { html: object; head: object; body: object }): { html: Instance; head: Instance; body: Instance } {
  if (!isHostInstance(elements.html) || !isHostInstance(elements.head) || !isHostInstance(elements.body)) {
    throw new Error("The document's pre-render elements were not made by the React adapter")
  }
  return { html: elements.html, head: elements.head, body: elements.body }
}

/**
 * Destroys `<html>` and, with it, `<head>` and `<body>`, once the app's nodes are out of them. What code
 * put in them and still holds (a portal host in `body`) is released with the window, so it can be placed in the next root.
 */
export function destroyDocumentElements(container: Container): void {
  try {
    if (container.instances.get(container.html.nativeId) !== container.html) return
    container.renderer.destroyElement(container.html.nativeId)
    container.renderer.flushMutations()
  } finally {
    container.closed = true
    unbindSubtree(container.html)
  }
}

const portalContainers = new WeakMap<Instance, Container>()

/**
 * The container a portal into `target` mounts through.
 *
 * Cached per target because React compares a portal's `containerInfo` by
 * identity, and a new object on every render would unmount and remount the
 * portal's whole subtree. A target that outlived its window's root and was placed in the next one
 * gets a new container: the cached one stands on the closed window's queue and maps.
 */
export function portalContainerFor(target: Instance): Container {
  const windowContainer = liveContainerFor(target)
  let container = portalContainers.get(target)
  if (container === undefined || Object.getPrototypeOf(container) !== windowContainer) {
    container = Object.assign(Object.create(windowContainer) as Container, {
      portalTarget: target,
    })
    portalContainers.set(target, container)
  }
  return container
}

/**
 * React's new props become the element's. What code wrote stays unless React changed it: the
 * change of the `style` prop is applied onto the style code wrote, property by property, and a
 * prop React changed or removed drops code's value for it.
 */
/**
 * React DOM sets an attribute it has no property for under the name it was given, so `<label for="x">` links in a
 * browser. The element reads the label's target as `htmlFor`, so the prop is renamed on the way in. `for` is not in
 * React's types; this is for code that writes it anyway (a library's JSX, an untyped spread).
 */
function hostPropsOf(type: ElementType, props: Props): Props {
  if (type !== "label" || !("for" in props)) return props
  const written = props as Record<string, unknown>
  const renamed: Record<string, unknown> = { ...written }
  delete renamed.for
  if (renamed.htmlFor === undefined) renamed.htmlFor = written.for
  return renamed as Props
}

function adoptProps(
  instance: Instance,
  state: HostNodeState,
  oldProps: Props,
  newProps: Props,
  styleChanged: boolean
): void {
  if (styleChanged && state.codeStyle !== undefined) {
    state.codeStyle = applyStyleChange(
      state.codeStyle,
      splitMotionStyle(oldProps.style).style ?? {},
      splitMotionStyle(newProps.style).style ?? {}
    )
  }
  const overrides = state.propOverrides
  if (overrides !== undefined) {
    const previous = oldProps as Record<string, unknown>
    const next = newProps as Record<string, unknown>
    for (const name of [...overrides.keys()]) if (previous[name] !== next[name]) overrides.delete(name)
  }
  instance.props = newProps
}

function applyUpdate(instance: Instance, oldProps: Props, newProps: Props): void {
  const state = stateFor(instance)
  const container = boundContainer(state)
  // `commitUpdate` runs for every host element whose props object is new,
  // which is every element a parent re-rendered. Most of those did not change
  // their style, so send it only when it did.
  const styleChanged = !sameStyle(oldProps.style, newProps.style)
  const overridesBefore = state.propOverrides === undefined ? undefined : new Map(state.propOverrides)
  if (hasMutationObservers()) {
    recordAttributeChanges(
      instance,
      () => new Set([...Object.keys(oldProps), ...Object.keys(newProps)]),
      () => adoptProps(instance, state, oldProps, newProps, styleChanged)
    )
  } else {
    adoptProps(instance, state, oldProps, newProps, styleChanged)
    bumpTreeVersion()
  }
  // Code took it out of the document and native let it go: it is made again, from these
  // props, when it is inserted. Its handler slots are kept up to date meanwhile, because that
  // re-registers them; they do not reach native, which has no element for them.
  if (!state.mounted) {
    diffEventListeners(instance, oldProps, newProps)
    return
  }
  if (styleChanged) {
    sendLiveStyle(instance, state)
    syncMotionBindings(container, instance.nativeId, newProps.style, instance.elementType)
  }
  diffEventListeners(instance, oldProps, newProps)
  if (instance.elementType === "nativeview") {
    diffNativeviewProps(container, instance.nativeId, oldProps, newProps)
  }
  // Custom prop diff (for non-div/text elements)
  diffCustomProps(container.renderer, instance.nativeId, instance.elementType, oldProps, newProps)
  // What code wrote is an attribute too (a script's `defaultValue` answers the `value` attribute over a controlled `value`).
  diffAttributes(
    container.renderer,
    instance.nativeId,
    instance.elementType,
    withOverrides(oldProps, overridesBefore),
    withOverrides(newProps, state.propOverrides)
  )
}

function withOverrides(props: Props, overrides: ReadonlyMap<string, unknown> | undefined): Props {
  return overrides === undefined ? props : ({ ...props, ...Object.fromEntries(overrides) } as Props)
}

// ── Host config ──────────────────────────────────────────────────────

export const hostConfig = {
  supportsMutation: true,
  supportsPersistence: false,
  supportsHydration: false,

  // React creates host nodes while rendering and may abandon that work in
  // concurrent mode. Keep the description in JS; materialize it only from a
  // commit-phase placement callback.
  createInstance(
    type: ElementType,
    props: Props,
    rootContainerInstance: Container,
    _hostContext: HostContext
  ): Instance {
    return createHostElement(nextId(rootContainerInstance), type, hostPropsOf(type, props), rootContainerInstance)
  },

  appendChild(parent: Instance, child: Instance | TextInstance): void {
    if (isReleased(parent)) return insertDomNode(parent, child, null)
    assertPlacement(parent, child)
    const parentState = materialize(parent)
    materialize(child)
    adopt(parent, child)
    linkChild(parent, child)
    boundContainer(parentState).renderer.appendChild(parent.nativeId, child.nativeId)
  },

  // React only calls this from the deletion path, never to move a node, so the
  // child is gone for good and has to be freed here. Detaching alone leaked
  // every removed text node: `detachDeletedInstance` runs for host components
  // only, so nothing else would ever destroy a `HostText`.
  removeChild(parent: Instance, child: Instance | TextInstance): void {
    unlinkChild(child)
    destroyNative(containerFor(parent), child)
  },

  insertBefore(
    parent: Instance,
    child: Instance | TextInstance,
    beforeChild: Instance | TextInstance
  ): void {
    if (isReleased(parent)) return insertDomNode(parent, child, beforeChild)
    assertPlacement(parent, child)
    const parentState = materialize(parent)
    materialize(child)
    adopt(parent, child)
    linkChild(parent, child, beforeChild)
    boundContainer(parentState).renderer.insertBefore(parent.nativeId, child.nativeId, beforeChild.nativeId)
  },

  // The children of a window's root and of a portal share their target, `body` or the
  // portal's, with whatever else it holds, and React places one before another whenever
  // their keys reorder.
  insertInContainerBefore(
    container: Container,
    child: Instance,
    beforeChild: Instance
  ): void {
    const target = container.portalTarget ?? container.body
    if (isReleased(target)) return insertDomNode(target, child, beforeChild)
    assertPlacement(target, child)
    materialize(child)
    adopt(target, child)
    linkChild(target, child, beforeChild)
    container.renderer.insertBefore(target.nativeId, child.nativeId, beforeChild.nativeId)
  },

  removeChildFromContainer(parent: Container, child: Instance): void {
    unlinkChild(child)
    destroyNative(parent, child)
  },

  prepareForCommit(_containerInfo: Container): Record<string, unknown> | null {
    return null
  },

  // Batch flush point: flushMutations() sends all queued mutations to Rust
  // in a single applyBatch() FFI call. This is the end of React's synchronous
  // commit phase — all mutations from this render are flushed together.
  // An error thrown here is not caught per fiber like the rest of the commit:
  // React leaves its `isFlushingWork` flag set, and from then on no root in the
  // process commits a synchronous update. Report it as the root's uncaught
  // error instead, like a component's.
  resetAfterCommit(containerInfo: Container): void {
    try {
      containerInfo.renderer.flushMutations()
    } catch (error) {
      containerInfo.onUncaughtError(error instanceof Error ? error : new Error(String(error)), {})
    }
  },

  getRootHostContext(_rootContainerInstance: Container): HostContext {
    return {}
  },

  getChildHostContext(
    parentHostContext: HostContext,
    _type: ElementType,
    _rootContainerInstance: Container
  ): HostContext {
    return parentHostContext
  },

  shouldSetTextContent(_type: ElementType, _props: Props): boolean {
    return false
  },

  createTextInstance(
    text: string,
    rootContainerInstance: Container,
    _hostContext: HostContext
  ): TextInstance {
    return createHostText(nextId(rootContainerInstance), text, rootContainerInstance)
  },

  scheduleTimeout: setTimeout,
  cancelTimeout: clearTimeout,
  noTimeout: -1,

  shouldAttemptEagerTransition(): boolean {
    return false
  },

  finalizeInitialChildren(
    _instance: Instance,
    _type: ElementType,
    _props: Props,
    _rootContainerInstance: Container,
    _hostContext: HostContext
  ): boolean {
    return false
  },

  commitMount(
    _instance: Instance,
    _type: ElementType,
    _props: Props,
    _internalInstanceHandle: unknown
  ): void {},

  commitUpdate(
    instance: Instance,
    type: ElementType,
    previousProps: Props,
    nextProps: Props,
    _internalInstanceHandle: unknown
  ): void {
    const oldProps = hostPropsOf(type, previousProps)
    const newProps = hostPropsOf(type, nextProps)
    // A showing popover whose `popover` prop changed closes, with its events, once the whole update is queued.
    if (oldProps.popover !== newProps.popover) {
      writePopoverAttribute(instance, () => applyUpdate(instance, oldProps, newProps))
    } else {
      applyUpdate(instance, oldProps, newProps)
    }
  },

  commitTextUpdate(
    textInstance: TextInstance,
    _oldText: string,
    newText: string
  ): void {
    if (stateFor(textInstance).mounted) rendererFor(textInstance).setText(textInstance.nativeId, newText)
    const oldValue = textInstance.text
    textInstance.text = newText
    if (hasLiveRanges()) liveRangesReplaceData(textInstance, 0, oldValue.length, newText.length)
    queueCharacterDataMutation(textInstance, oldValue)
  },

  appendChildToContainer(container: Container, child: Instance): void {
    const target = container.portalTarget ?? container.body
    if (isReleased(target)) return insertDomNode(target, child, null)
    assertPlacement(target, child)
    materialize(child)
    adopt(target, child)
    materialize(target)
    linkChild(target, child)
    container.renderer.appendChild(target.nativeId, child.nativeId)
  },

  appendInitialChild(parent: Instance, child: Instance | TextInstance): void {
    assertPlacement(parent, child)
    adopt(parent, child)
    linkChild(parent, child)
  },

  // Through the live style, as React DOM does through `style`: the hidden element reads
  // `display: none` with priority important, and a sheet rule cannot show what Suspense hides.
  hideInstance(instance: Instance): void {
    instance.style.setProperty("display", "none", "important")
  },

  // The display the props give it, else none: a `display` that code wrote while it was hidden is
  // dropped, as it is in React DOM.
  unhideInstance(instance: Instance, props: Props): void {
    const display: unknown = props.style?.display
    instance.style.display = display == null || typeof display === "boolean" ? "" : `${display}`.trim()
  },

  hideTextInstance(textInstance: TextInstance): void {
    textInstance.nodeValue = ""
  },

  unhideTextInstance(textInstance: TextInstance, text: string): void {
    textInstance.nodeValue = text
  },

  clearContainer(_container: Container): void {},

  setCurrentUpdatePriority(newPriority: number): void {
    currentUpdatePriority = newPriority
  },

  getCurrentUpdatePriority: (): number => currentUpdatePriority,

  resolveUpdatePriority(): number {
    if (currentUpdatePriority !== NoEventPriority) {
      return currentUpdatePriority
    }
    return DefaultEventPriority
  },

  maySuspendCommit(): boolean {
    return false
  },

  NotPendingTransition: null,
  HostTransitionContext: createContext(null),
  resetFormInstance(): void {},
  requestPostPaintCallback(): void {},
  trackSchedulerEvent(): void {},

  resolveEventType(): null {
    return null
  },

  resolveEventTimeStamp(): number {
    return -1.1
  },

  preloadInstance(): boolean {
    return true
  },

  startSuspendingCommit(): void {},
  suspendInstance(): void {},

  waitForCommitToBeReady(): null {
    return null
  },

  detachDeletedInstance(instance: Instance): void {
    destroyNative(containerFor(instance), instance)
  },

  getPublicInstance(instance: Instance): PublicInstance {
    return attachHostMethods(instance)
  },

  preparePortalMount(_containerInfo: Container): void {},
  isPrimaryRenderer: true,

  getInstanceFromNode(): null {
    return null
  },

  beforeActiveInstanceBlur(): void {},
  afterActiveInstanceBlur(): void {},
  prepareScopeUpdate(): void {},

  getInstanceFromScope(): null {
    return null
  },
}
