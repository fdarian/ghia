/**
 * Members of an element its root's unmount released (code kept it): it has no window, and answers as an element
 * that is not in a document. The React test of the same name pins the same answers.
 */
import { createSignal } from "solid-js"
import { describe, expect, it } from "vitest"
import { createTestRoot, hasNativeTestRenderer } from "../testing.js"

type Kept = { input: HTMLInputElement; div: HTMLElement; img: HTMLImageElement; form: HTMLFormElement }

function keepPastUnmount(): Kept {
  const kept: Partial<Kept> = {}
  const app = createTestRoot({ width: 200, height: 100 })
  app.render(() => (
    <div ref={(value: HTMLElement) => (kept.div = value)} style={{ width: 80, height: 24 }}>
      <input ref={(value: HTMLInputElement) => (kept.input = value)} value="hello" readOnly />
      <img ref={(value: HTMLImageElement) => (kept.img = value)} />
      <form ref={(value: HTMLFormElement) => (kept.form = value)} />
    </div>
  ))
  app.unmount()
  if (kept.input === undefined || kept.div === undefined || kept.img === undefined || kept.form === undefined) throw new Error("A ref was not called")
  return kept as Kept
}

describe.skipIf(!hasNativeTestRenderer)("an element in no window", () => {
  it("keeps the selection of a text control in JS, as one that was never mounted does", () => {
    const kept = keepPastUnmount()

    expect([kept.input.selectionStart, kept.input.selectionEnd, kept.input.selectionDirection]).toEqual([5, 5, "none"])
    kept.input.select()
    expect([kept.input.selectionStart, kept.input.selectionEnd]).toEqual([0, 5])
    kept.input.setSelectionRange(1, 3, "backward")
    expect([kept.input.selectionStart, kept.input.selectionEnd, kept.input.selectionDirection]).toEqual([1, 3, "backward"])
  })

  it("takes writes to selectionStart, selectionEnd and selectionDirection", () => {
    const kept = keepPastUnmount()

    kept.input.setSelectionRange(1, 3, "backward")
    kept.input.selectionStart = 2
    expect([kept.input.selectionStart, kept.input.selectionEnd, kept.input.selectionDirection]).toEqual([2, 3, "backward"])
    kept.input.selectionEnd = 4
    expect([kept.input.selectionStart, kept.input.selectionEnd]).toEqual([2, 4])
    kept.input.selectionStart = 5
    expect([kept.input.selectionStart, kept.input.selectionEnd]).toEqual([5, 5])
    kept.input.selectionDirection = "forward"
    expect(kept.input.selectionDirection).toBe("forward")
  })

  it("takes writes to the selection of an input document.createElement made", () => {
    const input = document.createElement("input")
    input.value = "hello"
    input.selectionStart = 1
    input.selectionEnd = 3
    expect([input.selectionStart, input.selectionEnd]).toEqual([1, 3])
    input.selectionDirection = "backward"
    expect(input.selectionDirection).toBe("backward")
    input.type = "number"
    expect(() => (input.selectionStart = 0)).toThrow(expect.objectContaining({ name: "InvalidStateError" }))
  })

  it("has no animations and no pointer capture", () => {
    const kept = keepPastUnmount()

    expect(kept.div.getAnimations()).toEqual([])
    expect(kept.div.hasPointerCapture(1)).toBe(false)
  })

  it("refuses the members that need a native element", () => {
    const kept = keepPastUnmount()

    expect(() => kept.div.setPointerCapture(1)).toThrow()
    expect(() => kept.div.releasePointerCapture(1)).toThrow()
    expect(() => kept.div.requestPointerLock()).toThrow()
    expect(() => kept.div.animate({ opacity: [0, 1] }, 100)).toThrow()
    expect(() => kept.form.requestSubmit()).toThrow()
  })

  it("ignores an image written to it", () => {
    const kept = keepPastUnmount()

    expect(() => (kept.img as unknown as { setImage(bytes: Uint8Array): void }).setImage(new Uint8Array([1]))).not.toThrow()
    expect(() => (kept.img as unknown as { setImagePixels(width: number, height: number, pixels: Uint8Array): void }).setImagePixels(1, 1, new Uint8Array(4))).not.toThrow()
  })

  it("ignores an image written to after it was removed while its root lives", () => {
    let img: HTMLImageElement | undefined
    const [shown, setShown] = createSignal(true)
    const app = createTestRoot({ width: 200, height: 100 })
    app.render(() => (
      <div style={{ width: 80, height: 24 }}>
        {shown() ? <img ref={(value: HTMLImageElement) => (img = value)} /> : null}
      </div>
    ))
    app.flushSync(() => setShown(false))
    app.renderer.flush()
    if (img === undefined) throw new Error("The ref was not called")
    const removed = img as unknown as {
      setImage(bytes: Uint8Array): void
      setImagePixels(width: number, height: number, pixels: Uint8Array): void
    }

    expect(() => removed.setImage(new Uint8Array([1]))).not.toThrow()
    expect(() => removed.setImagePixels(1, 1, new Uint8Array(4))).not.toThrow()
    app.unmount()
  })
})
