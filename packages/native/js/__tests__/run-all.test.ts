import { describe, expect, it } from "vitest"
import { runAll, runSteps, runThenAlways, throwThenAlways } from "../run-all.js"

describe("runAll", () => {
  it("runs every item and returns when none throws", () => {
    const seen: number[] = []
    runAll([1, 2, 3], (item) => seen.push(item), "failed")
    expect(seen).toEqual([1, 2, 3])
  })

  it("runs the items after a throw and rethrows the one error as it was", () => {
    const boom = new Error("boom")
    const seen: number[] = []
    expect(() =>
      runAll([1, 2, 3], (item) => {
        seen.push(item)
        if (item === 2) throw boom
      }, "failed")
    ).toThrow(boom)
    expect(seen).toEqual([1, 2, 3])
  })

  it("rethrows several errors as an AggregateError in order", () => {
    const first = new Error("first")
    const second = new Error("second")
    let caught: unknown
    try {
      runAll([first, second], (error) => {
        throw error
      }, "failed")
    } catch (error) {
      caught = error
    }
    expect(caught).toBeInstanceOf(AggregateError)
    expect((caught as AggregateError).errors).toEqual([first, second])
    expect((caught as AggregateError).message).toBe("failed")
  })
})

describe("runSteps", () => {
  it("runs the steps after a throw", () => {
    const seen: string[] = []
    const boom = new Error("boom")
    expect(() =>
      runSteps([
        () => {
          throw boom
        },
        () => seen.push("second"),
      ], "failed")
    ).toThrow(boom)
    expect(seen).toEqual(["second"])
  })
})

describe("runThenAlways", () => {
  it("returns the body's value after running after", () => {
    const seen: string[] = []
    const value = runThenAlways(() => {
      seen.push("body")
      return 7
    }, () => seen.push("after"), "failed")
    expect(value).toBe(7)
    expect(seen).toEqual(["body", "after"])
  })

  it("runs after when the body throws and rethrows the body's error alone", () => {
    const boom = new Error("boom")
    let ran = false
    expect(() =>
      runThenAlways(() => {
        throw boom
      }, () => {
        ran = true
      }, "failed")
    ).toThrow(boom)
    expect(ran).toBe(true)
  })

  it("throws the error of after when the body returned", () => {
    const boom = new Error("boom")
    expect(() =>
      runThenAlways(() => 1, () => {
        throw boom
      }, "failed")
    ).toThrow(boom)
  })

  it("keeps both errors when the body and after throw", () => {
    const first = new Error("first")
    const second = new Error("second")
    let caught: unknown
    try {
      runThenAlways(() => {
        throw first
      }, () => {
        throw second
      }, "failed")
    } catch (error) {
      caught = error
    }
    expect((caught as AggregateError).errors).toEqual([first, second])
  })
})

describe("throwThenAlways", () => {
  it("runs after and throws the error alone when after does not throw", () => {
    const boom = new Error("boom")
    let ran = false
    expect(() => throwThenAlways(boom, () => {
      ran = true
    })).toThrow(boom)
    expect(ran).toBe(true)
  })

  it("throws an AggregateError with the error's message and the error first when after throws too", () => {
    const first = new Error("first")
    const second = new Error("second")
    let caught: unknown
    try {
      throwThenAlways(first, () => {
        throw second
      })
    } catch (error) {
      caught = error
    }
    expect(caught).toBeInstanceOf(AggregateError)
    expect((caught as AggregateError).message).toBe("first")
    expect((caught as AggregateError).errors).toEqual([first, second])
  })

  it("flattens the AggregateErrors of the error and of after", () => {
    const original = new Error("original")
    const inner = new Error("inner")
    const a = new Error("a")
    const b = new Error("b")
    let caught: unknown
    try {
      throwThenAlways(new AggregateError([original, inner], "original"), () => {
        throw new AggregateError([a, b], "releasing failed")
      })
    } catch (error) {
      caught = error
    }
    expect((caught as AggregateError).message).toBe("original")
    expect((caught as AggregateError).errors).toEqual([original, inner, a, b])
  })

  it("flattens AggregateErrors nested more than one level", () => {
    const original = new Error("original")
    const a = new Error("a")
    const b = new Error("b")
    const c = new Error("c")
    let caught: unknown
    try {
      throwThenAlways(new AggregateError([original, new AggregateError([a, new AggregateError([b], "deep")], "mid")], "original"), () => {
        throw new AggregateError([new AggregateError([c], "mid")], "releasing failed")
      })
    } catch (error) {
      caught = error
    }
    expect((caught as AggregateError).errors).toEqual([original, a, b, c])
  })

  it("names a thrown value that is not an Error by its text", () => {
    let caught: unknown
    try {
      throwThenAlways("plain", () => {
        throw new Error("second")
      })
    } catch (error) {
      caught = error
    }
    expect((caught as AggregateError).message).toBe("plain")
    expect((caught as AggregateError).errors[0]).toBe("plain")
  })
})
