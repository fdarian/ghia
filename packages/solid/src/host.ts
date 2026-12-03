// Host-tree shape is based on jhomra21/gpuix-solid (MIT), stripped to GPUIX's
// native elements and event contract.
import {
  applyStyleChange,
  assertSvgPlacement,
  createElementMethods,
  createWebviewMethods,
  crossRootError,
  cssNamedStyle,
  defineDomMembers,
  defineWindowHandlerMembers,
  documentOf,
  DocumentFragment,
  DOM_BINDING,
  HTMLElement,
  SVGElement,
  Text,
  defineScrollMembers,
  ElementListeners,
  type ListenerSink,
  EVENT_PROP_NAMES,
  blurHostElement,
  clickWithoutNativeElement,
  eventTypesWithOverrides,
  focusHostElement,
  attributeText,
  attributesWritten,
  isSvgType,
  isNotNativeAttribute,
  forwardsCustomProp,
  isElementType,
  isNativeviewHandlerProp,
  HOST_BINDING,
  HOST_MOUNT,
  copyPrototypeMembers,
  applyWrittenInputState,
  writtenInputValue,
  queueCharacterDataMutation,
  bumpTreeVersion,
  hasLiveRanges,
  hasMutationObservers,
  liveRangesAfterInsert,
  liveRangesBeforeRemove,
  queueChildListMutation,
  recordAttributeChanges,
  ROOT_ELEMENT_TYPES,
  runAll,
  runSteps,
  readBoundingClientRect,
  toBoundingClientRect,
  retireMotionBindings,
  SentWrites,
  writePopoverAttribute,
  serializeCustomProp,
  hasMotionValue,
  splitMotionStyle,
  styleFromCssText,
  syncMotionBindings,
  syncNativeviewListeners,
  bindPreRenderDocumentElements,
  takePreRenderDocumentElements,
  unregisterEventHandlers,
  assignSelectionMember,
  readTextControlSelection,
  UnmountedTextSelection,
  requestFormSubmit,
  selectTextControl,
  setTextControlSelectionRange,
} from "@ghia/native/host"
import type {
  AnimateOptions,
  Animation,
  Document,
  DomElement,
  InputMembers,
  Element as DomNodeElement,
  ElementBinding,
  ElementMethods,
  GetAnimationsOptions,
  BoundingClientRect,
  ElementType,
  EventHandlerMap,
  FocusOptions,
  HostBinding,
  HostProps,
  ImagePixelsOptions,
  KeyframesInput,
  MotionBinding,
  MotionBindingHost,
  MotionValue,
  MotionValueStyle,
  MutationRenderer,
  StyleProperty,
  NativeRenderer,
  Node,
  NodeBinding,
  NodeRoot,
  ParentBinding,
  SelectionDirection,
  TextSelectionSnapshot,
  ScrollableElement,
  StyleDesc,
  TextBinding,
  TextControlHost,
  WebviewMethods,
} from "@ghia/native/host"
import type { DomEvent } from "@ghia/native/host"
import type { HostPreRenderRoot } from "./pre-render-document.js"

export type HostNode = HostElement | HostText
export type HostParent = HostRoot | HostPreRenderRoot | HostElement
/** What a node is placed in: a parent of the renderer, or a fragment code holds nodes in. */
export type HostContainer = HostParent | HostFragment
export type HostPropertyValue =
  | object
  | string
  | number
  | boolean
  | ((event: DomEvent) => void)
  | null
  | undefined

export function isHostPropertyValue<Value>(
  value: Value
): value is Value & HostPropertyValue {
  const type = typeof value
  return value == null || type === "object" || type === "string" ||
    type === "number" || type === "boolean" || type === "function"
}

interface ClassSources {
  class: HostPropertyValue
  className: HostPropertyValue
  classList: object | undefined
  /** The `class:name={on}` props: the universal Solid compiler passes each as a prop of that name. */
  readonly toggles: Map<string, boolean>
  /** The `classList` keys that were ever truthy: Solid's DOM `classList` takes a token away only from a key it turned on. */
  readonly turnedOn: Set<string>
}

export class HostRoot implements MotionBindingHost {
  readonly kind = "root" as const
  readonly motionBindings = new Map<number, MotionBinding>()
  readonly motionReleases: Array<() => void> = []
  /** Nodes taken out of the tree whose element is destroyed at the next flush, unless they are inserted again first. */
  readonly removals = new Set<HostNode>()
  /** Mounted elements by id, for `document.activeElement`. */
  readonly elements = new Map<number, HostElement>()

  readonly mutations: MutationRenderer
  readonly nativeRenderer: NativeRenderer
  readonly eventHandlers: EventHandlerMap
  readonly allocateId: () => number
  /** What every element of the root attaches its listeners to. */
  readonly listenerSink: ListenerSink

  /** The window's `<html>`: its native root. A child of this root only in that it is mounted through it. Made by `ensureDocumentElements`, which comes before anything reads it. */
  html!: HostElement
  /** The `<head>` in `html`, before `body`. */
  head!: HostElement
  /** The `<body>` in `html`, where the app's top-level nodes are. */
  body!: HostElement
  private hasDocumentElements = false
  /** The root tore its document down: a node that still names it, kept by code, is in no root and mounts in any. `ensureDocumentElements` clears it. */
  closed = false

  constructor(options: {
    mutations: MutationRenderer
    nativeRenderer: NativeRenderer
    eventHandlers: EventHandlerMap
    allocateId: () => number
  }) {
    this.mutations = options.mutations
    this.nativeRenderer = options.nativeRenderer
    this.eventHandlers = options.eventHandlers
    this.allocateId = options.allocateId
    this.listenerSink = { eventHandlers: options.eventHandlers, renderer: options.mutations }
  }

  /** The app's top-level nodes: what `body` holds. */
  get childList(): HostNode[] {
    return this.body.childList
  }

