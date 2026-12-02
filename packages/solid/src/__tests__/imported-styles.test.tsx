/**
 * Imported CSS (`updateStyle` of `@ghia/native/imported-styles`) is a `<style>` in the head of every window, so its
 * rules apply in each and follow the web cascade: later sheets win at equal specificity, and a `<style>` of the body
 * comes after the head's.
 */
import { afterEach, beforeEach, describe, expect, it } from "vitest"
import { getComputedStyle } from "@ghia/native/host"
import { clearImportedStyles, removeStyle, updateStyle } from "@ghia/native/imported-styles"
import { render } from "../index.js"
import { createTestRoot, hasNativeTestRenderer, TestRenderer } from "../testing.js"

let opened = 0

function openSide(): { popup: Window & typeof globalThis; renderer: TestRenderer } {
  const popup = window.open("", `imported-${(opened += 1)}`, "width=300,height=200") as (Window & typeof globalThis) | null
  if (popup === null) throw new Error("window.open returned null")
  return { popup, renderer: (popup as unknown as { renderer: TestRenderer }).renderer }
}

describe.skipIf(!hasNativeTestRenderer)("imported styles in Solid", () => {
  let app: ReturnType<typeof createTestRoot>

  beforeEach(() => {
    app = createTestRoot({ width: 400, height: 300 })
  })

  afterEach(() => {
    app.unmount()
    clearImportedStyles()
  })

  function mount(body: () => unknown = () => null): HTMLElement {
    let box: unknown
    app.render(() => (
      <div>
        {body() as never}
        <div class="x" ref={(element: unknown) => (box = element)} style={{ width: 20, height: 20 }} />
      </div>
    ))
    return box as HTMLElement
  }

  const opacity = (box: HTMLElement) => getComputedStyle(box).opacity

  it("applies a sheet registered before the mount", () => {
    updateStyle("a.css", ".x { opacity: 0.5 }")
    expect(opacity(mount())).toBe("0.5")
  })

  it("applies a sheet registered after the mount, updates it in place and stops applying it once removed", () => {
    const box = mount()
    expect(opacity(box)).toBe("1")
    updateStyle("a.css", ".x { opacity: 0.5 }")
    app.flushSync(() => {})
    expect(opacity(box)).toBe("0.5")
    const element = document.head.querySelector("style")
    updateStyle("a.css", ".x { opacity: 0.25 }")
    app.flushSync(() => {})
    expect(document.head.querySelector("style")).toBe(element)
    expect(opacity(box)).toBe("0.25")
    removeStyle("a.css")
    app.flushSync(() => {})
    expect(opacity(box)).toBe("1")
  })

  it("applies an update made before the mount", () => {
    updateStyle("a.css", ".x { opacity: 0.5 }")
    updateStyle("a.css", ".x { opacity: 0.75 }")
    expect(opacity(mount())).toBe("0.75")
  })

  it("lets the later sheet win at equal specificity, and keeps an updated sheet's place", () => {
    updateStyle("a.css", ".x { opacity: 0.5 }")
    updateStyle("b.css", ".x { opacity: 0.25 }")
    const box = mount()
    expect(opacity(box)).toBe("0.25")
    updateStyle("a.css", ".x { opacity: 0.75 }")
    app.flushSync(() => {})
    expect(opacity(box)).toBe("0.25")
  })

  it("loses to a <style> of the body at equal specificity", () => {
    updateStyle("a.css", ".x { opacity: 0.5 }")
    const box = mount(() => <style>{".x { opacity: 0.125 }"}</style>)
    expect(opacity(box)).toBe("0.125")
  })

  it("applies in every window, one opened before the sheet and one after", async () => {
    mount()
    const early = openSide()
    updateStyle("a.css", ".y { opacity: 0.5 }")
    const late = openSide()
    for (const side of [early, late]) {
      render(() => <div class="y" style={{ width: 10, height: 10 }} />, side.popup.document.body as unknown as Element)
      await new Promise((resolve) => setTimeout(resolve, 0))
      side.renderer.flush()
      expect(opacity(side.popup.document.body.querySelector(".y") as HTMLElement)).toBe("0.5")
    }
    updateStyle("a.css", ".y { opacity: 0.25 }")
    for (const side of [early, late]) {
      side.renderer.flush()
      expect(opacity(side.popup.document.body.querySelector(".y") as HTMLElement)).toBe("0.25")
    }
    clearImportedStyles()
    for (const side of [early, late]) {
      side.renderer.flush()
      expect(opacity(side.popup.document.body.querySelector(".y") as HTMLElement)).toBe("1")
    }
  })
})
