import type { Key, ReactNode, Ref, RefCallback, RefObject } from "react"
import type { EventPayload } from "@ghia/native"
import { HOST_BINDING } from "@ghia/native/host"
import type {
  AnimateOptions,
  Animation,
  BoundingClientRect,
  DomElementOf,
  ElementIdAllocator,
  RefElementOf,
  ElementType,
  EventHandlerMap,
  FocusableElement,
  FormMethods,
  GetAnimationsOptions,
  FormProps as NativeFormProps,
  HostBinding,
  HostProps,
  HTMLElement,
  ImagePixelsOptions,
  InputProps as NativeInputProps,
  KeyframesInput,
  LabelProps as NativeLabelProps,
  TextareaProps as NativeTextareaProps,
  ImgProps as NativeImgProps,
  NativeviewProps as NativeNativeviewProps,
  WebviewMethods,
  WebviewProps as NativeWebviewProps,
  SvgProps as NativeSvgProps,
  SvgCircleProps as NativeSvgCircleProps,
  SvgClipPathProps as NativeSvgClipPathProps,
  SvgDefsProps as NativeSvgDefsProps,
  SvgEllipseProps as NativeSvgEllipseProps,
  SvgGradientProps as NativeSvgGradientProps,
  SvgGroupProps as NativeSvgGroupProps,
  SvgLineProps as NativeSvgLineProps,
  SvgPathProps as NativeSvgPathProps,
  SvgPolyProps as NativeSvgPolyProps,
  SvgMaskProps as NativeSvgMaskProps,
  SvgRectProps as NativeSvgRectProps,
  SvgStopProps as NativeSvgStopProps,
  SvgSymbolProps as NativeSvgSymbolProps,
  SvgUseProps as NativeSvgUseProps,
  SvgTextProps as NativeSvgTextProps,
  SvgPatternProps as NativeSvgPatternProps,
  SvgMarkerProps as NativeSvgMarkerProps,
  SvgImageProps as NativeSvgImageProps,
  SvgTspanProps as NativeSvgTspanProps,
  SvgTextPathProps as NativeSvgTextPathProps,
  SvgFilterProps as NativeSvgFilterProps,
  SvgFilterPrimitiveProps as NativeSvgFilterPrimitiveProps,
  SvgFeBlendProps as NativeSvgFeBlendProps,
  SvgFeColorMatrixProps as NativeSvgFeColorMatrixProps,
  SvgFeComponentTransferProps as NativeSvgFeComponentTransferProps,
  SvgFeFuncProps as NativeSvgFeFuncProps,
  SvgFeCompositeProps as NativeSvgFeCompositeProps,
  SvgFeConvolveMatrixProps as NativeSvgFeConvolveMatrixProps,
  SvgFeDiffuseLightingProps as NativeSvgFeDiffuseLightingProps,
  SvgFeDisplacementMapProps as NativeSvgFeDisplacementMapProps,
  SvgFeDistantLightProps as NativeSvgFeDistantLightProps,
  SvgFeDropShadowProps as NativeSvgFeDropShadowProps,
  SvgFeFloodProps as NativeSvgFeFloodProps,
  SvgFeGaussianBlurProps as NativeSvgFeGaussianBlurProps,
  SvgFeImageProps as NativeSvgFeImageProps,
  SvgFeMergeProps as NativeSvgFeMergeProps,
  SvgFeMergeNodeProps as NativeSvgFeMergeNodeProps,
  SvgFeMorphologyProps as NativeSvgFeMorphologyProps,
  SvgFeOffsetProps as NativeSvgFeOffsetProps,
  SvgFePointLightProps as NativeSvgFePointLightProps,
  SvgFeSpecularLightingProps as NativeSvgFeSpecularLightingProps,
  SvgFeSpotLightProps as NativeSvgFeSpotLightProps,
  SvgFeTileProps as NativeSvgFeTileProps,
  SvgFeTurbulenceProps as NativeSvgFeTurbulenceProps,
  CodeBlockProps as NativeCodeBlockProps,
  DiffProps as NativeDiffProps,
  MarkdownProps as NativeMarkdownProps,
  AnchoredProps as NativeAnchoredProps,
  DomElement,
  HostInputEvent,
  MotionBinding,
  MotionValueStyle,
  MutationRenderer,
  NativeRenderer,
  RootEventHandlers,
  Text,
  TextControlSelection,
  InputMembers,
  ScrollableElement,
  WindowKeyEventHandlers,
} from "@ghia/native/host"