  /** The `document` of the root's window, which `html`'s `parentNode` is. */
  get document(): Document {
    return documentOf(this.nativeRenderer)
  }

  /**
   * Makes the `<html>`, `<head>` and `<body>` when there are none, or again for a root that was torn down and renders once more.
   * Not in the constructor: it queues `<html>`, which a root the renderer refuses must not have done.
   */
  ensureDocumentElements(): void {
    if (this.hasDocumentElements && this.html.mounted) return
    this.closed = false
    const elements = this.takeDocumentElements()
    this.hasDocumentElements = true
    this.html = elements.html
    this.head = elements.head
    this.body = elements.body
    // From the take on the elements are bound to this root: a throw here leaves the teardown to the caller (`destroyDocumentElements`).
    elements.html.parent = this
    mount(this, elements.html)
    this.mutations.setRoot(elements.html.nativeId)
  }

  /** Destroys `<html>` and, with it, `<head>` and `<body>`, once the app's nodes are out of them. Releases both even when one throws. */
  destroyDocumentElements(): void {
    runSteps([
      () => this.finishRemovals(true),
      () => this.destroyHtml(),
    ], "Tearing down the document failed")
  }

  private destroyHtml(): void {
    this.closed = true
    if (!this.hasDocumentElements || !this.html.mounted) return
    const id = this.html.nativeId
    // If markUnmounted throws partway, the descendants it did not reach keep `mounted = true` while
    // their native elements are destroyed: accepted, the alternative is leaking the native tree.
    try {
      markUnmounted(this.html)
    } finally {
      this.html.parent = null
      try {
        this.mutations.destroyElement(id)
      } finally {
        // What code put in the document and still holds (a portal host in `body`) mounts in the next root as a new node does.
        unbindSubtree(this.html)
      }
    }
  }

  /**
   * Destroys the removed nodes that stayed out of the tree, each one even when another throws. Call before each flush.
   * `leaving`: the root is being torn down, so what code kept of them is in no root afterwards.
   */
  finishRemovals(leaving = false): void {
    const removed = [...this.removals]
    this.removals.clear()
    runAll(removed, (node) => {
      if (!node.mounted || isConnected(node)) return
      const id = node.nativeId
      // A throw while marking a subtree unmounted must not keep its native elements alive. The
      // descendants it did not reach keep `mounted = true` while their native element is destroyed: accepted.
      try {
        markUnmounted(node)
      } finally {
        try {
          this.mutations.destroyElement(id)
        } finally {
          if (leaving) unbindSubtree(node)
        }
      }
    }, "Releasing removed nodes failed")
  }

  /**
   * The elements the document had before this root, with everything written into them, else new ones built through
   * the host machinery an app's elements go through. A document's elements are the root's from here: it drops them.
   */
  private takeDocumentElements(): HostDocumentElements {
    const taken = takePreRenderDocumentElements(this.nativeRenderer, SOLID_ADAPTER)
    const elements = taken === undefined ? createDocumentElements(this) : hostDocumentElements(taken)
    if (taken !== undefined) bindPreRenderDocumentElements(this.nativeRenderer)
    return elements
  }
}

/** The name Solid registers its node factory under, and the name its pre-render document elements are taken by. */
export const SOLID_ADAPTER = "solid"

export type HostDocumentElements = { html: HostElement; head: HostElement; body: HostElement }

/** An `<html>` with its `<head>` and `<body>`, linked under `parent` and mounted by nobody. */
export function createDocumentElements(parent: HostRoot | HostPreRenderRoot): HostDocumentElements {
  const html = createHostElement(ROOT_ELEMENT_TYPES.html)
  const head = createHostElement(ROOT_ELEMENT_TYPES.head)
  const body = createHostElement(ROOT_ELEMENT_TYPES.body)
  html.parent = parent
  for (const child of [head, body]) {
    html.childList.push(child)
    child.parent = html
  }
  return { html, head, body }
}

function hostDocumentElements(elements: { html: object; head: object; body: object }): HostDocumentElements {
  if (!isHostElement(elements.html) || !isHostElement(elements.head) || !isHostElement(elements.body)) {
    throw new Error("The document's pre-render elements were not made by the Solid adapter")
  }
  return { html: elements.html, head: elements.head, body: elements.body }
}

/** `Symbol.for`, so a node built by a second copy of this module is still one. */
const HOST_NODE = Symbol.for("@ghia/solid/host-node")

/** `Symbol.for` for the same reason as `HOST_NODE`: `mount` may be handed a node a second copy of this module made. */
const DROP_DETACHED_SELECTION = Symbol.for("@ghia/solid/drop-detached-selection")

export class HostElement extends HTMLElement {
  readonly kind = "element" as const
  readonly [HOST_NODE] = true
  /**
   * The nodes inside it, in order. Not `children`, which is the DOM's: the elements only.
   * Not `childNodes` either, which hands out a copy that cannot corrupt this one.
   */
  readonly childList: HostNode[] = []
  readonly props = new Map<string, HostPropertyValue>()
  /** What `class`, `className` and `classList` were each given, once more than one of them is in play: see `mergeClassProp`. */
  classSources: ClassSources | undefined
  private detachedSelection: UnmountedTextSelection | undefined
  parent: HostContainer | null = null
  root: HostRoot | null = null
  nativeId = 0
  mounted = false
  /**
   * The style the element has: what the framework rendered into `style` and what code wrote through
   * `element.style`, as one. Never changed in place.
   */
  liveStyle: StyleDesc = {}
  /**
   * The style the framework rendered last, kept once code wrote to the style: `liveStyle` is then
   * not it, and the framework's next change is applied as a difference from this onto `liveStyle`.
   * `undefined` while code has not written, when `liveStyle` is the framework's own.
   */
  private frameworkStyle: StyleDesc | undefined
  /** Laid over `liveStyle` while it is set, however `liveStyle` changes: the box a leaving `popLayout` child keeps. */
  pin: StyleDesc | undefined
  /**
   * Held on the instance, not in a module map: the JSX runtime can load a second
   * copy of this module, and the copy that mounts the node must see them.
   */
  readonly mountListeners = new Set<() => void>()
  /** The `style` entries that are motion values, bound while the element is mounted. */
  motionValues: Record<string, MotionValue> | undefined
  readonly sent = new SentWrites()
  /** The event listeners of the element, and its `on*` props among them: see `ElementListeners`. */
  readonly listeners = new ElementListeners()

