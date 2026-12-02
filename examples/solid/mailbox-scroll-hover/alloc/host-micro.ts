// Objects allocated per call of Ghia's host operations (createElement, a style set, a mount, a flush, ...), on the real HostElement and the test
// renderer: heapStats before and after 100 calls, minus the cost of heapStats itself, a run that saw a collection dropped, the last 5 of 10 reps averaged.
// The counts depend on the JIT tier (DFG and FTL remove allocations), so read them as the steady state. Bundle first (the Solid compiler and the browser
// build of solid-js are the bundler's), from examples/:
//   NODE_ENV=production GHIA_BENCH_MESSAGES=... ghia build solid/mailbox-scroll-hover/alloc/host-micro.ts --no-compile && NODE_ENV=production bun dist/main.js
// "subtree of 100 styled divs" is per element of the subtree.
import { createTestRoot } from "@ghia/solid/testing"
import { createElement, createTextNode, insertNode, setProp, effect } from "@ghia/solid"
import * as jsc from "bun:jsc"

const root = createTestRoot({ width: 1280, height: 800, appearance: "light" })
root.renderer.setA11yActive(false)
let parent: any
root.render(() => (parent = createElement("div")) as any)
root.renderer.clockPause()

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
const style = () => ({ position: "absolute", left: 64, right: 16, top: 12, display: "flex", flexDirection: "column" })
const N = 100
const results = new Map<string, any[]>()
function record(r: any) { if (r.gc) return; const l = results.get(r.name) ?? []; results.set(r.name, l); l.push(r) }
for (let rep = 0; rep < 10; rep++) {
  let els: any[] = []
  record(measure("createElement(div)", N, () => { for (let i = 0; i < N; i++) els.push(createElement("div")) }))
  let texts: any[] = []
  record(measure("createTextNode", N, () => { for (let i = 0; i < N; i++) texts.push(createTextNode("hello")) }))
  const styles = els.map(() => style())
  record(measure("setProp(style,6 keys) unmounted", N, () => { for (let i = 0; i < N; i++) setProp(els[i], "style", styles[i]) }))
  record(measure("insertNode(el styled, unmounted parent)", N, () => { const p = createElement("div"); for (let i = 0; i < N; i++) insertNode(p, els[i]); els = [p] }))
  // mounted-parent insertion: a styled element -> createElement, setStyle, appendChild ops queued
  const p1 = els[0]
  record(measure("insertNode(subtree of 100 styled divs into mounted)", N, () => { insertNode(parent, p1) }))
  record(measure("flush (applyBatch of ~300 ops)", N, () => { root.root.flush() }))
  const t = createElement("div")
  insertNode(parent, t)
  root.root.flush()
  const textsBound = texts
  record(measure("insertNode(text, mounted)", N, () => { for (let i = 0; i < N; i++) insertNode(t, textsBound[i]) }))
  record(measure("flush (text 100 ops)", N, () => { root.root.flush() }))
  const restyles = (p1 as any).childList.map(() => style())
  record(measure("setProp(style) on mounted, same json", N, () => { const kids = (p1 as any).childList; for (let i = 0; i < N; i++) setProp(kids[i], "style", styles[i] ?? restyles[i]) }))
  record(measure("setProp(style) mounted, new json", N, () => { const kids = (p1 as any).childList; for (let i = 0; i < N; i++) setProp(kids[i], "style", { ...style(), top: i + rep }) }))
  record(measure("flush (100 setStyle)", N, () => { root.root.flush() }))
  record(measure("setProp(onClick) unmounted", N, () => { const e = createElement("div"); const f = () => {}; for (let i = 0; i < N; i++) setProp(e, "onClick", f) }))
  t.parent?.removeChild?.(t)
  root.root.flush()
}
for (const [name, list] of results) {
  const last = list.slice(-5)
  const avg = last.reduce((s, r) => s + r.total, 0) / last.length
  console.log(`${name.padEnd(55)} ${avg.toFixed(1).padStart(8)} per op  ${last[last.length - 1].types}`)
}
process.exit(0)
