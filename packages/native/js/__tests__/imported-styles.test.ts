/**
 * Imported CSS (`import "./app.css"`) as one `<style>` per sheet in the `<head>` of every window's document. That the
 * rules apply and win or lose the cascade as head `<style>`s do is tested in the adapters, where a `<style>` is a
 * native stylesheet (`packages/solid/src/__tests__/imported-styles.test.tsx`).
 */
import { afterEach, describe, expect, it } from "vitest"
import "../dom-globals.js"
import {
  clearImportedStyles,
  importedStyleSnapshot,
  removeStyle,
  updateStyle,
} from "../css/imported-styles.js"
import { documentOf, forgetElementSource } from "../events/window-target.js"
import { importedStyles, TestRenderer, hasNativeTestRenderer } from "../testing.js"
import { mountEmptyRoot, Piece } from "./fixtures/piece-nodes.js"

const cleanups: Array<() => void> = []

afterEach(() => {
  while (cleanups.length > 0) cleanups.pop()?.()
  clearImportedStyles()
})

function openWindow(): TestRenderer {
  const renderer = new TestRenderer({ width: 100, height: 100 })
  cleanups.push(mountEmptyRoot(renderer))
  return renderer
}

function headOf(renderer: TestRenderer): Piece {
  return documentOf(renderer).head as unknown as Piece
}

/** The `<style>` elements of a window's head, in order. */
function sheetElements(renderer: TestRenderer): Piece[] {
  return headOf(renderer).kids.filter((child): child is Piece => child instanceof Piece && child.type === "style")
}

function sheetTexts(renderer: TestRenderer): string[] {
  return sheetElements(renderer).map((element) => element.textContent)
}

describe("the registry", () => {
  it("keeps sheets in registration order and an updated sheet in its place", () => {
    updateStyle("a", "a1")
    updateStyle("b", "b1")
    updateStyle("a", "a2")
    expect(importedStyleSnapshot()).toEqual([
      { id: "a", css: "a2" },
      { id: "b", css: "b1" },
    ])
    expect(importedStyles()).toEqual(importedStyleSnapshot())
    removeStyle("a")
    updateStyle("a", "a3")
    expect(importedStyles().map((sheet) => sheet.id)).toEqual(["b", "a"])
    removeStyle("missing")
    clearImportedStyles()
    expect(importedStyles()).toEqual([])
  })
})

describe.skipIf(!hasNativeTestRenderer)("imported styles in window heads", () => {
  it("appends a sheet registered before the mount to the head when the root mounts", () => {
    updateStyle("a", ".x { opacity: 0.5 }")
    const window = openWindow()
    expect(sheetTexts(window)).toEqual([".x { opacity: 0.5 }"])
  })

  it("appends a sheet registered after the mount, last", () => {
    const window = openWindow()
    updateStyle("a", "a")
    updateStyle("b", "b")
    expect(sheetTexts(window)).toEqual(["a", "b"])
  })

  it("follows registration order across sheets, however late the window mounts", () => {
    updateStyle("a", "a")
    updateStyle("b", "b")
    const early = openWindow()
    updateStyle("c", "c")
    const late = openWindow()
    expect(sheetTexts(early)).toEqual(["a", "b", "c"])
    expect(sheetTexts(late)).toEqual(["a", "b", "c"])
  })

  it("changes the text of the same element on an update, before and after the mount", () => {
    updateStyle("a", "one")
    const window = openWindow()
    const element = sheetElements(window)[0]
    updateStyle("a", "two")
    expect(sheetElements(window)).toEqual([element])
    expect(element!.textContent).toBe("two")
    updateStyle("a", "three")
    expect(sheetElements(window)[0]).toBe(element)
    expect(element!.textContent).toBe("three")
  })

  it("keeps an updated sheet's place among the others", () => {
    updateStyle("a", "a")
    updateStyle("b", "b")
    const window = openWindow()
    updateStyle("a", "a2")
    expect(sheetTexts(window)).toEqual(["a2", "b"])
  })

  it("removes the element of a removed sheet", () => {
    updateStyle("a", "a")
    updateStyle("b", "b")
    const window = openWindow()
    removeStyle("a")
    expect(sheetTexts(window)).toEqual(["b"])
    updateStyle("a", "a again")
    expect(sheetTexts(window)).toEqual(["b", "a again"])
  })

  it("gives every window its own element, each with the same text", () => {
    updateStyle("a", "a")
    const first = openWindow()
    const second = openWindow()
    expect(sheetElements(first)[0]).not.toBe(sheetElements(second)[0])
    updateStyle("a", "a2")
    expect([sheetTexts(first), sheetTexts(second)]).toEqual([["a2"], ["a2"]])
  })

  it("puts the sheets in the head, which comes before the body", () => {
    updateStyle("a", "a")
    const window = openWindow()
    const document = documentOf(window)
    const element = sheetElements(window)[0]!
    expect(element.parentNode).toBe(document.head)
    expect(document.documentElement.firstChild).toBe(document.head)
    expect(document.head.nextSibling).toBe(document.body)
  })

  it("clears the sheets from every document", () => {
    updateStyle("a", "a")
    updateStyle("b", "b")
    const first = openWindow()
    const second = openWindow()
    clearImportedStyles()
    expect([sheetTexts(first), sheetTexts(second)]).toEqual([[], []])
    updateStyle("c", "c")
    expect([sheetTexts(first), sheetTexts(second)]).toEqual([["c"], ["c"]])
  })

  it("stops writing to a window whose root unmounted and does not give the next root the old elements", () => {
    updateStyle("a", "a")
    const renderer = new TestRenderer({ width: 100, height: 100 })
    const unmount = mountEmptyRoot(renderer)
    const old = sheetElements(renderer)[0]!
    unmount()
    updateStyle("a", "a2")
    expect(old.textContent).toBe("a")
    cleanups.push(mountEmptyRoot(renderer))
    expect(sheetTexts(renderer)).toEqual(["a2"])
    expect(sheetElements(renderer)[0]).not.toBe(old)
  })

  it("stops writing to a window released for good", () => {
    updateStyle("a", "a")
    const renderer = openWindow()
    const element = sheetElements(renderer)[0]!
    forgetElementSource(renderer)
    updateStyle("a", "a2")
    expect(element.textContent).toBe("a")
  })
})