  private domBinding: ElementBinding | undefined

  constructor(readonly elementType: ElementType) {
    super()
    defineWindowHandlerMembers(this, elementType)
  }

  [DOM_BINDING](): ElementBinding {
    this.domBinding ??= new ElementDomBinding(this)
    return this.domBinding
  }

  /** What the renderer is given: `liveStyle` under `pin`. */
  appliedStyle(): StyleDesc {
    return this.pin === undefined ? this.liveStyle : { ...this.liveStyle, ...this.pin }
  }

  /** The framework's `style` prop. Until code writes a style it replaces the live one. */
  setFrameworkStyle(next: StyleDesc): void {
    if (this.frameworkStyle === undefined) {
      this.liveStyle = next
      return
    }
    this.liveStyle = applyStyleChange(this.liveStyle, this.frameworkStyle, next)
    this.frameworkStyle = next
  }

  /** A write from code: `next` is the whole live style. */
  setCodeStyle(next: StyleDesc): void {
    this.frameworkStyle ??= this.liveStyle
    this.liveStyle = next
    // A burst of writes (a drag writing the transform on every pointer move) is one `setStyle` for the next flush.
    if (this.root) this.root.mutations.deferWrite(this, () => this.writeStyle())
    else this.writeStyle()
  }

  setPin(pin: StyleDesc | undefined): void {
    this.pin = pin
    this.writeStyle()
  }

  /** Queues the applied style unless native already has it. */
  writeStyle(): void {
    if (!this.root || !this.mounted) return
    const style = this.appliedStyle()
    if (this.sent.writesStyle(style)) this.root.mutations.setStyle(this.nativeId, style, this.sent.styleJson)
  }

  setPointerCapture(pointerId: number): void {
    this.methods().setPointerCapture(pointerId)
  }

  releasePointerCapture(pointerId: number): void {
    this.methods().releasePointerCapture(pointerId)
  }

  hasPointerCapture(pointerId: number): boolean {
    return this.mounted && this.methods().hasPointerCapture(pointerId)
  }

  click(): void {
    if (this.mounted) this.methods().click()
    else clickWithoutNativeElement(this)
  }

  requestPointerLock(): void {
    this.methods().requestPointerLock()
  }

  focus(options?: FocusOptions): void {
    focusHostElement(this, options)
  }

  blur(): void {
    blurHostElement(this.mountedRenderer(), this.nativeId)
  }

  private methods(): ElementMethods {
    if (!this.root) throw new Error("The element is not in a root")
    return createElementMethods(this.root.nativeRenderer, this.nativeId)
  }

  private mountedRenderer(): NativeRenderer | undefined {
    return this.root && this.mounted ? this.root.nativeRenderer : undefined
  }

  /** `<input>` and `<textarea>` only: select all of the text. */
  select(): void {
    if (!this.mountedControl()) this.unmountedSelection("select()").select()
    else selectTextControl(this.textControl("select()"))
  }

  /** `<input>` and `<textarea>` only. Offsets are UTF-16 code units. */
  setSelectionRange(start: number, end: number, direction?: SelectionDirection): void {
    if (!this.mountedControl()) this.unmountedSelection("setSelectionRange()").setRange(start, end, direction)
    else setTextControlSelectionRange(this.textControl("setSelectionRange()"), start, end, direction)
  }

  /** `<input>` and `<textarea>` only. */
  get selectionStart(): number | null {
    return this.readSelection("selectionStart").start
  }

  set selectionStart(value: number | null) {
    assignSelectionMember(this, () => this.readSelection("selectionStart"), "selectionStart", value)
  }

  /** `<input>` and `<textarea>` only. */
  get selectionEnd(): number | null {
    return this.readSelection("selectionEnd").end
  }

  set selectionEnd(value: number | null) {
    assignSelectionMember(this, () => this.readSelection("selectionEnd"), "selectionEnd", value)
  }

  /** `<input>` and `<textarea>` only. */
  get selectionDirection(): SelectionDirection | null {
    return this.readSelection("selectionDirection").direction
  }

  set selectionDirection(value: SelectionDirection | null) {
    assignSelectionMember(this, () => this.readSelection("selectionDirection"), "selectionDirection", value)
  }

  /** `<webview>` only. See `WebviewMethods`. */
  loadURL(url: string): void {
    this.webview("loadURL()").loadURL(url)
  }

  /** `<webview>` only. */
  reload(): void {
    this.webview("reload()").reload()
  }

  /** `<webview>` only. */
  stop(): void {
    this.webview("stop()").stop()
  }

  /** `<webview>` only. */
  goBack(): void {
    this.webview("goBack()").goBack()
  }

  /** `<webview>` only. */
  goForward(): void {
    this.webview("goForward()").goForward()
  }

  /** `<webview>` only. */
  canGoBack(): boolean {
    return this.webview("canGoBack()").canGoBack()
  }

  /** `<webview>` only. */
  canGoForward(): boolean {
    return this.webview("canGoForward()").canGoForward()
  }

  /** `<webview>` only. */
  getURL(): string {
    return this.webview("getURL()").getURL()
  }

  /** `<webview>` only. */
  getTitle(): string {
    return this.webview("getTitle()").getTitle()
  }

  /** `<webview>` only. */
  executeJavaScript(code: string): Promise<unknown> {
    return this.webview("executeJavaScript()").executeJavaScript(code)
  }

