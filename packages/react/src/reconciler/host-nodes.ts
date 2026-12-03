/// The DOM nodes a React root hands out: host elements and text. They are classes on the DOM
/// chain (`HTMLElement`, `SVGElement`, `Text`), so `instanceof` and the tree members answer
/// as in a browser. React has no tree of its own to ask, so each node's state keeps its
/// parent and its children in order.

import {
  blurHostElement,
  clickWithoutNativeElement,
  createElementMethods,
  defineDomMembers,
  defineWindowHandlerMembers,
  copyPrototypeMembers,
  defineScrollMembers,
  DocumentFragment,
  SentWrites,
  documentOf,
  DOM_BINDING,
  focusHostElement,
  HOST_BINDING,
  HTMLElement,
  bumpTreeVersion,
  hasLiveRanges,
  hasMutationObservers,
  liveRangesAfterInsert,
  liveRangesBeforeRemove,
  queueChildListMutation,
  readBoundingClientRect,
  splitMotionStyle,
  toBoundingClientRect,
  isSvgType,
  SVGElement,
  Text,
} from "@ghia/native/host"
import type {
  AnimateOptions,
  BoundingClientRect,
  Document,
  Element,
  ElementBinding,
  ElementMethods,
  FocusOptions,
  GetAnimationsOptions,
  HostBinding,
  KeyframesInput,
  Node,
  NodeBinding,
  NodeRoot,
  ParentBinding,
  StyleDesc,
  TextBinding,
} from "@ghia/native/host"
import type { Container, ElementType, Instance, Props, TextInstance } from "../types/host.js"
import { assertSameWindow, createDomElement, createDomFragment, createDomText, insertDomNode, removeDomNode, setDomProp, setDomStyle, setDomTextData } from "./dom-mutation.js"
import { listenersOf } from "./event-registry.js"

export type HostNode = Instance | TextInstance

/**
 * What `document.createDocumentFragment()` makes. It holds children in its state like an element,
 * is never mounted, and is not a `HostNode`: the reconciler never places or renders one.
 */
export class HostFragment extends DocumentFragment {
  constructor(public nativeId: number) {
    super()
  }

  [DOM_BINDING](): ParentBinding {
    const state = stateFor(this)
    const binding = state.binding ?? new FragmentDomBinding(this, state)
    state.binding = binding
    return binding as ParentBinding
  }
}

/** A node that can hold children placed by code: an element or a fragment. */
export type HostParent = Instance | HostFragment

export interface HostNodeState {
  /**
   * The window the node belongs to, from the moment it is made through a root, or, for a node the
   * pre-render document made, from the moment it is placed under a node of a window or mounted. `null` before.
   */
  container: Container | null
  /** Set on the `<html>` the document made before any root: the document it is in, until a root mounts it. */
  preRenderDocument: Document | null
  mounted: boolean
  /** The style native holds for the element, so a write of the same live style queues nothing. Reset when the native element is made. */
  readonly sent: SentWrites
  /** The node it is placed in, or `null` at the top of a window or before it is placed. */
  parent: HostParent | null
  /** The nodes placed in it, in order. */
  children: HostNode[]
  /** The members of its type (`<input>`, `<form>`, ...) were attached when its ref was handed out. */
  typeMembersAttached: boolean
  binding?: NodeBinding
  /**
   * The style the element has once code wrote to it, which is not what its `style` prop renders:
   * React's next change of the prop is applied as a difference onto it. Absent until code writes.
   */
  codeStyle?: StyleDesc
  /**
   * Props code set (`el.id = ...`) that the props React gave do not hold: a later render that
   * leaves the prop as it was keeps them, one that changes or removes the prop drops them.
   * Absent until code sets one.
   */
  propOverrides?: Map<string, unknown>
}

const hostNodeStates = new WeakMap<HostNode | HostFragment, HostNodeState>()

export function stateFor(node: HostNode | HostFragment): HostNodeState {
  const state = hostNodeStates.get(node)
  if (!state) {
    throw new Error(`GPUIX host node ${node.nativeId} does not belong to a root`)
  }
  return state
}

/** An element React made: what `ref`, `document.body` and `createRoot(container)` hand around. */
export function isHostInstance(value: unknown): value is Instance {
  return typeof value === "object" && value !== null && "elementType" in value && hostNodeStates.has(value as HostNode)
}

/** The window a node is in, for code that has one: a node not placed in a window yet has none. */
export function containerFor(node: HostNode | HostFragment): Container {
  return boundContainer(stateFor(node))
}

export function containerOf(node: HostNode | HostFragment): Container | null {
  return stateFor(node).container
}

