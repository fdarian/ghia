// Objects allocated per call by each step of setting a style that did not change (a Solid effect that re-ran and made a fresh object literal), on a mounted
// element: the whole universal setProp, then splitMotionStyle, setFrameworkStyle, writeStyle, syncMotionBindings and JSON.stringify one by one. Bundle and run as
// host-micro.ts says.
import { createTestRoot } from "@ghia/solid/testing"
import { createElement, insertNode, setProp } from "@ghia/solid"
import { splitMotionStyle, syncMotionBindings, bumpTreeVersion, cssNamedStyle, hasMutationObservers } from "@ghia/native/host"
import * as jsc from "bun:jsc"

const root = createTestRoot({ width: 1280, height: 800, appearance: "light" })
root.renderer.setA11yActive(false)
let parent: any
root.render(() => (parent = createElement("div")) as any)
const own = new Map<string, number>()
jsc.heapStats()
{
  const a = jsc.heapStats()
  const b = jsc.heapStats()
  for (const t of Object.keys(b.objectTypeCounts)) own.set(t, b.objectTypeCounts[t] - (a.objectTypeCounts[t] ?? 0))
}
function measure(name: string, count: number, run: () => void) {
  const s0 = jsc.heapStats()
  const s1 = jsc.heapStats()
  run()
  const s2 = jsc.heapStats()
  const deltas = new Map<string, number>()
  let total = 0
  for (const t of Object.keys(s2.objectTypeCounts)) {
    const d = s2.objectTypeCounts[t] - (s1.objectTypeCounts[t] ?? 0) - (s1.objectTypeCounts[t] - (s0.objectTypeCounts[t] ?? 0))
    if (d !== 0) deltas.set(t, d)
    total += d
  }
  return { name, total: total / count, types: [...deltas].sort((x, y) => y[1] - x[1]).slice(0, 7).map(([t, c]) => `${t} ${(c / count).toFixed(1)}`).join(", "), gc: total < 0 }
}
const mk = () => ({ position: "absolute", left: 64, right: 16, top: 12, display: "flex", flexDirection: "column" })
const N = 100
const results = new Map<string, any[]>()
const record = (r: any) => { if (r.gc) return; const l = results.get(r.name) ?? []; results.set(r.name, l); l.push(r) }
const el: any = createElement("div")
setProp(el, "style", mk())
insertNode(parent, el)
root.root.flush()
const m = (el.root.mutations)
const styles = Array.from({ length: N }, mk)
const sink: unknown[] = []
for (let rep = 0; rep < 12; rep++) {
  record(measure("universal setProp(style) same json (whole path)", N, () => { for (let i = 0; i < N; i++) setProp(el, "style", styles[i]) }))
  record(measure("  splitMotionStyle", N, () => { for (let i = 0; i < N; i++) sink[0] = splitMotionStyle(styles[i]) }))
  record(measure("  cssNamedStyle", N, () => { for (let i = 0; i < N; i++) sink[0] = cssNamedStyle(styles[i]) }))
  record(measure("  setFrameworkStyle", N, () => { for (let i = 0; i < N; i++) el.setFrameworkStyle(styles[i]) }))
  record(measure("  writeStyle (same json)", N, () => { for (let i = 0; i < N; i++) el.writeStyle() }))
  record(measure("  bumpTreeVersion", N, () => { for (let i = 0; i < N; i++) bumpTreeVersion() }))
  record(measure("  hasMutationObservers", N, () => { for (let i = 0; i < N; i++) sink[0] = hasMutationObservers() }))
  record(measure("  syncMotionBindings(undefined)", N, () => { for (let i = 0; i < N; i++) syncMotionBindings(el.root, m, el.nativeId, undefined, "div", el.liveStyle) }))
  record(measure("  JSON.stringify(style)", N, () => { for (let i = 0; i < N; i++) sink[0] = JSON.stringify(styles[i]) }))
  record(measure("empty loop (harness)", N, () => { for (let i = 0; i < N; i++) sink[0] = styles[i] }))
}
for (const [name, list] of results) {
  const last = list.slice(-5)
  const avg = last.reduce((s, r) => s + r.total, 0) / last.length
  console.log(`${name.padEnd(55)} ${avg.toFixed(1).padStart(8)} per op  ${last[last.length - 1].types}`)
}
process.exit(0)