  private webview(member: string): WebviewMethods {
    const root = this.root
    if (!root || !this.mounted) throw new Error(`${member} needs a mounted element`)
    if (this.elementType !== "webview") {
      throw new Error(`${member} is only valid on <webview>, got <${this.elementType}>`)
    }
    return createWebviewMethods({
      id: this.nativeId,
      nativeRenderer: root.nativeRenderer,
      flushMutations: () => root.mutations.flushMutations(),
    })
  }

  /** `<form>` only: validate the controls, then submit. */
  requestSubmit(submitter?: object | null): void {
    const root = this.root
    if (!root || !this.mounted) throw new Error("requestSubmit() needs a mounted element")
    if (this.elementType !== "form") {
      throw new Error(`requestSubmit() is only valid on <form>, got <${this.elementType}>`)
    }
    requestFormSubmit(
      {
        id: this.nativeId,
        nativeRenderer: root.nativeRenderer,
        flushMutations: () => root.mutations.flushMutations(),
      },
      submitter,
    )
  }

  private readSelection(member: string): TextSelectionSnapshot {
    return this.mountedControl()
      ? readTextControlSelection(this.textControl(member))
      : this.unmountedSelection(member).read()
  }

  private mountedControl(): boolean {
    return this.root !== null && this.mounted
  }

  [DROP_DETACHED_SELECTION](): void {
    this.detachedSelection = undefined
  }

  /** The selection a control keeps until it is mounted; see `UnmountedTextSelection`. */
  private unmountedSelection(member: string): UnmountedTextSelection {
    if (this.elementType !== "input" && this.elementType !== "textarea") {
      throw new Error(`${member} is only valid on <input> and <textarea>, got <${this.elementType}>`)
    }
    this.detachedSelection ??= new UnmountedTextSelection({
      inputType: () => this.props.get("type"),
      text: () => {
        const written = writtenInputValue(this) ?? this.props.get("value") ?? this.props.get("defaultValue")
        return written === undefined ? "" : String(written)
      },
      valueWritten: () => writtenInputValue(this) !== undefined || this.props.get("value") !== undefined,
    })
    return this.detachedSelection
  }

  private textControl(member: string): TextControlHost {
    const root = this.root
    if (!root || !this.mounted) throw new Error(`${member} needs a mounted element`)
    if (this.elementType !== "input" && this.elementType !== "textarea") {
      throw new Error(`${member} is only valid on <input> and <textarea>, got <${this.elementType}>`)
    }
    return {
      id: this.nativeId,
      nativeRenderer: root.nativeRenderer,
      flushMutations: () => root.mutations.flushMutations(),
      inputType: () => this.props.get("type"),
    }
  }

  /**
   * The border box in window coordinates, like the DOM. Pending changes are
   * sent and laid out first, so it is never stale. An element that is not
   * mounted, or has no box (not painted), reports a zero rect.
   */
  getBoundingClientRect(): BoundingClientRect {
    if (!this.root || !this.mounted) return toBoundingClientRect(null)
    return readBoundingClientRect(this.root.nativeRenderer, this.nativeId)
  }

  /**
   * The CSS transitions, then the CSS animations, that are running, paused or
   * in effect through a fill, as `Animation` objects. An element that is not
   * mounted has none. With `{ subtree: true }` the elements below are listed
   * too. See `Animation`.
   */
  getAnimations(options?: GetAnimationsOptions): Animation[] {
    if (!this.root || !this.mounted || !isConnected(this)) return []
    return this.methods().getAnimations.call(this, options)
  }

  animate(keyframes: KeyframesInput, options?: number | AnimateOptions): Animation {
    return this.methods().animate.call(this, keyframes, options)
  }

  [HOST_MOUNT](listener: () => void): () => void {
    this.mountListeners.add(listener)
    return () => this.mountListeners.delete(listener)
  }

  [HOST_BINDING](): HostBinding | undefined {
    if (!this.root || !this.mounted) return undefined
    return { renderer: this.root.nativeRenderer, mutations: this.root.mutations }
  }

  setImage(bytes: Buffer | Uint8Array): void {
    this.mountedRenderer()?.setImage?.(this.nativeId, bytes as Buffer)
  }

  setImagePixels(
    width: number,
    height: number,
    pixels: Buffer | Uint8Array,
    options?: ImagePixelsOptions
  ): void {
    this.mountedRenderer()?.setImagePixels?.(
      this.nativeId,
      width,
      height,
      pixels as Buffer,
      options?.format
    )
  }
}

/** The DOM scroll members: `scrollTop`, `scrollTo`, `scrollIntoView` and the rest. */
export interface HostElement extends ScrollableElement, Omit<DomElement, "ownerDocument">, Partial<InputMembers> {
  /** Narrower than `Node.ownerDocument`: the app's `document`, whose `defaultView` is the window. */
  readonly ownerDocument: DomElement["ownerDocument"]
}
defineDomMembers(HostElement.prototype, (element: HostElement) => ({
  listeners: element.listeners,
  get connected() {
    return isConnected(element)
  },
  layout: element.root && element.mounted ? { renderer: element.root.nativeRenderer, id: element.nativeId } : undefined,
  prop: (name) => element.props.get(name),
  propNames: () => element.props.keys(),
  setProp: (name, value) => {
    setHostProperty(element, name, value)
    if (element.root && element.mounted) element.root.mutations.flushMutations()
  },
  get style() {
    return element.liveStyle
  },
}))
defineScrollMembers(HostElement.prototype, (element: HostElement) => ({
  renderer: element.root?.nativeRenderer,
  id: element.nativeId,
}))

/**
 * What an `<svg>` and its shapes are built from: an `SVGElement` that has the members of
 * `HostElement`. Made by constructing a `HostElement` with this as `new.target`, so the
 * fields come from one constructor and the prototype chain from this one.
 */
abstract class SvgHostElement extends SVGElement {}
copyPrototypeMembers(HostElement.prototype, SvgHostElement.prototype)

