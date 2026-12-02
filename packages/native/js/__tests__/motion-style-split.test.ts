import { describe, expect, it } from "vitest"
import { motionValue } from "../host.js"
import { hasMotionValue, splitMotionStyle } from "../motion-bindings.js"

describe("splitMotionStyle", () => {
  it("hands back a style with no motion value as it is", () => {
    const style = { width: 1, color: "red" }
    expect(hasMotionValue(style)).toBe(false)
    const split = splitMotionStyle(style)
    expect(split.style).toBe(style)
    expect(split.motionValues).toBeUndefined()
  })

  it("takes no style for none", () => {
    expect(hasMotionValue(undefined)).toBe(false)
    expect(hasMotionValue(null)).toBe(false)
    expect(splitMotionStyle(null)).toEqual({ style: undefined, motionValues: undefined })
  })

  it("parts the motion values from the plain entries, in order", () => {
    const x = motionValue(0)
    const style = { width: 1, x, color: "red" }
    expect(hasMotionValue(style)).toBe(true)
    const split = splitMotionStyle(style)
    expect(Object.keys(split.style ?? {})).toEqual(["width", "color"])
    expect(split.motionValues).toEqual({ x })
  })

  it("counts only own keys, as Object.keys did", () => {
    const style = Object.create({ x: motionValue(0) }, { width: { value: 1, enumerable: true } })
    expect(hasMotionValue(style)).toBe(false)
    const split = splitMotionStyle(style)
    expect(split.style).toBe(style)
    expect(split.motionValues).toBeUndefined()
  })
})