/**
 * The window a node is in, or `null` when it has none or its window's root unmounted: a node code kept
 * past that (it had been taken out of the document before, so the unmount did not reach it) is as free as a new one.
 */
export function liveContainerOf(node: HostNode | HostFragment): Container | null {
  const container = containerOf(node)
  return container !== null && container.closed ? null : container
}

/** The window a node is in for code that needs one: a node in none, or whose window's root unmounted, throws. */
export function liveContainerFor(node: HostNode | HostFragment): Container {
  const container = liveContainerOf(node)
  if (container === null) throw new Error("The node is in no window: it was made before the first root, or its window's root unmounted, and no root has mounted it since")
  return container
}

export function boundContainer(state: HostNodeState): Container {
  if (state.container === null) throw new Error("The node has no window yet: it was made before the first root and no root has mounted it")
  return state.container
}

function createState(container: Container | null): HostNodeState {
  return {
    container,
    preRenderDocument: null,
    mounted: false,
    sent: new SentWrites(),
    parent: null,
    children: [],
    typeMembersAttached: false,
  }
}

/** The style an element has: what code wrote if it did, else what its `style` prop renders. */
export function liveStyleOf(instance: Instance): StyleDesc {
  return stateFor(instance).codeStyle ?? splitMotionStyle(instance.props.style).style ?? {}
}

/** A prop as code and React have left it. */
export function propOf(instance: Instance, name: string): unknown {
  const overrides = stateFor(instance).propOverrides
  if (overrides?.has(name)) return overrides.get(name)
  return (instance.props as Record<string, unknown>)[name]
}

export function propNamesOf(instance: Instance): string[] {
  const names = Object.keys(instance.props)
  const overrides = stateFor(instance).propOverrides
  if (overrides === undefined) return names
  for (const name of overrides.keys()) if (!names.includes(name)) names.push(name)
  return names
}

/** The props an element has for the attributes sent to native: what React rendered, with what code wrote over it. */
export function livePropEntries(instance: Instance): Array<[string, unknown]> {
  const overrides = stateFor(instance).propOverrides
  const entries = Object.entries(instance.props)
  if (overrides === undefined) return entries
  const merged = new Map<string, unknown>(entries)
  for (const [name, value] of overrides) merged.set(name, value)
  return [...merged]
}

/** The window a node is mounted in, for the members that reach its native element: `null` for a node in no window or not mounted. */
export function mountedContainerOf(node: HostNode | HostFragment): Container | null {
  return stateFor(node).mounted ? liveContainerOf(node) : null
}

function methodsOf(instance: HostNode): ElementMethods {
  const container = liveContainerOf(instance)
  if (container === null) throw new Error("The element is not in a window")
  return createElementMethods(container.nativeRenderer, instance.nativeId)
}

class ReactHostElement extends HTMLElement implements Instance {
  declare parentId?: number

  constructor(
    public nativeId: number,
    readonly elementType: ElementType,
    public props: Props
  ) {
    super()
    defineWindowHandlerMembers(this, elementType)
  }

  [DOM_BINDING](): ElementBinding {
    const state = stateFor(this)
    const binding = state.binding ?? new ElementDomBinding(this, state)
    state.binding = binding
    return binding as ElementBinding
  }

  setPointerCapture(pointerId: number): void {
    methodsOf(this).setPointerCapture(pointerId)
  }

  releasePointerCapture(pointerId: number): void {
    methodsOf(this).releasePointerCapture(pointerId)
  }

  hasPointerCapture(pointerId: number): boolean {
    return mountedContainerOf(this) !== null && methodsOf(this).hasPointerCapture(pointerId)
  }

  click(): void {
    if (mountedContainerOf(this) !== null) methodsOf(this).click()
    else clickWithoutNativeElement(this)
  }

  requestPointerLock(): void {
    methodsOf(this).requestPointerLock()
  }

  getAnimations(options?: GetAnimationsOptions) {
    if (mountedContainerOf(this) === null || !isConnected(this)) return []
    return methodsOf(this).getAnimations.call(this, options)
  }

  animate(keyframes: KeyframesInput, options?: number | AnimateOptions) {
    return methodsOf(this).animate.call(this, keyframes, options)
  }

  focus(options?: FocusOptions): void {
    focusHostElement(this, options)
  }

  blur(): void {
    blurHostElement(liveContainerOf(this)?.nativeRenderer, this.nativeId)
  }

  getBoundingClientRect(): BoundingClientRect {
    const container = liveContainerOf(this)
    return container === null ? toBoundingClientRect(null) : readBoundingClientRect(container.nativeRenderer, this.nativeId)
  }