/** In the tree of a root: every ancestor up to the root still holds it, as `removeChild` takes a node out of the DOM. */
function isConnected(node: HostNode): boolean {
  return treeRoot(node) !== null
}

/** The children of every text node, which has none: nothing can be inserted into a text node (`insertHostNode` takes elements, and the DOM API throws), so a push into this throws. */
const NO_CHILDREN: readonly HostNode[] = Object.freeze([])

export class HostText extends Text {
  readonly kind = "text" as const
  readonly [HOST_NODE] = true
  readonly childList: readonly HostNode[] = NO_CHILDREN
  parent: HostContainer | null = null
  root: HostRoot | null = null
  nativeId = 0
  mounted = false
  private domBinding: TextBinding | undefined

  constructor(public text: string) {
    super()
  }

  [DOM_BINDING](): TextBinding {
    this.domBinding ??= new TextDomBinding(this)
    return this.domBinding
  }
}

/**
 * What `document.createDocumentFragment()` makes: it holds children like an element and is never
 * mounted, so no native element is made for it and Solid's renderer never places one.
 */
export class HostFragment extends DocumentFragment {
  readonly kind = "fragment" as const
  readonly childList: HostNode[] = []
  readonly parent = null
  readonly root = null
  readonly mounted = false
  readonly nativeId = 0
  private domBinding: ParentBinding | undefined

  [DOM_BINDING](): ParentBinding {
    this.domBinding ??= new FragmentDomBinding(this)
    return this.domBinding
  }
}

/** `<html>` is in the document of its window, which is the top of that window's tree. */
function parentNodeOf(node: HostNode): HostElement | HostFragment | Document | null {
  const parent = node.parent
  if (parent === null) return null
  return parent.kind === "root" ? parent.document : parent
}

class ElementDomBinding implements ElementBinding {
  constructor(private readonly element: HostElement) {}

  get parent(): NodeBinding["parent"] {
    return parentNodeOf(this.element)
  }

  get children(): NodeBinding["children"] {
    return this.element.childList
  }

  get connected(): boolean {
    return isConnected(this.element)
  }

  get root(): NodeRoot | null {
    return this.element.root
  }

  get type(): string {
    return this.element.elementType
  }

  prop(name: string): unknown {
    return this.element.props.get(name)
  }

  propNames(): Iterable<string> {
    return this.element.props.keys()
  }

  get style(): StyleDesc {
    return this.element.liveStyle
  }

  setStyle(next: StyleDesc): void {
    if (hasMutationObservers()) recordAttributeChanges(this.element, () => ["style"], () => this.element.setCodeStyle(next))
    else {
      this.element.setCodeStyle(next)
      bumpTreeVersion()
    }
  }

  setProp(name: string, value: string): void {
    setHostProperty(this.element, name, value)
  }

  get native(): ElementBinding["native"] {
    const element = this.element
    return element.root && element.mounted ? { renderer: element.root.nativeRenderer, id: element.nativeId } : undefined
  }

  assertSameWindow(child: Node): void {
    const target = crossRootTarget(this.element)
    if (target !== null && belongsToOtherRoot(child as unknown as HostNode, target)) throw crossRootError()
  }

  insertBefore(child: Node, before: Node | null): void {
    this.assertSameWindow(child)
    insertHostNode(this.element, child as unknown as HostNode, before as unknown as HostNode | null)
  }

  removeChild(child: Node): void {
    removeHostNode(this.element, child as unknown as HostNode)
  }

  createText(data: string): Text {
    return createHostText(data)
  }

  createElement(type: string): DomNodeElement {
    return createHostElement(type) as unknown as DomNodeElement
  }

  createFragment(): DocumentFragment {
    return new HostFragment()
  }
}

class FragmentDomBinding implements ParentBinding {
  constructor(private readonly fragment: HostFragment) {}

  readonly parent = null
  readonly connected = false
  readonly root = null

  get children(): NodeBinding["children"] {
    return this.fragment.childList
  }

  assertSameWindow(child: Node): void {
    // A fragment has no window: its children are checked against the node they are inserted into.
    void child
  }

  insertBefore(child: Node, before: Node | null): void {
    insertHostNode(this.fragment, child as unknown as HostNode, before as unknown as HostNode | null)
  }

  removeChild(child: Node): void {
    removeHostNode(this.fragment, child as unknown as HostNode)
  }

  createText(data: string): Text {
    return createHostText(data)
  }

  createElement(type: string): DomNodeElement {
    return createHostElement(type) as unknown as DomNodeElement
  }

  createFragment(): DocumentFragment {
    return new HostFragment()
  }
}

class TextDomBinding implements TextBinding {
  constructor(private readonly text: HostText) {}

  get parent(): NodeBinding["parent"] {
    return parentNodeOf(this.text)
  }

  get children(): NodeBinding["children"] {
    return this.text.childList
  }

  get connected(): boolean {
    return isConnected(this.text)
  }

  get root(): NodeRoot | null {
    return this.text.root
  }

  get data(): string {
    return this.text.text
  }

  get native(): TextBinding["native"] {
    const text = this.text
    return text.root && text.mounted ? { renderer: text.root.nativeRenderer, id: text.nativeId } : undefined
  }

  setData(data: string): void {
    replaceHostText(this.text, data)
  }

  createText(data: string): Text {
    return createHostText(data)
  }

  createFragment(): DocumentFragment {
    return new HostFragment()
  }
}

export function createHostElement(type: string): HostElement {
  if (!isElementType(type)) throw new Error(`Unsupported GPUIX element <${type}>`)
  if (isSvgType(type)) {
    return Reflect.construct(HostElement, [type], SvgHostElement) as HostElement
  }
  return new HostElement(type)
}

export function createHostText(value: string): HostText {
  return new HostText(String(value))
}

export function replaceHostText(node: HostText, value: string): void {
  const next = String(value)
  if (node.text === next) return
  const previous = node.text
  node.text = next
  queueCharacterDataMutation(node, previous)
  if (node.root && node.mounted) node.root.mutations.setText(node.nativeId, next)
}