export * from "@ghia/native/host"

/**
 * `onFocusIn` and `onFocusOut` do not exist in React, where `onFocus` and `onBlur` bubble. `onChange`
 * is React DOM's: one call per edit of a text control, the DOM `input`, whose event is a `HostInputEvent`.
 */
type ReactHostProps<Props> = Omit<Props, "onFocusIn" | "onFocusOut" | "onFocusInCapture" | "onFocusOutCapture" | "onChange"> & {
  onChange?: (event: HostInputEvent) => void
  /** The `class` attribute, which stylesheet rules (`.name`) match, as in React DOM. */
  className?: string
}

export interface Props extends Omit<ReactHostProps<HostProps>, "style"> {
  style?: MotionValueStyle
  key?: Key | null
  children?: ReactNode
  ref?: Ref<PublicInstance>
}

export interface InputProps extends ReactHostProps<NativeInputProps> {
  key?: Key | null
  children?: ReactNode
  ref?: Ref<TextControlInstance>
}

export interface LabelProps extends ReactHostProps<NativeLabelProps> {
  key?: Key | null
  children?: ReactNode
  ref?: Ref<PublicInstance>
}

export interface FormProps extends ReactHostProps<NativeFormProps> {
  key?: Key | null
  children?: ReactNode
  ref?: Ref<FormInstance>
}

export interface TextareaProps extends ReactHostProps<NativeTextareaProps> {
  key?: Key | null
  children?: ReactNode
  ref?: Ref<TextControlInstance>
}

export interface ImgProps extends ReactHostProps<NativeImgProps> {
  key?: Key | null
  children?: ReactNode
  ref?: Ref<ImgInstance>
}

export interface WebviewProps extends ReactHostProps<NativeWebviewProps> {
  key?: Key | null
  children?: ReactNode
  ref?: Ref<WebviewInstance>
}

export interface NativeviewProps extends ReactHostProps<NativeNativeviewProps> {
  key?: Key | null
  children?: ReactNode
  ref?: Ref<PublicInstance>
}

export interface SvgProps extends ReactHostProps<NativeSvgProps> {
  key?: Key | null
  children?: ReactNode
  ref?: Ref<PublicInstance>
}

/** A shape inside an `<svg>`. React adds `key`, `children` and `ref`. */
type SvgShapeElementProps<Native> = Native & {
  /** The `class` attribute, as on an HTML element. */
  className?: string
  key?: Key | null
  children?: ReactNode
  ref?: Ref<PublicInstance>
}