  [HOST_BINDING](): HostBinding | undefined {
    const state = stateFor(this)
    return state.mounted
      ? { renderer: boundContainer(state).nativeRenderer, mutations: boundContainer(state).renderer }
      : undefined
  }
}

defineScrollMembers(ReactHostElement.prototype, (instance: ReactHostElement) => ({
  renderer: liveContainerOf(instance)?.nativeRenderer,
  id: instance.nativeId,
}))
defineDomMembers(ReactHostElement.prototype, (instance: ReactHostElement) => ({
  listeners: listenersOf(instance),
  get connected() {
    return isConnected(instance)
  },
  layout: stateFor(instance).mounted
    ? { renderer: containerFor(instance).nativeRenderer, id: instance.nativeId }
    : undefined,
  prop: (name) => propOf(instance, name),
  propNames: () => propNamesOf(instance),
  setProp: (name, value) => setDomProp(instance, name, value),
  get style() {
    return liveStyleOf(instance)
  },
}))

/** Mounted, which a destroyed element is not any more, and in the tree of its window's `<html>`; before a root, in the tree of the document's own `<html>`. */
function isConnected(instance: Instance): boolean {
  const container = containerOf(instance)
  if (container !== null && container.instances.get(instance.nativeId) !== instance) return false
  return isInTree(instance)
}

/**
 * The node or an ancestor of it is the window's `<html>`, or the `<html>` the document made before
 * any root: nothing took it out of the document.
 */
export function isInTree(node: HostNode): boolean {
  for (let current: HostParent | HostNode | null = node; current !== null; ) {
    const state = stateFor(current)
    if (state.preRenderDocument !== null || (state.container !== null && current === state.container.html)) return true
    current = state.parent
  }
  return false
}

/** The document whose pre-render `<html>` the node is in the tree of, or `null` for a node in no pre-render tree. */
export function preRenderDocumentOf(node: HostNode | HostFragment): Document | null {
  for (let current: HostParent | HostNode | null = node; current !== null; current = stateFor(current).parent) {
    const document = stateFor(current).preRenderDocument
    if (document !== null) return document
  }
  return null
}

/**
 * What an `<svg>` and its shapes are built from: an `SVGElement` with the members of
 * `ReactHostElement`. Constructed through `ReactHostElement` with this as `new.target`, so
 * the fields come from one constructor and the prototype chain from this one.
 */
abstract class ReactSvgElement extends SVGElement {}
copyPrototypeMembers(ReactHostElement.prototype, ReactSvgElement.prototype)

class ReactHostText extends Text implements TextInstance {
  constructor(
    public nativeId: number,
    public text: string,
    public parentId: number | null
  ) {
    super()
  }

  [DOM_BINDING](): TextBinding {
    const state = stateFor(this)
    const binding = state.binding ?? new TextDomBinding(this, state)
    state.binding = binding
    return binding as TextBinding
  }
}

class ElementDomBinding implements ElementBinding {
  constructor(
    private readonly instance: ReactHostElement,
    private readonly state: HostNodeState
  ) {}

  /** A mounted `<html>` is in the document of its window, which is the top of that window's tree; a destroyed one is in nothing. */
  get parent(): NodeBinding["parent"] {
    const parent = this.state.parent
    if (parent !== null) return parent
    if (this.state.preRenderDocument !== null) return this.state.preRenderDocument
    const container = this.state.container
    return container !== null && container.html === this.instance && isConnected(this.instance) ? documentOf(container.nativeRenderer) : null
  }

  get children(): NodeBinding["children"] {
    return this.state.children
  }

  get connected(): boolean {
    return isConnected(this.instance)
  }

  get root(): NodeRoot | null {
    return this.state.container
  }

  get type(): string {
    return this.instance.elementType
  }

  prop(name: string): unknown {
    return propOf(this.instance, name)
  }

  propNames(): Iterable<string> {
    return propNamesOf(this.instance)
  }

  get style(): StyleDesc {
    return liveStyleOf(this.instance)
  }

  setStyle(next: StyleDesc): void {
    setDomStyle(this.instance, next)
  }

  setProp(name: string, value: string): void {
    setDomProp(this.instance, name, value)
  }

  assertSameWindow(child: Node): void {
    assertSameWindow(this.instance, child as unknown as HostNode)
  }

  insertBefore(child: Node, before: Node | null): void {
    insertDomNode(this.instance, child as unknown as HostNode, before as unknown as HostNode | null)
  }

  removeChild(child: Node): void {
    removeDomNode(this.instance, child as unknown as HostNode)
  }

  createText(data: string): Text {
    return createDomText(this.state.container, data) as unknown as Text
  }

  createElement(type: string): Element {
    return createDomElement(this.state.container, type) as unknown as Element
  }