// A `<nativeview>`'s handlers take the pointer and nothing, not an event: see `syncNativeviewListeners`.
const EVENT_TYPE_BY_PROP = eventTypesWithOverrides({ onAttach: null, onDetach: null })

function eventTypeFor(name: string): string | undefined {
  return EVENT_TYPE_BY_PROP.get(name)
}

function customPropAllowed(node: HostElement, name: string): boolean {
  return forwardsCustomProp(node.elementType, name)
}

export function setHostProperty(
  node: HostNode,
  name: string,
  value: HostPropertyValue,
  previous?: HostPropertyValue
): void {
  if (node.kind === "text" || name === "children" || name === "ref" || name === "key") {
    return
  }
  if (name === "style") {
    const written = styleObjectOf(value)
    const split = hasMotionValue(written) ? splitMotionStyle(written) : undefined
    const next = split ? (split.style ?? {}) : (written ?? {})
    if (hasMutationObservers()) setFrameworkStyleObserved(node, next)
    else {
      node.setFrameworkStyle(next)
      bumpTreeVersion()
    }
    node.motionValues = split?.motionValues
    if (node.root && node.mounted) {
      node.writeStyle()
      // Nothing to bind and nothing bound before: `syncMotionBindings` would compare two absent bindings and return.
      if (node.motionValues !== undefined || node.root.motionBindings.has(node.nativeId)) {
        syncMotionBindings(node.root, node.root.mutations, node.nativeId, node.motionValues, node.kind === "element" ? node.elementType : undefined, node.liveStyle)
      }
    }
    return
  }
  if (isNativeviewHandlerProp(name)) {
    if (isEventHandler(value)) node.props.set(name, value)
    else node.props.delete(name)
    if (node.root && node.mounted && node.elementType === "nativeview") syncNativeviewProps(node.root, node)
    return
  }
  const eventType = eventTypeFor(name)
  if (eventType) {
    if (isEventHandler(value)) node.props.set(name, value)
    else node.props.delete(name)
    node.listeners.setProp(eventType, isEventHandler(value) ? value : undefined)
    return
  }
  if (mergesClass(node, name)) {
    setMergedClass(node, name, value)
    return
  }
  if (name === "popover" && node.props.get(name) !== value) {
    // A showing popover whose prop changed closes, with its events, once the prop is stored and sent.
    writePopoverProp(node, name, value)
    return
  }
  storeAndSyncProp(node, name, value)
}

// The closures of these three live in functions of their own: a closure capturing a parameter makes JavaScriptCore allocate
// a lexical environment on every call of the function that holds it, whether or not the branch runs.
function setFrameworkStyleObserved(node: HostElement, next: StyleDesc): void {
  recordAttributeChanges(node, () => ["style"], () => node.setFrameworkStyle(next))
}

function writePopoverProp(node: HostElement, name: string, value: HostPropertyValue): void {
  writePopoverAttribute(node, () => storeAndSyncProp(node, name, value))
}

function storeHostPropObserved(node: HostElement, name: string, value: HostPropertyValue): void {
  recordAttributeChanges(node, () => [name], () => storeHostProp(node, name, value))
}

function storeAndSyncProp(node: HostElement, name: string, value: HostPropertyValue): void {
  if (hasMutationObservers()) storeHostPropObserved(node, name, value)
  else {
    storeHostProp(node, name, value)
    bumpTreeVersion()
  }
  syncStoredProp(node, name, value)
}

function syncStoredProp(node: HostElement, name: string, value: HostPropertyValue): void {
  if (!node.root || !node.mounted) return
  syncAttribute(node.root, node, name, value)
  if (!customPropAllowed(node, name)) return
  const serialized = serializeCustomProp(name, value)
  if (node.sent.writesProp(name, serialized)) node.root.mutations.setCustomProp(node.nativeId, name, serialized)
}

/** Whether `name` is a prop whose value joins the element's one `class` attribute with another's. */
function mergesClass(node: HostElement, name: string): boolean {
  if (name === "classList" || name.startsWith("class:")) return true
  if (node.classSources !== undefined) return name === "class" || name === "className"
  return (name === "class" && node.props.has("className")) || (name === "className" && node.props.has("class"))
}

/**
 * `class`, `className` and `classList` all end in the one `class` attribute, which is what `props` then
 * holds under `class`, so `getAttribute`, `className` and the sent attribute agree. `class` wins over
 * `className` as in `attributesOfProps`. `classList` and `class:name` are what Solid's DOM
 * `classList` does to the tokens: a truthy key adds its token, and a key that was truthy and is not any more takes it away.
 */
function setMergedClass(node: HostElement, name: string, value: HostPropertyValue): void {
  const sources = (node.classSources ??= {
    class: node.props.get("class"),
    className: node.props.get("className"),
    classList: undefined,
    toggles: new Map(),
    turnedOn: new Set(),
  })
  if (name === "classList") sources.classList = typeof value === "object" && value !== null ? value : undefined
  else if (name.startsWith("class:")) sources.toggles.set(name.slice("class:".length), Boolean(value))
  else if (name === "class") sources.class = value
  else sources.className = value
  const merged = classValueOf(sources)
  const store = () => {
    node.props.delete("className")
    storeHostProp(node, "class", merged)
  }
  if (hasMutationObservers()) recordAttributeChanges(node, () => ["class"], store)
  else {
    store()
    bumpTreeVersion()
  }
  syncStoredProp(node, "class", merged)
}

