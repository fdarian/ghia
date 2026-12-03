import { createSignal } from "solid-js"
import { describe, expect, it } from "vitest"
import { createTestRoot, hasNativeTestRenderer } from "../testing.js"
import type { HostElement } from "../host.js"

describe.skipIf(!hasNativeTestRenderer)("Solid text controls", () => {
  it("selects with select() and setSelectionRange() through the element", () => {
    let field!: HostElement
    const [text, setText] = createSignal("hello")
    const app = createTestRoot()
    app.render(() => (
      <input
        ref={field}
        testId="field"
        value={text()}
        style={{ width: 300, height: 40 }}
        onInput={(event) => setText(event.value ?? "")}
      />
    ))
    expect([field.selectionStart, field.selectionEnd]).toEqual([5, 5])

    field.select()
    expect([field.selectionStart, field.selectionEnd, field.selectionDirection]).toEqual([
      0,
      5,
      "none",
    ])

    field.setSelectionRange(1, 4, "backward")
    expect([field.selectionStart, field.selectionEnd, field.selectionDirection]).toEqual([
      1,
      4,
      "backward",
    ])

    app.renderer.nativeSimulateKeystrokes(field.nativeId, "Shift+J")
    expect(text()).toBe("hJo")
  })

  it("has no selection on an input that draws no text: null reads, select() does nothing, setSelectionRange() throws", () => {
    for (const type of ["checkbox", "radio", "range", "hidden", "email", "number", "date", "color", "button", "file", " Radio ", "EMAIL"] as const) {
      let field!: HostElement
      const app = createTestRoot()
      app.render(() => <input type={type} ref={field} style={{ width: 20, height: 20 }} />)
      expect([field.selectionStart, field.selectionEnd, field.selectionDirection]).toEqual([null, null, null])
      field.select()
      expect(() => field.setSelectionRange(0, 1)).toThrow(expect.objectContaining({ name: "InvalidStateError" }))
      app.unmount()
    }
  })

  it("select() on email and number selects all the text although they have no selectionStart", () => {
    for (const [type, typed, expected] of [["email", "x", "x"], ["number", "7", "7"]] as const) {
      let field!: HostElement
      const app = createTestRoot()
      app.render(() => <input type={type} value="123" ref={field} style={{ width: 100, height: 20 }} />)
      field.select()
      expect([field.selectionStart, field.selectionEnd]).toEqual([null, null])
      app.renderer.nativeSimulateKeystrokes(field.nativeId, typed)
      expect([type, field.value]).toEqual([type, expected])
      app.unmount()
    }
  })

  it("has a selection on text, search, url, tel and password, however the type is spelled, and on an unknown type", () => {
    for (const type of ["text", "search", "url", "tel", "password", " Search ", "TEXT", "nonsense", undefined]) {
      let field!: HostElement
      const app = createTestRoot()
      app.render(() => <input type={type} value="hello" ref={field} style={{ width: 100, height: 20 }} />)
      field.setSelectionRange(1, 3, "backward")
      expect([field.selectionStart, field.selectionEnd, field.selectionDirection]).toEqual([1, 3, "backward"])
      app.unmount()
    }
    let area!: HostElement
    const app = createTestRoot()
    app.render(() => <textarea value="hello" ref={area} style={{ width: 100, height: 40 }} />)
    area.setSelectionRange(1, 3)
    expect([area.selectionStart, area.selectionEnd]).toEqual([1, 3])
    app.unmount()
  })

  it("selects on focus", () => {
    let field!: HostElement
    const app = createTestRoot()
    app.render(() => (
      <input
        ref={field}
        value="hello"
        style={{ width: 300, height: 40 }}
        onFocus={() => field.select()}
      />
    ))
    app.renderer.focusElement(field.nativeId)
    expect([field.selectionStart, field.selectionEnd]).toEqual([0, 5])
  })

  it("rejects the selection API on other elements", () => {
    let box!: HostElement
    const app = createTestRoot()
    app.render(() => <div ref={box} style={{ width: 10, height: 10 }} />)
    expect(() => box.select()).toThrow("only valid on <input> and <textarea>")
  })

  it("takes writes to selectionStart, selectionEnd and selectionDirection on a mounted input", () => {
    let field!: HostElement
    const app = createTestRoot()
    app.render(() => <input ref={field} value="hello" style={{ width: 300, height: 40 }} />)

    field.setSelectionRange(1, 3, "backward")
    field.selectionStart = 2
    expect([field.selectionStart, field.selectionEnd, field.selectionDirection]).toEqual([2, 3, "backward"])
    field.selectionStart = 4
    expect([field.selectionStart, field.selectionEnd]).toEqual([4, 4])
    field.setSelectionRange(3, 4, "backward")
    field.selectionEnd = 5
    expect([field.selectionStart, field.selectionEnd, field.selectionDirection]).toEqual([3, 5, "backward"])
    field.selectionEnd = 1
    expect([field.selectionStart, field.selectionEnd]).toEqual([1, 1])
    field.setSelectionRange(1, 3)
    field.selectionDirection = "forward"
    expect(field.selectionDirection).toBe("forward")
  })

  it("keeps a disabled input out of focus and editing", () => {
    let field!: HostElement
    const [disabled, setDisabled] = createSignal(true)
    const [text, setText] = createSignal("locked")
    const app = createTestRoot()
    app.render(() => (
      <input
        ref={field}
        disabled={disabled()}
        value={text()}
        style={{ width: 300, height: 40 }}
        onInput={(event) => setText(event.value ?? "")}
      />
    ))
    app.renderer.focusElement(field.nativeId)
    expect(app.renderer.getFocusedElementId()).toBeNull()
    app.renderer.simulateKeystrokes("x")
    expect(text()).toBe("locked")

    app.flushSync(() => setDisabled(false))
    app.renderer.focusElement(field.nativeId)
    expect(app.renderer.getFocusedElementId()).toBe(field.nativeId)
    app.renderer.simulateKeystrokes("x")
    expect(text()).toBe("lockedx")
  })

  it("steps a number input up to max", () => {
    const [text, setText] = createSignal("1")
    let field!: HostElement
    const app = createTestRoot()
    app.render(() => (
      <input
        ref={field}
        type="number"
        max={2}
        value={text()}
        style={{ width: 300, height: 40 }}
        onInput={(event) => setText(event.value ?? "")}
      />
    ))
    app.renderer.nativeSimulateKeystrokes(field.nativeId, "ArrowUp ArrowUp")
    expect(text()).toBe("2")
  })
})