  createFragment(): DocumentFragment {
    return createDomFragment(this.state.container)
  }

  get native(): ElementBinding["native"] {
    return this.state.mounted
      ? { renderer: boundContainer(this.state).nativeRenderer, id: this.instance.nativeId }
      : undefined
  }
}

class FragmentDomBinding implements ParentBinding {
  constructor(
    private readonly fragment: HostFragment,
    private readonly state: HostNodeState
  ) {}

  readonly parent = null
  readonly connected = false

  get children(): NodeBinding["children"] {
    return this.state.children
  }

  get root(): NodeRoot | null {
    return this.state.container
  }

  assertSameWindow(child: Node): void {
    assertSameWindow(this.fragment, child as unknown as HostNode)
  }

  insertBefore(child: Node, before: Node | null): void {
    insertDomNode(this.fragment, child as unknown as HostNode, before as unknown as HostNode | null)
  }

  removeChild(child: Node): void {
    removeDomNode(this.fragment, child as unknown as HostNode)
  }

  createText(data: string): Text {
    return createDomText(this.state.container, data) as unknown as Text
  }

  createElement(type: string): Element {
    return createDomElement(this.state.container, type) as unknown as Element
  }

  createFragment(): DocumentFragment {
    return createDomFragment(this.state.container)
  }
}

class TextDomBinding implements TextBinding {
  constructor(
    private readonly text: ReactHostText,
    private readonly state: HostNodeState
  ) {}

  get parent(): NodeBinding["parent"] {
    return this.state.parent
  }

  get children(): NodeBinding["children"] {
    return this.state.children
  }

  get connected(): boolean {
    const parent = this.state.parent
    return parent !== null && "elementType" in parent && isConnected(parent)
  }

  get root(): NodeRoot | null {
    return this.state.container
  }

  get data(): string {
    return this.text.text
  }

  get native(): TextBinding["native"] {
    return this.state.mounted ? { renderer: boundContainer(this.state).nativeRenderer, id: this.text.nativeId } : undefined
  }

  createText(data: string): Text {
    return createDomText(this.state.container, data) as unknown as Text
  }

  createFragment(): DocumentFragment {
    return createDomFragment(this.state.container)
  }

  setData(data: string): void {
    setDomTextData(this.text, data)
  }
}

/** The id of a node that has no window yet: it is made when a root mounts the node, from that window's counter. */
export const UNBOUND_NATIVE_ID = 0

export function createHostElement(
  id: number,
  type: ElementType,
  props: Props,
  container: Container | null
): Instance {
  const instance =
    isSvgType(type)
      ? (Reflect.construct(ReactHostElement, [id, type, props], ReactSvgElement) as ReactHostElement)
      : new ReactHostElement(id, type, props)
  hostNodeStates.set(instance, createState(container))
  return instance
}

export function createHostFragment(id: number, container: Container | null): HostFragment {
  const fragment = new HostFragment(id)
  hostNodeStates.set(fragment, createState(container))
  return fragment
}

export function createHostText(id: number, text: string, container: Container | null): TextInstance {
  const instance = new ReactHostText(id, text, null)
  hostNodeStates.set(instance, createState(container))
  return instance
}

/**
 * Places `child` in `parent` before `before`, or last, taking it out of the parent it was in:
 * React moves a node by placing it again.
 */
export function linkChild(parent: HostParent, child: HostNode, before?: HostNode): void {
  if (before === child) return
  unlinkChild(child)
  const siblings = stateFor(parent).children
  const index = before === undefined ? siblings.length : siblings.indexOf(before)
  if (index < 0) throw new Error(`GPUIX host node ${before?.nativeId} is not a child of node ${parent.nativeId}`)
  siblings.splice(index, 0, child)
  stateFor(child).parent = parent
  bumpTreeVersion()
  if (hasLiveRanges()) liveRangesAfterInsert(parent, index, 1)
  if (hasMutationObservers()) {
    queueChildListMutation(parent, [child], [], siblings[index - 1] ?? null, siblings[index + 1] ?? null)
  }
}

export function unlinkChild(child: HostNode): void {
  const state = stateFor(child)
  const parent = state.parent
  if (parent === null) return
  const siblings = stateFor(parent).children
  const index = siblings.indexOf(child)
  if (index >= 0 && hasLiveRanges()) liveRangesBeforeRemove(parent, child, index)
  if (index >= 0) siblings.splice(index, 1)
  state.parent = null
  if (index >= 0) {
    bumpTreeVersion()
    if (hasMutationObservers()) {
      queueChildListMutation(parent, [], [child], siblings[index - 1] ?? null, siblings[index] ?? null)
    }
  }
}