function classValueOf(sources: ClassSources): string | undefined {
  const written = sources.class !== undefined ? sources.class : sources.className
  const base = attributeText("class", written)
  if (sources.classList === undefined && sources.toggles.size === 0) return base ?? undefined
  let tokens = base === null ? [] : tokensOf(base)
  let changed = false
  const listed: Array<[string, unknown]> = sources.classList === undefined ? [] : Object.entries(sources.classList)
  const toggles = [...listed, ...sources.toggles]
  for (const [key, on] of toggles) {
    for (const token of tokensOf(key)) {
      if (on) {
        sources.turnedOn.add(token)
        if (!tokens.includes(token)) {
          tokens.push(token)
          changed = true
        }
      } else if (sources.turnedOn.has(token) && tokens.includes(token)) {
        tokens = tokens.filter((existing) => existing !== token)
        changed = true
      }
    }
  }
  return changed ? tokens.join(" ") : (base ?? undefined)
}

function tokensOf(text: string): string[] {
  return text.split(/\s+/).filter((token) => token !== "")
}

function syncAttribute(root: HostRoot, node: HostElement, prop: string, value: HostPropertyValue): void {
  // The record of what was sent is filled when the gate opens (`ElementSource.rememberAttributes`).
  if (!root.mutations.forwardsAttributes || isNotNativeAttribute(prop)) return
  for (const [attribute, text] of attributesWritten(node.elementType, prop, value, (name) => node.props.get(name))) {
    if (node.sent.writesAttribute(attribute, text)) root.mutations.setAttribute(node.nativeId, attribute, text)
  }
}

function storeHostProp(node: HostElement, name: string, value: HostPropertyValue): void {
  if (value === undefined) node.props.delete(name)
  else node.props.set(name, value)
}

function syncNativeviewProps(root: HostRoot, node: HostElement): void {
  syncNativeviewListeners(
    root.eventHandlers,
    root.mutations,
    node.nativeId,
    node.props.get("onAttach"),
    node.props.get("onDetach")
  )
}

function mount(root: HostRoot, node: HostNode): void {
  if (node.root && node.root !== root) {
    if (!node.root.closed) throw new Error("Cannot move a GPUIX host node between roots")
    // Its id is the closed root's window's: another window may have an element of that id.
    node.nativeId = 0
  }
  node.root = root
  if (!node.nativeId) node.nativeId = root.allocateId()
  if (node.mounted) return
  node.mounted = true
  if (node.kind === "element") {
    // Native holds the selection from here: the one kept in JS while it was released would come back after the next release.
    node[DROP_DETACHED_SELECTION]()
    root.elements.set(node.nativeId, node)
  }
  root.mutations.createElement(node.nativeId, node.kind === "text" ? "#text" : node.elementType)
  if (node.kind === "text") {
    root.mutations.setText(node.nativeId, node.text)
  } else {
    node.sent.reset()
    node.writeStyle()
    if (node.motionValues) syncMotionBindings(root, root.mutations, node.nativeId, node.motionValues, node.elementType, node.liveStyle)
    node.listeners.attach(root.listenerSink, node.nativeId)
    if (node.props.size > 0) {
      for (const [name, value] of node.props) {
        syncAttribute(root, node, name, value)
        if (!EVENT_PROP_NAMES.has(name) && customPropAllowed(node, name)) {
          const serialized = serializeCustomProp(name, value)
          if (node.sent.writesProp(name, serialized)) root.mutations.setCustomProp(node.nativeId, name, serialized)
        }
      }
    }
    if (node.elementType === "nativeview") syncNativeviewProps(root, node)
    if (node.elementType === "input" || node.elementType === "textarea") applyWrittenInputState(node)
  }
  if (node.kind === "element") {
    if (node.mountListeners.size > 0) for (const listener of [...node.mountListeners]) listener()
  }
  for (const child of node.childList) {
    mount(root, child)
    root.mutations.appendChild(node.nativeId, child.nativeId)
  }
}

function removeFromParent(node: HostNode): void {
  const parent = node.parent
  if (!parent) return
  const index = parent.childList.indexOf(node)
  if (index >= 0 && parent.kind !== "root" && hasLiveRanges()) liveRangesBeforeRemove(parent, node, index)
  if (index >= 0) parent.childList.splice(index, 1)
  node.parent = null
  if (index >= 0 && parent.kind !== "root") {
    bumpTreeVersion()
    if (hasMutationObservers()) {
      queueChildListMutation(parent, [], [node], parent.childList[index - 1] ?? null, parent.childList[index] ?? null)
    }
  }
}

export function insertHostNode(
  requestedParent: HostContainer,
  node: HostNode,
  requestedAnchor?: HostNode | null
): void {
  // The app's top-level nodes are `body`'s.
  const parent = requestedParent.kind === "root" ? requestedParent.body : requestedParent
  // Like the DOM, inserting a node before itself leaves it where it is. Solid's
  // list reconcile does it when it swaps two neighbours.
  const anchor = requestedAnchor === node ? getNextSibling(node) : requestedAnchor
  if (anchor && anchor.parent !== parent) {
    throw new Error("GPUIX Solid anchor is not a child of its parent")
  }
  // A fragment takes anything: the placement is checked where its children end up.
  if (node.kind === "element" && parent.kind === "element") assertSvgPlacement(parent.elementType, node.elementType)
  removeFromParent(node)
  const index = anchor ? parent.childList.indexOf(anchor) : parent.childList.length
  parent.childList.splice(index, 0, node)
  node.parent = parent
  bumpTreeVersion()
  if (hasLiveRanges()) liveRangesAfterInsert(parent, index, 1)
  if (hasMutationObservers()) {
    queueChildListMutation(parent, [node], [], parent.childList[index - 1] ?? null, parent.childList[index + 1] ?? null)
  }
  const root = parent.mounted ? parent.root : null
  if (root === null) {
    // The new parent has no native element (it was never mounted, or was released), so a node
    // moved into it leaves native's tree too.
    retireNode(node)
    return
  }
  root.removals.delete(node)
  mount(root, node)
  if (anchor) root.mutations.insertBefore(parent.nativeId, node.nativeId, anchor.nativeId)
  else root.mutations.appendChild(parent.nativeId, node.nativeId)
}

function unbindSubtree(node: HostNode): void {
  node.root = null
  node.nativeId = 0
  for (const child of node.childList) unbindSubtree(child)
}