export type SvgPathProps = SvgShapeElementProps<NativeSvgPathProps>
export type SvgCircleProps = SvgShapeElementProps<NativeSvgCircleProps>
export type SvgEllipseProps = SvgShapeElementProps<NativeSvgEllipseProps>
export type SvgRectProps = SvgShapeElementProps<NativeSvgRectProps>
export type SvgLineProps = SvgShapeElementProps<NativeSvgLineProps>
export type SvgPolyProps = SvgShapeElementProps<NativeSvgPolyProps>
export type SvgGroupProps = SvgShapeElementProps<NativeSvgGroupProps>
export type SvgDefsProps = SvgShapeElementProps<NativeSvgDefsProps>
export type SvgGradientProps = SvgShapeElementProps<NativeSvgGradientProps>
export type SvgStopProps = SvgShapeElementProps<NativeSvgStopProps>
export type SvgClipPathProps = SvgShapeElementProps<NativeSvgClipPathProps>
export type SvgMaskProps = SvgShapeElementProps<NativeSvgMaskProps>
export type SvgUseProps = SvgShapeElementProps<NativeSvgUseProps>
export type SvgSymbolProps = SvgShapeElementProps<NativeSvgSymbolProps>
export type SvgPatternProps = SvgShapeElementProps<NativeSvgPatternProps>
export type SvgMarkerProps = SvgShapeElementProps<NativeSvgMarkerProps>
export type SvgImageProps = SvgShapeElementProps<NativeSvgImageProps>
export type SvgTspanProps = SvgShapeElementProps<NativeSvgTspanProps>
export type SvgTextPathProps = SvgShapeElementProps<NativeSvgTextPathProps>
export type SvgFilterProps = SvgShapeElementProps<NativeSvgFilterProps>
export type SvgFilterPrimitiveProps = SvgShapeElementProps<NativeSvgFilterPrimitiveProps>
export type SvgFeBlendProps = SvgShapeElementProps<NativeSvgFeBlendProps>
export type SvgFeColorMatrixProps = SvgShapeElementProps<NativeSvgFeColorMatrixProps>
export type SvgFeComponentTransferProps = SvgShapeElementProps<NativeSvgFeComponentTransferProps>
export type SvgFeFuncProps = SvgShapeElementProps<NativeSvgFeFuncProps>
export type SvgFeCompositeProps = SvgShapeElementProps<NativeSvgFeCompositeProps>
export type SvgFeConvolveMatrixProps = SvgShapeElementProps<NativeSvgFeConvolveMatrixProps>
export type SvgFeDiffuseLightingProps = SvgShapeElementProps<NativeSvgFeDiffuseLightingProps>
export type SvgFeDisplacementMapProps = SvgShapeElementProps<NativeSvgFeDisplacementMapProps>
export type SvgFeDistantLightProps = SvgShapeElementProps<NativeSvgFeDistantLightProps>
export type SvgFeDropShadowProps = SvgShapeElementProps<NativeSvgFeDropShadowProps>
export type SvgFeFloodProps = SvgShapeElementProps<NativeSvgFeFloodProps>
export type SvgFeGaussianBlurProps = SvgShapeElementProps<NativeSvgFeGaussianBlurProps>
export type SvgFeImageProps = SvgShapeElementProps<NativeSvgFeImageProps>
export type SvgFeMergeProps = SvgShapeElementProps<NativeSvgFeMergeProps>
export type SvgFeMergeNodeProps = SvgShapeElementProps<NativeSvgFeMergeNodeProps>
export type SvgFeMorphologyProps = SvgShapeElementProps<NativeSvgFeMorphologyProps>
export type SvgFeOffsetProps = SvgShapeElementProps<NativeSvgFeOffsetProps>
export type SvgFePointLightProps = SvgShapeElementProps<NativeSvgFePointLightProps>
export type SvgFeSpecularLightingProps = SvgShapeElementProps<NativeSvgFeSpecularLightingProps>
export type SvgFeSpotLightProps = SvgShapeElementProps<NativeSvgFeSpotLightProps>
export type SvgFeTileProps = SvgShapeElementProps<NativeSvgFeTileProps>
export type SvgFeTurbulenceProps = SvgShapeElementProps<NativeSvgFeTurbulenceProps>

export type SvgTextProps = SvgShapeElementProps<NativeSvgTextProps>

export interface CodeBlockProps extends ReactHostProps<NativeCodeBlockProps> {
  key?: Key | null
  children?: ReactNode
  ref?: Ref<PublicInstance>
}

export interface DiffProps extends ReactHostProps<NativeDiffProps> {
  key?: Key | null
  children?: ReactNode
  ref?: Ref<PublicInstance>
}

export interface MarkdownProps extends ReactHostProps<NativeMarkdownProps> {
  key?: Key | null
  children?: ReactNode
  ref?: Ref<PublicInstance>
}

/** `style` takes motion values, as a `div`'s does: the reconciler binds them on any host element. */
export interface AnchoredProps extends Omit<ReactHostProps<NativeAnchoredProps>, "style"> {
  style?: MotionValueStyle
  key?: Key | null
  children?: ReactNode
  ref?: Ref<PublicInstance>
}

export type VirtualListProps = import("@ghia/native/host").VirtualListProps & {
  /** The `class` attribute, as on any host element. */
  className?: string
  key?: Key | null
  children?: ReactNode
  ref?: Ref<PublicInstance>
}

export interface Container {
  nativeRenderer: NativeRenderer
  renderer: MutationRenderer
  ids: ElementIdAllocator
  eventHandlers: EventHandlerMap
  /** Element id to the motion values its style binds, released when the element is destroyed. */
  motionBindings: Map<number, MotionBinding>
  /** Releases waiting for the mutation batch that stops the elements from reading the value. */
  motionReleases: Array<() => void>
  /** Mounted host elements by id, for `document.activeElement`. A portal container shares its root's. */
  instances: Map<number, Instance>
  /** The window's `<html>`: its native root. A portal container shares its root's. */
  html: Instance
  /** The `<head>` in `html`, before `body`. */
  head: Instance
  /** The `<body>` in `html`, where the app's top-level nodes are. */
  body: Instance
  /** Unmounts the roots `createRoot(element)` made in this window, which its own root unmounting takes along. Shared by a portal container. */
  elementRoots: Set<() => void>
  /** The window's root unmounted: nodes that still name this container are in no window. A portal container reads its root's. */
  closed: boolean
  windowKeyEventHandlers: WindowKeyEventHandlers
  windowKeyEventId: number
  windowSelectionEventId: number
  windowAppearanceEventId: number
  onEvent?: (event: EventPayload) => void
  /** Where an error native raises while applying a commit's mutations goes. */
  onUncaughtError: (error: Error, errorInfo: { componentStack?: string }) => void
  /**
   * Set on a portal's container. Its children mount under this element instead
   * of under `body`. The container inherits everything else from
   * the root container it was made from, so both share one mutation queue and
   * one event map.
   */
  portalTarget?: Instance
}

