/**
 * `<html>` scrolls the document, and `<body>` hands it its overflow and background (CSS Overflow 3, CSS Backgrounds 3), as
 * Chrome does. Every test runs under the retention verifier: the root reads the body's style, and the body reads the root's.
 */
import { mkdtempSync, readFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { inflateSync } from "node:zlib"
import { describe, expect, it } from "vitest"
import { TestRenderer, encodeWireBatchForTest, hasNativeTestRenderer } from "../testing.js"

type Op = unknown[]
type Style = Record<string, unknown>

const HTML = 1
const BODY = 3
const FIXED = 20

const box = (id: number, height: number, color: string, style: Style = {}): Op[] => [
  ["createElement", id, "div"],
  ["appendChild", BODY, id],
  ["setStyle", id, { height, flexShrink: 0, backgroundColor: color, ...style }],
]

// Three boxes of 400 px: the third starts at 800.
const tall = (): Op[] => [...box(10, 400, "#cc3333"), ...box(11, 400, "#33cc33"), ...box(12, 400, "#3333cc")]

function mount(html: Style, body: Style, content: Op[], verify = true) {
  const renderer = new TestRenderer({ width: 400, height: 400 })
  renderer.clockPause()
  renderer.setRetainPlanning(true)
  renderer.setRetainEnabled(true)
  renderer.setRetainVerify(verify)
  renderer.setScrollbarStyle("overlay")
  renderer.setPatchEnabled(true)
  renderer.applyBatch(
    encodeWireBatchForTest([
      ["createElement", HTML, "html"],
      ["setRoot", HTML],
      ["setStyle", HTML, html],
      ["createElement", 2, "head"],
      ["appendChild", HTML, 2],
      ["createElement", BODY, "body"],
      ["appendChild", HTML, BODY],
      ["setStyle", BODY, body],
      ...content,
    ])
  )
  for (let frame = 0; frame < 3; frame++) renderer.flush()
  return renderer
}

const apply = (renderer: TestRenderer, ops: Op[]) => {
  renderer.applyBatch(encodeWireBatchForTest(ops))
  renderer.flush()
  renderer.flush()
}

const metrics = (renderer: TestRenderer, id = HTML) => {
  const read = renderer.getScrollMetrics(id)
  if (!read) throw new Error(`${id} has no scroll metrics`)
  return { scrollTop: read[1], scrollHeight: read[3], clientHeight: read[5] }
}

const offset = (renderer: TestRenderer, id = HTML) => renderer.getScrollOffset(id)?.[1] ?? 0
const top = (renderer: TestRenderer, id: number) => renderer.getElementBounds(id)?.y

const computed = (renderer: TestRenderer, id: number, property: string) => {
  const pairs = renderer.getComputedStyle(id, null)
  if (!pairs) throw new Error(`${id} is not in the document`)
  for (let at = 0; at < pairs.length; at += 2) if (pairs[at] === property) return pairs[at + 1]
  throw new Error(`no ${property}`)
}

/**
 * The colour, as hex, of the window pixel (x, y) in a screenshot. Reads 8-bit RGB or RGBA PNGs without interlacing.
 * `captureScreenshot` refreshes the window and builds the frame whole, which hides what a frame that patched or replayed left
 * out; `shown` reads the frame that was drawn last as it is (`captureShownFrame`).
 */
function colourAt(renderer: TestRenderer, x: number, y: number, shown = false): string {
  const path = join(mkdtempSync(join(tmpdir(), "viewport-shot-")), "shot.png")
  if (shown) renderer.captureShownFrame(path)
  else renderer.captureScreenshot(path)
  const png = readFileSync(path)
  const width = png.readUInt32BE(16)
  const channels = png[25] === 6 ? 4 : 3
  const idat: Buffer[] = []
  for (let at = 8; at < png.length; ) {
    const length = png.readUInt32BE(at)
    if (png.toString("latin1", at + 4, at + 8) === "IDAT") idat.push(png.subarray(at + 8, at + 8 + length))
    at += 12 + length
  }
  const raw = inflateSync(Buffer.concat(idat))
  const stride = width * channels
  const rows: Buffer[] = []
  for (let row = 0; row * (stride + 1) < raw.length; row++) {
    const line = Buffer.from(raw.subarray(row * (stride + 1) + 1, (row + 1) * (stride + 1)))
    const filter = raw[row * (stride + 1)]
    const above = rows[row - 1] ?? Buffer.alloc(stride)
    for (let i = 0; i < stride; i++) {
      const left = i >= channels ? line[i - channels] : 0
      const up = above[i]
      const upLeft = i >= channels ? above[i - channels] : 0
      const estimate = left + up - upLeft
      const distances = [Math.abs(estimate - left), Math.abs(estimate - up), Math.abs(estimate - upLeft)]
      const paeth = [left, up, upLeft][distances.indexOf(Math.min(...distances))]
      line[i] = (line[i] + [0, left, up, (left + up) >> 1, paeth][filter]) & 255
    }
    rows.push(line)
  }
  const scale = width / 400
  return rows[Math.round(y * scale)].subarray(Math.round(x * scale) * channels).subarray(0, 3).toString("hex")
}

/** Whether two colours, as hex, differ by at most `by` in every channel. */
const near = (a: string, b: string, by = 2) =>
  [0, 2, 4].every((at) => Math.abs(Number.parseInt(a.slice(at, at + 2), 16) - Number.parseInt(b.slice(at, at + 2), 16)) <= by)

const noMismatches = (renderer: TestRenderer) => expect(renderer.getRetainedCounters().mismatches).toBe(0)

describe.skipIf(!hasNativeTestRenderer)("the document scrolls through <html>", () => {
  it("scrolls html when the body's content is taller than the window, and moves what is in the body", () => {
    const renderer = mount({}, {}, tall())
    expect(metrics(renderer)).toEqual({ scrollTop: 0, scrollHeight: 1200, clientHeight: 400 })
    expect(top(renderer, 12)).toBe(800)
    renderer.scrollTo(HTML, undefined, 300)
    renderer.flush()
    expect(offset(renderer)).toBe(300)
    expect(top(renderer, 12)).toBe(500)
    expect(top(renderer, 10)).toBe(-300)
    // The root's own box is the window, and does not move with what it scrolls.
    expect(renderer.getElementBounds(HTML)?.y).toBe(0)
    noMismatches(renderer)
    renderer.dispose()
  })

  it("has no range and nothing to scroll when the content fits", () => {
    const renderer = mount({}, {}, [...box(10, 100, "#cc3333"), ...box(11, 100, "#33cc33")])
    expect(metrics(renderer)).toEqual({ scrollTop: 0, scrollHeight: 400, clientHeight: 400 })
    renderer.nativeSimulateScrollWheel(200, 200, 0, 80)
    renderer.flush()
    expect(offset(renderer)).toBe(0)
    renderer.scrollTo(HTML, undefined, 50)
    renderer.flush()
    expect(offset(renderer)).toBe(0)
    noMismatches(renderer)
    renderer.dispose()
  })

  it("starts to scroll when content that fitted grows past the window, after frames that had nothing to do", () => {
    const renderer = mount({}, {}, [...box(10, 100, "#cc3333"), ...box(11, 100, "#33cc33")])
    for (let frame = 0; frame < 4; frame++) renderer.flush()
    renderer.nativeSimulateScrollWheel(200, 200, 0, 80)
    renderer.flush()
    expect(offset(renderer)).toBe(0)
    apply(renderer, [["setStyle", 10, { height: 1200, flexShrink: 0, backgroundColor: "#cc3333" }]])
    expect(metrics(renderer)).toEqual({ scrollTop: 0, scrollHeight: 1300, clientHeight: 400 })
    renderer.nativeSimulateScrollWheel(200, 200, 0, 90)
    renderer.flush()
    expect(offset(renderer)).toBeGreaterThan(0)
    expect(top(renderer, 11)).toBeLessThan(1200)
    noMismatches(renderer)
    renderer.dispose()
  })

  it("starts to scroll when the window shrinks under content that fitted", () => {
    const renderer = mount({}, {}, [...box(10, 300, "#cc3333")])
    for (let frame = 0; frame < 4; frame++) renderer.flush()
    expect(metrics(renderer).scrollHeight).toBe(400)
    renderer.setWindowSize(400, 200)
    renderer.flush()
    renderer.flush()
    expect(metrics(renderer)).toEqual({ scrollTop: 0, scrollHeight: 300, clientHeight: 200 })
    renderer.nativeSimulateScrollWheel(200, 100, 0, 60)
    renderer.flush()
    expect(offset(renderer)).toBeGreaterThan(0)
    noMismatches(renderer)
    renderer.dispose()
  })

  it("scrolls on the wheel over the window", () => {
    const renderer = mount({}, {}, tall())
    renderer.nativeSimulateScrollWheel(200, 200, 0, 90)
    renderer.flush()
    expect(offset(renderer)).toBeGreaterThan(0)
    expect(top(renderer, 10)).toBeLessThan(0)
    noMismatches(renderer)
    renderer.dispose()
  })

  it("scrolls on scrollIntoView of a deep child", () => {
    const renderer = mount({}, {}, [...tall(), ...box(13, 400, "#cccc33")])
    renderer.scrollIntoView(12, "start")
    renderer.flush()
    expect(offset(renderer)).toBe(800)
    expect(top(renderer, 12)).toBe(0)
    noMismatches(renderer)
    renderer.dispose()
  })

  it("leaves a fixed box where it is while the document scrolls", () => {
    const fixed: Op[] = [
      ["createElement", FIXED, "div"],
      ["appendChild", BODY, FIXED],
      ["setStyle", FIXED, { position: "fixed", top: 10, left: 10, width: 20, height: 20, backgroundColor: "#000000" }],
    ]
    const renderer = mount({}, {}, [...tall(), ...fixed])
    expect(top(renderer, FIXED)).toBe(10)
    renderer.scrollTo(HTML, undefined, 250)
    renderer.flush()
    expect(offset(renderer)).toBe(250)
    expect(top(renderer, FIXED)).toBe(10)
    noMismatches(renderer)
    renderer.dispose()
  })
})

describe.skipIf(!hasNativeTestRenderer)("overflow propagates from the body to the viewport", () => {
  it("makes body { overflow: hidden } a viewport only code scrolls, and the body clips nothing", () => {
    const renderer = mount({}, { overflow: "hidden" }, tall())
    // The body's value went to the viewport, so the body is `visible` and the content reaches the viewport's range.
    expect(metrics(renderer).scrollHeight).toBe(1200)
    renderer.nativeSimulateScrollWheel(200, 200, 0, 90)
    renderer.flush()
    expect(offset(renderer)).toBe(0)
    renderer.scrollTo(HTML, undefined, 300)
    renderer.flush()
    expect(offset(renderer)).toBe(300)
    expect(top(renderer, 12)).toBe(500)
    // The computed values are what was written.
    expect(computed(renderer, BODY, "overflow")).toBe("hidden")
    expect(computed(renderer, HTML, "overflow")).toBe("visible")
    noMismatches(renderer)
    renderer.dispose()
  })

  it("lets html { overflow: hidden } win over the body, which then scrolls on its own", () => {
    const renderer = mount({ overflow: "hidden" }, { overflow: "auto" }, tall())
    // The body keeps its own `auto` and is the scroller of its content: the viewport has no range.
    expect(metrics(renderer, HTML).scrollHeight).toBe(400)
    expect(metrics(renderer, BODY).scrollHeight).toBe(1200)
    renderer.nativeSimulateScrollWheel(200, 200, 0, 90)
    renderer.flush()
    expect(offset(renderer, HTML)).toBe(0)
    expect(offset(renderer, BODY)).toBeGreaterThan(0)
    noMismatches(renderer)
    renderer.dispose()
  })

  it("takes html { overflow: hidden } as a viewport only code scrolls", () => {
    const renderer = mount({ overflow: "hidden" }, {}, tall())
    renderer.nativeSimulateScrollWheel(200, 200, 0, 90)
    renderer.flush()
    expect(offset(renderer)).toBe(0)
    renderer.scrollTo(HTML, undefined, 100)
    renderer.flush()
    expect(offset(renderer)).toBe(100)
    noMismatches(renderer)
    renderer.dispose()
  })

  it("follows a change of the root's overflow, which the body was built under", () => {
    const renderer = mount({}, { overflow: "auto" }, tall())
    // The body gave `auto` to the viewport: it does not scroll its own content and the viewport does.
    expect(metrics(renderer, HTML).scrollHeight).toBe(1200)
    expect(metrics(renderer, BODY).scrollHeight).toBe(400)
    apply(renderer, [["setStyle", HTML, { overflow: "hidden" }]])
    // Now the body keeps its `auto`, and clips and scrolls its content.
    expect(metrics(renderer, HTML).scrollHeight).toBe(400)
    expect(metrics(renderer, BODY).scrollHeight).toBe(1200)
    apply(renderer, [["setStyle", HTML, {}]])
    expect(metrics(renderer, HTML).scrollHeight).toBe(1200)
    noMismatches(renderer)
    renderer.dispose()
  })

  it("follows a change of the body's overflow", () => {
    const renderer = mount({}, {}, tall())
    renderer.nativeSimulateScrollWheel(200, 200, 0, 90)
    renderer.flush()
    expect(offset(renderer)).toBeGreaterThan(0)
    renderer.scrollTo(HTML, undefined, 0)
    renderer.flush()
    apply(renderer, [["setStyle", BODY, { overflow: "hidden" }]])
    renderer.nativeSimulateScrollWheel(200, 200, 0, 90)
    renderer.flush()
    expect(offset(renderer)).toBe(0)
    noMismatches(renderer)
    renderer.dispose()
  })
  it("takes the overflow of the body through a var(), as getComputedStyle resolves it", () => {
    const renderer = mount({ "--lock": "hidden" }, { overflow: "var(--lock)" }, tall())
    expect(metrics(renderer).scrollHeight).toBe(1200)
    renderer.nativeSimulateScrollWheel(200, 200, 0, 90)
    renderer.flush()
    expect(offset(renderer)).toBe(0)
    renderer.scrollTo(HTML, undefined, 300)
    renderer.flush()
    expect(offset(renderer)).toBe(300)
    // The body gave its value to the viewport, and clips nothing.
    expect(top(renderer, 12)).toBe(500)
    noMismatches(renderer)
    renderer.dispose()
  })

  it("takes the overflow a pointer state of the body gives it", () => {
    const renderer = mount({}, { hover: { overflow: "hidden" } }, tall())
    renderer.nativeSimulateMouseMove(200, 200)
    renderer.flush()
    renderer.nativeSimulateScrollWheel(200, 200, 0, 90)
    renderer.flush()
    expect(offset(renderer)).toBe(0)
    renderer.nativeSimulateMouseMove(-10, -10)
    renderer.flush()
    renderer.nativeSimulateScrollWheel(200, 200, 0, 90)
    renderer.flush()
    expect(offset(renderer)).toBeGreaterThan(0)
    noMismatches(renderer)
    renderer.dispose()
  })

  it("takes the overflow of an @container block of the body, which the root is the container of", () => {
    const body = { "@container": { "(min-width: 300px)": { overflow: "hidden" } } }
    const renderer = mount({ containerType: "inline-size" }, body, tall())
    renderer.nativeSimulateScrollWheel(200, 200, 0, 90)
    renderer.flush()
    expect(offset(renderer)).toBe(0)
    renderer.setWindowSize(200, 400)
    renderer.flush()
    renderer.flush()
    renderer.nativeSimulateScrollWheel(100, 200, 0, 90)
    renderer.flush()
    expect(offset(renderer)).toBeGreaterThan(0)
    noMismatches(renderer)
    renderer.dispose()
  })
})

describe.skipIf(!hasNativeTestRenderer)("the background of the body is the canvas", () => {
  const half = "rgb(255 0 0 / 0.5)"
  const at = [200, 200] as const

  it("paints it once, as the root would have painted it", () => {
    const bare = mount({}, {}, [])
    const red = mount({}, { backgroundColor: "#ff0000" }, [])
    const body = mount({}, { backgroundColor: half }, [])
    const root = mount({ backgroundColor: half }, {}, [])
    const both = mount({ backgroundColor: "#0000ff" }, { backgroundColor: half }, [])
    const [base, full] = [colourAt(bare, ...at), colourAt(red, ...at)]
    expect(full).toBe("ff0000")
    // Half red over what is behind the window, once: painted twice it would be three quarters.
    const mix = (amount: number) =>
      [0, 2, 4]
        .map((channel) => {
          const [from, to] = [Number.parseInt(base.slice(channel, channel + 2), 16), Number.parseInt(full.slice(channel, channel + 2), 16)]
          return Math.round(from + (to - from) * amount).toString(16).padStart(2, "0")
        })
        .join("")
    const fromBody = colourAt(body, ...at)
    expect(near(fromBody, mix(0.5), 3)).toBe(true)
    expect(near(fromBody, mix(0.75), 20)).toBe(false)
    expect(colourAt(root, ...at)).toBe(fromBody)
    // An html with a background of its own keeps it, and the body paints its own over it.
    expect(colourAt(both, ...at)).not.toBe(fromBody)
    noMismatches(body)
    for (const renderer of [bare, red, body, root, both]) renderer.dispose()
  })

  // CSS paints the canvas under the root stacking context, so a descendant with a negative z-index is above it (and below what is in
  // flow): a Chrome page with `body { background: #f00 }` and a `z-index: -1` box shows the box.
  describe("under a descendant of a negative z-index", () => {
    const BEHIND = 30
    const behind = (): Op[] => [
      ["createElement", BEHIND, "div"],
      ["appendChild", BODY, BEHIND],
      ["setStyle", BEHIND, { position: "absolute", left: 50, top: 50, width: 100, height: 100, zIndex: -1, backgroundColor: "#0000ff" }],
    ]
    const inside = [100, 100] as const
    const outside = [300, 300] as const

    it.each([
      ["the body", {}, { backgroundColor: "#ff0000" }],
      ["the root", { backgroundColor: "#ff0000" }, {}],
    ])("shows it above the color of %s", (_, html, body) => {
      const renderer = mount(html, body, behind())
      expect(colourAt(renderer, ...inside)).toBe("0000ff")
      expect(colourAt(renderer, ...outside)).toBe("ff0000")
      noMismatches(renderer)
      renderer.dispose()
    })

    it("shows it above the color of the body when the document is scrolled", () => {
      const renderer = mount({}, { backgroundColor: "#ff0000" }, [...box(10, 400, "transparent"), ...box(11, 400, "transparent"), ...behind()])
      renderer.scrollTo(HTML, undefined, 20)
      renderer.flush()
      renderer.flush()
      expect(colourAt(renderer, 100, 80)).toBe("0000ff")
      expect(colourAt(renderer, ...outside)).toBe("ff0000")
      noMismatches(renderer)
      renderer.dispose()
    })

    it.each([
      ["the body", {}, { backgroundImage: "linear-gradient(#ff0000, #ff0000)" }],
      ["the root's own", { backgroundImage: "linear-gradient(#ff0000, #ff0000)" }, {}],
    ])("shows it above a layer of %s", (_, html, body) => {
      const renderer = mount(html, body, behind())
      expect(colourAt(renderer, ...inside)).toBe("0000ff")
      expect(colourAt(renderer, ...outside)).toBe("ff0000")
      renderer.dispose()
    })
  })

  it("leaves the computed backgrounds as written", () => {
    const renderer = mount({}, { backgroundColor: "#ff0000" }, [])
    expect(computed(renderer, BODY, "background-color")).toBe("rgb(255, 0, 0)")
    expect(computed(renderer, HTML, "background-color")).toBe("rgba(0, 0, 0, 0)")
    renderer.dispose()
  })

  it("paints a gradient of the body over the whole window, which is its tile at the start of the document", () => {
    const renderer = mount({}, { backgroundImage: "linear-gradient(#ff0000, #0000ff)", height: 100 }, [])
    // The body is 100 px high, and the canvas is the window: the gradient is sized by the root, as in Chrome, so the window runs
    // from red at its top to blue at its bottom, and nothing of it is the gradient of a body of 100 px.
    const channels = (colour: string) => [0, 2, 4].map((at) => Number.parseInt(colour.slice(at, at + 2), 16))
    const [upper, middle, lower] = [20, 200, 380].map((y) => channels(colourAt(renderer, 200, y)))
    expect(upper[0]).toBeGreaterThan(220)
    expect(upper[2]).toBeLessThan(40)
    expect(lower[0]).toBeLessThan(40)
    expect(lower[2]).toBeGreaterThan(220)
    expect(Math.abs(middle[0] - middle[2])).toBeLessThan(30)
    renderer.dispose()
  })

  // Read from the frame drawn last (`captureShownFrame`): a screenshot builds the frame whole and shows a canvas a frame behind right.
  it.each([
    ["the body", {}, { backgroundImage: "linear-gradient(#ff0000, #0000ff)" }],
    ["the root's own", { backgroundImage: "linear-gradient(#ff0000, #0000ff)" }, {}],
  ])("scrolls a gradient of %s with the document and repeats it, a tile of the window each", (_, html, body) => {
    const transparent = [...box(10, 400, "transparent"), ...box(11, 400, "transparent"), ...box(12, 400, "transparent")]
    const renderer = mount(html, body, transparent, false)
    renderer.setInlineDraws(false)
    renderer.drawFrame()
    const sample = (y: number) => colourAt(renderer, 200, y, true)
    const [start, below] = [sample(20), sample(220)]
    expect(near(start, below, 40)).toBe(false)
    const scrollTo = (top: number) => {
      renderer.scrollTo(HTML, undefined, top)
      renderer.drawFrame()
      renderer.drawFrame()
    }
    scrollTo(200)
    expect(near(sample(20), below)).toBe(true)
    scrollTo(400)
    expect(near(sample(20), start)).toBe(true)
    // What was shown is what a frame built whole shows.
    expect(near(sample(120), colourAt(renderer, 200, 120))).toBe(true)
    renderer.dispose()
  })

  it("fills the window with a colour of the body wherever the document is scrolled to", () => {
    const transparent = [...box(10, 400, "transparent"), ...box(11, 400, "transparent"), ...box(12, 400, "transparent")]
    const renderer = mount({}, { backgroundColor: "#ff0000" }, transparent)
    renderer.scrollTo(HTML, undefined, 300)
    renderer.flush()
    renderer.flush()
    expect([20, 200, 380].map((y) => colourAt(renderer, 200, y))).toEqual(["ff0000", "ff0000", "ff0000"])
    noMismatches(renderer)
    renderer.dispose()
  })

  it("follows a change of the body's background, and of the root's own", () => {
    const renderer = mount({}, { backgroundColor: "#ff0000" }, [])
    const red = colourAt(renderer, ...at)
    apply(renderer, [["setStyle", BODY, { backgroundColor: "#00ff00" }]])
    const green = colourAt(renderer, ...at)
    expect(green).not.toBe(red)
    // The root has a background now, so it keeps it and the body paints its own over it.
    apply(renderer, [["setStyle", HTML, { backgroundColor: "#0000ff" }]])
    expect(colourAt(renderer, ...at)).toBe(green)
    // With none of its own, the body shows the root's.
    apply(renderer, [["setStyle", BODY, {}]])
    const blue = colourAt(renderer, ...at)
    expect(blue).not.toBe(green)
    apply(renderer, [["setStyle", BODY, { backgroundColor: "#00ff00" }], ["setStyle", HTML, {}]])
    expect(colourAt(renderer, ...at)).toBe(green)
    noMismatches(renderer)
    renderer.dispose()
  })

  it("clones no style to paint a body that has a background, build after build", () => {
    const renderer = mount({}, { backgroundColor: "#ff0000" }, tall(), false)
    // Every frame builds both elements, so a rewrite that is made again shows as a clone each.
    renderer.setRetainEnabled(false)
    renderer.flush()
    renderer.resetBuildCounters()
    for (const top of [100, 200, 300, 400, 500, 600]) {
      renderer.scrollTo(HTML, undefined, top)
      renderer.flush()
    }
    const built = renderer.getBuildCounters()
    expect(built.elementsBuilt).toBeGreaterThanOrEqual(6 * 5)
    expect(built.styleDescClones).toBe(0)
    renderer.dispose()
  })

  it("follows a transition of the body's background, as a transition of the root's own would run", () => {
    const transition = "background-color 400ms linear"
    const fade = (target: number) => {
      const renderer = mount(target === BODY ? {} : { backgroundColor: "#ff0000", transition }, target === BODY ? { backgroundColor: "#ff0000", transition } : {}, [])
      apply(renderer, [["setStyle", target, { backgroundColor: "#0000ff", transition }]])
      renderer.clockFastForward(200)
      renderer.flush()
      const middle = colourAt(renderer, ...at)
      renderer.clockFastForward(400)
      renderer.flush()
      return { renderer, middle, end: colourAt(renderer, ...at) }
    }
    const body = fade(BODY)
    const root = fade(HTML)
    expect(body.middle).toBe(root.middle)
    expect(body.middle).not.toBe(body.end)
    expect(body.middle).not.toBe(colourAt(mount({}, { backgroundColor: "#ff0000" }, []), ...at))
    expect(body.end).toBe(root.end)
    noMismatches(body.renderer)
    for (const { renderer } of [body, root]) renderer.dispose()
  })

  it("keeps painting the root's own background while a transition takes it to a transparent one", () => {
    const transition = "background-color 400ms linear"
    const body = { height: 100, backgroundColor: "#0000ff" }
    const renderer = mount({ backgroundColor: "#ff0000", transition }, body, [])
    const halfway = mount({ backgroundColor: "rgb(255 0 0 / 0.5)" }, body, [])
    apply(renderer, [["setStyle", HTML, { backgroundColor: "rgb(255 0 0 / 0)", transition }]])
    renderer.clockFastForward(200)
    renderer.flush()
    // Below the body only the root paints, and it has a background of its own until the transition ends.
    expect(colourAt(renderer, 200, 300)).toBe(colourAt(halfway, 200, 300))
    expect(colourAt(renderer, 200, 50)).toBe("0000ff")
    renderer.clockFastForward(300)
    renderer.flush()
    // Transparent now: the canvas is the body's.
    expect(colourAt(renderer, 200, 300)).toBe("0000ff")
    noMismatches(renderer)
    for (const each of [renderer, halfway]) each.dispose()
  })

  it("paints the body over the root's own background as a transition gives it one", () => {
    const transition = "background-color 400ms linear"
    const body = { height: 100, backgroundColor: "#0000ff" }
    const renderer = mount({ transition }, body, [])
    const halfway = mount({ backgroundColor: "rgb(255 0 0 / 0.5)" }, body, [])
    expect(colourAt(renderer, 200, 300)).toBe("0000ff")
    apply(renderer, [["setStyle", HTML, { backgroundColor: "#ff0000", transition }]])
    renderer.clockFastForward(200)
    renderer.flush()
    expect(colourAt(renderer, 200, 300)).toBe(colourAt(halfway, 200, 300))
    // The body paints its own again, where the canvas was its fill.
    expect(colourAt(renderer, 200, 50)).toBe("0000ff")
    renderer.clockFastForward(300)
    renderer.flush()
    expect(colourAt(renderer, 200, 300)).toBe("ff0000")
    noMismatches(renderer)
    for (const each of [renderer, halfway]) each.dispose()
  })

  // Not under the verifier: after a patch it draws the frame again whole and shows that one, which hides what the patch left.
  it("paints the fade of the body's background on the canvas in a tick, which is not a patch of the body", () => {
    const transition = "background-color 400ms linear"
    const renderer = mount({}, { backgroundColor: "#ff0000", transition, height: 100 }, [], false)
    apply(renderer, [["setStyle", BODY, { backgroundColor: "#0000ff", transition, height: 100 }]])
    renderer.setInlineDraws(false)
    renderer.drawFrame()
    const patched = renderer.getPatchCounters().patchedFrames
    renderer.clockAdvance(200)
    renderer.drawFrame()
    // The root paints the canvas and the body paints none: a patch of the body would leave the canvas as it was.
    expect(renderer.getPatchCounters().patchedFrames).toBe(patched)
    // Below the body, where only the canvas paints.
    const middle = colourAt(renderer, 200, 300, true)
    expect(middle).not.toBe("ff0000")
    expect(middle).not.toBe("0000ff")
    expect(colourAt(renderer, 200, 300)).toBe(middle)
    renderer.clockAdvance(300)
    renderer.drawFrame()
    expect(colourAt(renderer, 200, 300, true)).toBe("0000ff")
    renderer.dispose()
  })
})

/**
 * The root paints the canvas that the body supplies, so a patch (a hover that only paints, a commit that only paints) of the
 * one leaves what the other painted as it was. gpui declines a patch whose operations differ from the recording's, which is
 * what saves some of these by accident, so the tests count what was tried (`patched` and `declined`) as well as what was shown:
 * none is tried, the frame is built whole. They are drawn as a display link draws them and not under the verifier, which shows
 * the frame built whole after a patch, and the pixels read are the frame drawn last (`captureShownFrame`).
 */
describe.skipIf(!hasNativeTestRenderer)("a restyle of the body or the root is never a patch of one of them", () => {
  const RED = "ff0000"
  const BLUE = "0000ff"
  const GREEN = "00ff00"
  /** Over the body, which is 100 px high with a box of 50 px in it, and below it, where only the canvas paints. */
  const inBox = [200, 25] as const
  const inBody = [200, 75] as const
  const belowBody = [200, 300] as const

  function live(html: Style, body: Style, content: Op[] = box(10, 50, "#999999")) {
    const renderer = mount(html, { height: 100, ...body }, content, false)
    renderer.setInlineDraws(false)
    renderer.drawFrame()
    return renderer
  }

  /** The patches that were tried: drawn, or declined by gpui after they were made. */
  const tried = (renderer: TestRenderer) => {
    const counters = renderer.getPatchCounters()
    const declined = Object.values(JSON.parse(counters.declines) as Record<string, number>).reduce((sum, count) => sum + count, 0)
    return counters.patchedFrames + declined
  }
  const shown = (renderer: TestRenderer, [x, y]: readonly [number, number]) => colourAt(renderer, x, y, true)
  const commit = (renderer: TestRenderer, ops: Op[]) => {
    renderer.applyBatch(encodeWireBatchForTest(ops))
    renderer.drawFrame()
  }

  it("tries a hover that only paints on a box of the body, which the root does not paint (control)", () => {
    const renderer = live({}, { backgroundColor: "#ff0000" }, box(10, 50, "#999999", { hover: { backgroundColor: "#0000ff" } }))
    const before = tried(renderer)
    renderer.nativeSimulateMouseMove(...inBox)
    renderer.drawFrame()
    expect(tried(renderer)).toBe(before + 1)
    expect(shown(renderer, inBox)).toBe(BLUE)
    expect(shown(renderer, belowBody)).toBe(RED)
    renderer.dispose()
  })

  it("paints the hover of the body on the canvas", () => {
    const renderer = live({}, { backgroundColor: "#ff0000", hover: { backgroundColor: "#0000ff" } })
    expect(shown(renderer, belowBody)).toBe(RED)
    const before = tried(renderer)
    renderer.nativeSimulateMouseMove(...inBody)
    renderer.drawFrame()
    expect(shown(renderer, belowBody)).toBe(BLUE)
    renderer.nativeSimulateMouseMove(-10, -10)
    renderer.drawFrame()
    expect(shown(renderer, belowBody)).toBe(RED)
    expect(tried(renderer)).toBe(before)
    renderer.dispose()
  })

  it("paints the :has() hover of the body on the canvas", () => {
    const renderer = live({}, { backgroundColor: "#ff0000", hasHover: { backgroundColor: "#0000ff" } })
    expect(shown(renderer, belowBody)).toBe(RED)
    const before = tried(renderer)
    renderer.nativeSimulateMouseMove(...inBox)
    renderer.drawFrame()
    expect(shown(renderer, belowBody)).toBe(BLUE)
    expect(tried(renderer)).toBe(before)
    renderer.dispose()
  })

  it("keeps the background of a root that has one, and paints the hover of the body over it", () => {
    const renderer = live({ backgroundColor: "#00ff00" }, { backgroundColor: "#ff0000", hover: { backgroundColor: "#0000ff" } })
    expect([shown(renderer, inBody), shown(renderer, belowBody)]).toEqual([RED, GREEN])
    const before = tried(renderer)
    renderer.nativeSimulateMouseMove(...inBody)
    renderer.drawFrame()
    expect([shown(renderer, inBody), shown(renderer, belowBody)]).toEqual([BLUE, GREEN])
    // The hover of the body is not told apart from the one that paints the canvas: the frame is built whole either way.
    expect(tried(renderer)).toBe(before)
    renderer.dispose()
  })

  it("paints a commit that only changes the background of the body, or of the root, on the canvas", () => {
    const renderer = live({}, { backgroundColor: "#ff0000" })
    const before = tried(renderer)
    commit(renderer, [["setStyle", BODY, { height: 100, backgroundColor: "#0000ff" }]])
    expect(shown(renderer, belowBody)).toBe(BLUE)
    commit(renderer, [["setStyle", HTML, { backgroundColor: "#00ff00" }]])
    expect([shown(renderer, inBody), shown(renderer, belowBody)]).toEqual([BLUE, GREEN])
    commit(renderer, [["setStyle", HTML, {}]])
    expect(shown(renderer, belowBody)).toBe(BLUE)
    expect(tried(renderer)).toBe(before)
    renderer.dispose()
  })

  it("tries a commit that only changes the background of a box of the body (control)", () => {
    const renderer = live({}, { backgroundColor: "#ff0000" })
    const before = tried(renderer)
    commit(renderer, [["setStyle", 10, { height: 50, flexShrink: 0, backgroundColor: "#00ff00" }]])
    expect(shown(renderer, inBox)).toBe(GREEN)
    expect(tried(renderer)).toBe(before + 1)
    renderer.dispose()
  })
})

/**
 * The root scrolls the document, but it is never a contained-layout anchor: an anchor is laid out and repainted whole by a patch,
 * and for the root that is the whole page, where the box that holds an edit is a few elements (patch-frames.md, "Contained-layout
 * patches"). Counts the elements a layout commit builds on a small page with no virtual list and no other scroller; the page
 * built 22 of its 22 elements for each commit, and declined a patch of the root each time, before the root was left out.
 */
describe.skipIf(!hasNativeTestRenderer)("a layout commit on a small page is held by the box it is in, not by the root", () => {
  const ROWS = 5
  const ROW = (index: number) => 100 + index * 3
  const row = (index: number): Op[] => [
    ["createElement", ROW(index), "div"],
    ["appendChild", BODY, ROW(index)],
    ["setStyle", ROW(index), { height: 48, flexShrink: 0, backgroundColor: "#eeeeee" }],
    ["createElement", ROW(index) + 1, "div"],
    ["appendChild", ROW(index), ROW(index) + 1],
    ["setStyle", ROW(index) + 1, { height: 20, width: 100, backgroundColor: "#cccccc" }],
    ["createElement", ROW(index) + 2, "div"],
    ["appendChild", ROW(index), ROW(index) + 2],
    ["setStyle", ROW(index) + 2, { height: 10, width: 50, backgroundColor: "#aaaaaa" }],
  ]

  const declined = (renderer: TestRenderer) =>
    Object.values(JSON.parse(renderer.getPatchCounters().declines) as Record<string, number>).reduce((sum, count) => sum + count, 0)

  function layoutCommits(html: Style, body: Style) {
    const renderer = mount(html, body, Array.from({ length: ROWS }, (_, index) => row(index)).flat(), false)
    renderer.setInlineDraws(false)
    renderer.drawFrame()
    const edit = (height: number) => {
      renderer.applyBatch(encodeWireBatchForTest([["setStyle", ROW(2) + 1, { height, width: 100, backgroundColor: "#cccccc" }]]))
      renderer.drawFrame()
    }
    // The first edits of a box make it a root: it was recorded before the build that judged it one.
    edit(22)
    edit(24)
    const commits = [26, 28, 30].map((height) => {
      const built = renderer.getBuildCounters().elementsBuilt
      const declines = declined(renderer)
      edit(height)
      return { built: renderer.getBuildCounters().elementsBuilt - built, declined: declined(renderer) - declines }
    })
    renderer.dispose()
    return commits
  }

  it.each([
    ["an html and a body with no overflow", {}, {}],
    ["an html that scrolls on its own", { overflow: "auto" }, {}],
    ["a body that gives its overflow to the html", {}, { overflow: "auto" }],
  ])("builds the row it is in and no more, with %s", (_, html, body) => {
    for (const commit of layoutCommits(html, body)) {
      // The row and what is in it (3 elements), and no more than the box around it; the page has 17.
      expect(commit.built).toBeLessThanOrEqual(6)
      expect(commit.declined).toBe(0)
    }
  })
})

describe.skipIf(!hasNativeTestRenderer)("a page that the root scrolls is replayed like any page", () => {
  const CARDS = 40
  const card = (index: number, height: number): Op[] => {
    const id = 100 + index * 2
    return [
      ["createElement", id, "div"],
      ["appendChild", BODY, id],
      ["setStyle", id, { height, flexShrink: 0, backgroundColor: "#eeeeee" }],
      ["createElement", id + 1, "div"],
      ["appendChild", id, id + 1],
      ["setStyle", id + 1, { height: 10, width: 50, backgroundColor: "#aaaaaa" }],
    ]
  }
  const edit = (index: number, color: string): Op[] => [["setStyle", 101 + index * 2, { height: 10, width: 50, backgroundColor: color }]]

  function built(cardHeight: number, step: (renderer: TestRenderer, run: () => number) => void) {
    const renderer = mount({}, {}, Array.from({ length: CARDS }, (_, index) => card(index, cardHeight)).flat(), false)
    try {
      for (let frame = 0; frame < 3; frame++) renderer.flush()
      step(renderer, () => renderer.getBuildCounters().elementsBuilt)
    } finally {
      renderer.dispose()
    }
  }

  it("builds the root alone on a frame of a page that fits the window, and replays the body", () => {
    built(5, (renderer, count) => {
      // The root is excluded as a scroller whether or not it has something to scroll: not excluded, a page that fits has a
      // recorded, tracked scroll container for a root, and a hover or a commit on any box of it is built whole (the controls
      // of "a restyle of the body or the root is never patched as a unit"). The body below it is a root and is replayed.
      for (let frame = 0; frame < 3; frame++) {
        const before = count()
        const replays = renderer.getRetainedCounters().replays
        renderer.flush()
        expect(count() - before).toBe(1)
        expect(renderer.getRetainedCounters().replays - replays).toBeGreaterThanOrEqual(1)
      }
    })
  })

  it.each([
    ["fits the window", 5],
    ["scrolls", 50],
  ])("builds the card that changed and the spine above it, on a page that %s", (_, cardHeight) => {
    built(cardHeight, (renderer, count) => {
      for (const [index, color] of [[3, "#cc0000"], [3, "#00cc00"], [3, "#0000cc"]] as const) {
        const before = count()
        apply(renderer, edit(index, color))
        // html, body, the card and what changed in it, not the 40 cards.
        expect(count() - before).toBeLessThanOrEqual(8)
      }
    })
  })
})

/**
 * The layers of the canvas are html's own operation, which a translate of what the roots recorded would leave where it was. A wheel
 * step over a document is a translate (`scroll-patch-document.test.tsx`), except while the canvas has layers: the root's owner declines
 * it (`applyDeclines.Window`) and the frame is built whole. This pins that with the picture: drawn as a display link draws, read from
 * the frame shown (`captureShownFrame`), as `captureScreenshot` builds the frame whole and would show it right either way.
 */
describe.skipIf(!hasNativeTestRenderer)("a wheel step over a document with a canvas of layers", () => {
  const transparentRows = (): Op[] =>
    [10, 11, 12].flatMap((id): Op[] => [
      ...box(id, 400, "transparent"),
      ["createElement", id + 100, "div"],
      ["appendChild", id, id + 100],
      ["setStyle", id + 100, { height: 20, width: 50, backgroundColor: "#ffffff" }],
    ])

  function live(body: Style) {
    const renderer = mount({}, body, transparentRows(), false)
    renderer.setInlineDraws(false)
    renderer.setA11yActive(false)
    renderer.nativeSimulateMouseMove(200, 200)
    renderer.drawFrame()
    renderer.drawFrame()
    return renderer
  }

  const wheel = (renderer: TestRenderer) => {
    renderer.nativeSimulateScrollWheel(200, 200, 0, 100)
    renderer.drawFrame()
    renderer.drawFrame()
  }

  it("shows the gradient where the document is scrolled to, drawn as the frames of a display link are", () => {
    const renderer = live({ backgroundImage: "linear-gradient(#ff0000, #0000ff)" })
    const start = colourAt(renderer, 200, 20, true)
    wheel(renderer)
    wheel(renderer)
    expect(offset(renderer)).toBeGreaterThan(0)
    const shown = [20, 120, 220, 320].map((y) => colourAt(renderer, 200, y, true))
    const whole = [20, 120, 220, 320].map((y) => colourAt(renderer, 200, y))
    for (const [at, colour] of shown.entries()) expect(near(colour, whole[at], 2)).toBe(true)
    // The gradient moved: the top of the window is not what it was at the start.
    expect(near(shown[0], start, 8)).toBe(false)
    const counters = renderer.getPatchCounters().scrollPatch
    expect(counters.patched).toBe(0)
    // The root hands the translate to its owner, which declines it while the canvas has layers (`on_translated`'s `ready`).
    expect(counters.applyDeclines["Window"]).toBeGreaterThan(0)
    renderer.dispose()
  })
})