function markUnmounted(node: HostNode): void {
  node.mounted = false
  if (node.root) {
    // A `<nativeview>` hears `detach` while the batch that destroys it is applied, which is
    // after this: it stays known until `createRoot` releases the destroyed ids.
    if (!(node.kind === "element" && node.elementType === "nativeview")) {
      node.root.elements.delete(node.nativeId)
      if (node.kind === "element") node.listeners.detach()
      unregisterEventHandlers(node.root.eventHandlers, node.nativeId)
    }
    // Retired now, released after the batch: an element mounted again before
    // the flush binds its values afresh, and a shared value is never freed between.
    if (node.root.motionBindings.size > 0) retireMotionBindings(node.root, [node.nativeId])
  }
  for (const child of node.childList) markUnmounted(child)
}

/**
 * Solid moves a node by removing it and inserting it again (`replaceChild`).
 * Destroying the element on removal would recreate it: its focus, pointer
 * capture and layout animation would be gone. It is destroyed when the
 * batch is flushed, unless the node came back.
 */
export function removeHostNode(requestedParent: HostContainer, node: HostNode): void {
  const parent = requestedParent.kind === "root" ? requestedParent.body : requestedParent
  if (node.parent !== parent) return
  removeFromParent(node)
  retireNode(node)
}

/**
 * Takes a mounted node out of native's tree and leaves it to `finishRemovals`, which releases it
 * unless it is in a connected tree again by then.
 */
function retireNode(node: HostNode): void {
  const root = node.root
  if (!root || !node.mounted) return
  root.removals.add(node)
  // Native is told now, not at the flush: a layout read in this turn flushes the queue and
  // must not lay out a subtree the DOM would already have taken out of the document.
  root.mutations.detachChild(node.nativeId)
  root.mutations.requestFlush()
}

/**
 * Whether `node`, or a node under it, was mounted by a root other than `target`: mounting it there
 * would throw after the tree was changed. A mounted node's subtree is in its own root already.
 */
function belongsToOtherRoot(node: HostNode, target: HostRoot | HostPreRenderRoot): boolean {
  if (node.root !== null && node.root !== target && !node.root.closed) return true
  if (node.mounted || node.kind !== "element") return false
  return node.childList.some((child) => belongsToOtherRoot(child, target))
}

/**
 * The root a node put into `parent` has to belong to: `parent`'s own while it has a native element,
 * which holds for a parent that code took out of the document this turn and native has not yet
 * released; else the root of the tree it is in.
 */
function crossRootTarget(parent: HostNode): HostRoot | HostPreRenderRoot | null {
  return parent.mounted ? parent.root : treeRoot(parent)
}

/** The root whose tree `node` is in, or `null` for a node that is in none. */
function treeRoot(node: HostNode): HostRoot | HostPreRenderRoot | null {
  let current: HostNode | HostRoot | HostPreRenderRoot | HostFragment = node
  while (current.kind !== "root") {
    if (current.parent === null) return null
    current = current.parent
  }
  return current
}

export function getParentNode(node: HostNode): HostParent | undefined {
  // Solid asks about the nodes it placed; a fragment is only code's holder.
  return node.parent === null || node.parent.kind === "fragment" ? undefined : node.parent
}

export function getFirstChild(parent: HostParent): HostNode | undefined {
  return parent.childList[0]
}

export function getNextSibling(node: HostNode): HostNode | undefined {
  const parent = node.parent
  if (!parent) return undefined
  const index = parent.childList.indexOf(node)
  return index < 0 ? undefined : parent.childList[index + 1]
}

export function isHostText(node: HostNode | HostParent): node is HostText {
  return node.kind === "text"
}

export function isHostElement(value: unknown): value is HostElement {
  return isHostNode(value) && value.kind === "element"
}

/** A host element or text node, as opposed to any other value a component can render, an app's own `{ kind: "text" }` among them. */
export function isHostNode(value: unknown): value is HostNode {
  return typeof value === "object" && value !== null && HOST_NODE in value
}

function isEventHandler(
  value: HostPropertyValue
): value is (event: DomEvent) => void {
  return typeof value === "function"
}

function isStyle(value: HostPropertyValue): value is StyleDesc {
  return value !== null && typeof value === "object" && !Array.isArray(value)
}

/**
 * The style a `style` prop renders: Solid on the web writes a string as `style.cssText` and an object key by
 * key with `setProperty`, and anything falsy (`""` too) removes the attribute.
 */
function styleObjectOf(value: HostPropertyValue): StyleDesc | undefined {
  if (typeof value === "string") return value === "" ? undefined : styleFromCssText(value)
  return isStyle(value) ? cssNamedStyle(value) : undefined
}

type Kebab<Name extends string> = Name extends `${infer Head}${infer Tail}`
  ? `${Head extends Lowercase<Head> ? Head : `-${Lowercase<Head>}`}${Kebab<Tail>}`
  : Name

/**
 * Each `StyleDesc` key that is one CSS property under its CSS name (`whiteSpace` as `"white-space"`), which Solid
 * writes with `setProperty`. The value is the key's own type or any CSS text or number: solid-js types a style as
 * csstype does (`WhiteSpace` has `"-moz-pre-wrap"`, `FlexGrow` is text), and a style typed so has to be assignable.
 */
type CssNamedStyle = {
  [Property in StyleProperty as Kebab<Property>]?:
    | (Property extends keyof MotionValueStyle ? MotionValueStyle[Property] : never)
    | string
    | number
}

/** A Solid host element's `style`: Ghia's camelCase keys, or the CSS names a web Solid style object has. */
export type SolidStyle = MotionValueStyle & CssNamedStyle

export type SolidHostProps = Omit<HostProps, "style" | "tabIndex"> & {
  style?: SolidStyle | string
  tabIndex?: number | string
  children?: unknown
  ref?: (element: HostElement) => void
}
