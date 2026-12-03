import { getComputedStyle } from "./computed-style.js"
import { CSSRule, CSSRuleList, CSSStyleRule, CSSStyleSheet } from "./css/index.js"
import { matchMedia } from "./match-media.js"
import { IntersectionObserver, ResizeObserver } from "./observers.js"
import {
  CharacterData,
  Document,
  DocumentFragment,
  Element,
  HTMLElement,
  Node,
  ShadowRoot,
  SVGElement,
  Text,
} from "./dom/nodes.js"
import { DOMTokenList } from "./dom/class-list.js"
import { ValidityState } from "./dom/constraint-validation.js"
import { DataTransfer, DataTransferItem, DataTransferItemList } from "./dom/data-transfer.js"
import { CSSStyleDeclaration } from "./dom/css-style-declaration.js"
import { DOMRect, DOMRectReadOnly } from "./dom/dom-rect.js"
import { DOMParser } from "./dom/html/dom-parser.js"
import { Comment } from "./dom/html/inert-nodes.js"
import { defineHtmlMembers } from "./dom/html/members.js"
import { defineInnerTextMember } from "./dom/inner-text.js"
import { StyleSheetList } from "./dom/html/style-sheet-list.js"
import { HTMLCollection, NodeList } from "./dom/html-collection.js"
import { HTMLButtonElement, HTMLInputElement, HTMLTextAreaElement } from "./dom/html-element-classes.js"
import { MutationObserver, MutationRecord } from "./dom/mutation-observer.js"
import { AbstractRange, Range, StaticRange } from "./dom/range.js"
import { ToggleEvent } from "./dom/toggle-event.js"
import { NodeFilter, TreeWalker } from "./dom/tree-walker.js"
import { Selection } from "./dom/selection.js"
import { EVENT_CLASSES } from "./events/classes.js"
import { hasStandInDocumentElements, replaceStandInDocumentElements, standInDocumentElements } from "./dom/stand-in-document.js"
import { CaretPosition } from "./editing/caret-position.js"
import { document, globalWindow, installStandInDocument, window } from "./events/window-target.js"
import { Window } from "./events/window-targets.js"
import type { AddEventListenerOptions, WindowEventListener } from "./events/window-target.js"
import { isWebBuild } from "./web-build.js"
import { Animation, CSSAnimation, CSSTransition, DocumentTimeline, KeyframeEffect } from "./web-animations.js"
import { installShell } from "./shell/index.js"
import { installWindowMembers } from "./window-members.js"

type AddListener = (
  type: string,
  listener: WindowEventListener,
  options?: boolean | AddEventListenerOptions
) => void
type RemoveListener = (
  type: string,
  listener: WindowEventListener,
  options?: boolean | Pick<AddEventListenerOptions, "capture">
) => void

const DOM_CLASSES = {
  Node,
  CharacterData,
  Text,
  Comment,
  Element,
  HTMLElement,
  HTMLInputElement,
  HTMLTextAreaElement,
  HTMLButtonElement,
  SVGElement,
  Document,
  DocumentFragment,
  ShadowRoot,
  Window,
  ValidityState,
  DOMTokenList,
  HTMLCollection,
  NodeList,
  NodeFilter,
  TreeWalker,
  CSSStyleDeclaration,
  CSSStyleSheet,
  StyleSheetList,
  DOMParser,
  CSSRule,
  CSSStyleRule,
  CSSRuleList,
  Selection,
  AbstractRange,
  StaticRange,
  Range,
  CaretPosition,
  MutationObserver,
  MutationRecord,
  DOMRect,
  DOMRectReadOnly,
  ToggleEvent,
  DataTransfer,
  DataTransferItem,
  DataTransferItemList,
  KeyframeEffect,
  Animation,
  CSSAnimation,
  CSSTransition,
  DocumentTimeline,
  ...EVENT_CLASSES,
}

installStandInDocument({
  elements: (owner) => standInDocumentElements(owner as unknown as Node),
  has: (owner) => hasStandInDocumentElements(owner as unknown as Node),
  replace: (owner, mounted) => replaceStandInDocumentElements(owner as unknown as Node, mounted),
})

/** What the global `window` does: the first window's. */
const getSelection = () => globalWindow().document.getSelection()
const requestAnimationFrame = (callback: (time: number) => void) => globalWindow().requestAnimationFrame(callback)
const cancelAnimationFrame = (handle: number) => globalWindow().cancelAnimationFrame(handle)

const DOM_FUNCTIONS = { ResizeObserver, IntersectionObserver, getComputedStyle, matchMedia, getSelection }

/**
 * Marks the install as done on `globalThis`, so a second evaluation of this module
 * (`bun --hot`, two copies of the package) does not wrap the listeners twice.
 */
const INSTALLED_KEY = Symbol.for("@ghia/native/dom-globals")

function install(): void {
  if (Reflect.get(globalThis, INSTALLED_KEY) === true) return
  Reflect.set(globalThis, INSTALLED_KEY, true)

  const runtimeAdd = Reflect.get(globalThis, "addEventListener") as AddListener | undefined
  const runtimeRemove = Reflect.get(globalThis, "removeEventListener") as RemoveListener | undefined
  const noScroll = () => {}

  // Both targets get every listener: Ghia's dispatches the input types and turns them on in
  // native, the runtime's keeps `error`, `unhandledrejection` and `message` working. Each
  // only dispatches its own types, so a listener is never called twice for one event. Node
  // has no global event target, so there Ghia's is the only one.
  Object.defineProperties(globalThis, {
    window: { value: globalThis, configurable: true, writable: true },
    document: { value: document, configurable: true, writable: true },
    addEventListener: {
      configurable: true,
      writable: true,
      value: ((type, listener, options) => {
        window.addEventListener(type, listener, options)
        runtimeAdd?.call(globalThis, type, listener, options)
      }) satisfies AddListener,
    },
    removeEventListener: {
      configurable: true,
      writable: true,
      value: ((type, listener, options) => {
        window.removeEventListener(type, listener, options)
        runtimeRemove?.call(globalThis, type, listener, options)
      }) satisfies RemoveListener,
    },
    // The frame steps of a window run the callbacks, before the frame that paints what they change.
    requestAnimationFrame: { value: requestAnimationFrame, configurable: true, writable: true },
    cancelAnimationFrame: { value: cancelAnimationFrame, configurable: true, writable: true },
    // Ghia has no document scrolling element, so the viewport cannot scroll.
    scrollTo: { value: noScroll, configurable: true, writable: true },
    scroll: { value: noScroll, configurable: true, writable: true },
    scrollBy: { value: noScroll, configurable: true, writable: true },
  })
  installWindowMembers()
  installShell()
  defineHtmlMembers(Element.prototype)
  defineInnerTextMember(Element.prototype)
  // A runtime that has its own keeps it, which is what a library that takes `window.ResizeObserver` gets elsewhere.
  for (const name of Object.keys(DOM_FUNCTIONS)) {
    if (Reflect.get(globalThis, name) !== undefined) continue
    Object.defineProperty(globalThis, name, {
      value: DOM_FUNCTIONS[name as keyof typeof DOM_FUNCTIONS],
      configurable: true,
      writable: true,
    })
  }
  // Same for the DOM classes: `element instanceof HTMLElement` is what a library checks for.
  for (const name of Object.keys(DOM_CLASSES)) {
    if (Reflect.get(globalThis, name) !== undefined) continue
    Object.defineProperty(globalThis, name, {
      value: DOM_CLASSES[name as keyof typeof DOM_CLASSES],
      configurable: true,
      writable: true,
    })
  }
}

if (!isWebBuild) install()