/**
 * A host element: an `HTMLElement` or an `SVGElement`, whose members sit on the class. The
 * members of its type (`<input>`'s selection, `<form>`'s `requestSubmit`) are attached when
 * React hands out a ref.
 */
export interface Instance extends Partial<FocusableElement>, HTMLElement {
  /** The handle the native renderer knows the element by; `id` is the DOM's. */
  nativeId: number
  elementType: ElementType
  props: Props
  /** The element this one is placed in; absent at the root of a window. */
  parentId?: number
  setPointerCapture?(pointerId: number): void
  releasePointerCapture?(pointerId: number): void
  hasPointerCapture?(pointerId: number): boolean
  click?(): void
  requestPointerLock?(): void
  /**
   * The border box in window coordinates, like the DOM. Pending changes are
   * sent and laid out first, so it is never stale. An element with no box
   * (not painted) reports a zero rect.
   */
  getBoundingClientRect?(): BoundingClientRect
  /**
   * The CSS transitions, then the CSS animations, that are running, paused or
   * in effect through a fill, as `Animation` objects. With `{ subtree: true }`
   * the elements below are listed too. See `Animation`.
   */
  getAnimations?(options?: GetAnimationsOptions): Animation[]
  animate?(keyframes: KeyframesInput, options?: number | AnimateOptions): Animation
  [HOST_BINDING]?(): HostBinding | undefined
}

export interface ImgInstance extends PublicInstance {
  elementType: "img"
  setImage(bytes: Buffer | Uint8Array): void
  setImagePixels(
    width: number,
    height: number,
    pixels: Buffer | Uint8Array,
    options?: ImagePixelsOptions,
  ): void
}

/** The ref of a `<webview>`: Electron's `<webview>` methods. */
export interface WebviewInstance extends PublicInstance, WebviewMethods {
  elementType: "webview"
}

/** The ref of an `<input>` or `<textarea>`: the DOM selection API. */
export interface TextControlInstance extends PublicInstance, TextControlSelection, Partial<InputMembers> {
  elementType: "input" | "textarea"
}

/** The ref of a `<form>`. */
export interface FormInstance extends PublicInstance, FormMethods {
  elementType: "form"
}

export interface TextInstance extends Text {
  nativeId: number
  text: string
  parentId: number | null
}

/** What a `ref` receives: the methods are attached before a ref sees the instance. */
export type PublicInstance = Instance &
  FocusableElement &
  ScrollableElement &
  DomElement &
  Required<Pick<Instance, "getBoundingClientRect" | "getAnimations" | typeof HOST_BINDING>>

/**
 * The `ref` of a host element of tag `Tag` in JSX. A ref object can hold Ghia's instance type (`PublicInstance`,
 * `TextControlInstance`) or the tag's DOM interface (`HTMLDivElement`, `HTMLInputElement`), so a ref written for React
 * DOM fits as it is; a callback ref is given the element as both, and one typed for either (`measureElement`'s
 * `(node: Element | null) => void`) fits. As in React DOM, a ref object of a wider DOM type (`RefObject<HTMLElement>`
 * on a `div`) does not. Without the DOM lib it is `Ref<Instance>`.
 */
export type HostRef<Instance, Tag extends string> =
  | RefCallback<Instance & RefElementOf<Tag>>
  // One arm for both, so `ComponentRef<typeof motion.div>` (their union) fits too.
  | RefObject<Instance | DomElementOf<Tag> | null>
  | null

/** The reconciler keeps no context per host parent. */
export type HostContext = Record<string, never>

export type { ElementIdAllocator, EventHandlerMap, NativeRenderer, RootEventHandlers }
