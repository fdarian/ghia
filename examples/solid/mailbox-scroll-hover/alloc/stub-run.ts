// Solid and the app alone: the bench's App.tsx, compiled by the universal preset (run-stub.sh makes App.stub.ts), on a stub host that allocates an object and an
// array per element, driven by the handlers the app registers (onInput with the typed text, onKeyDown with ArrowDown) instead of a window. Objects per key from
// bun:jsc heapStats, a key during which a collection ran dropped; WARM loops are not counted (the JIT removes allocations as it tiers up, so give it LOOPS=10+).
// Subtract 2 objects per element created (stub nodes) to get Solid and the app. The virtual list's visible-range event is not simulated, so navigate mounts fewer rows
// than the real window does.
//   PHASE=type|navigate LOOPS=10 WARM=6 sh run-stub.sh
// Solid + app alone: the bench's App.tsx (compiled by the universal preset, App.stub.ts) on a stub host that allocates a node and an array per element.
import { readFileSync } from "node:fs"
import * as jsc from "bun:jsc"
import { App } from "./App.stub"
import { byName, handlers, stats, render, type StubNode } from "./stub-renderer"

const PHASE = process.env.PHASE ?? "type"
const LOOPS = Number(process.env.LOOPS ?? "4")
const messages = JSON.parse(readFileSync(process.env.GHIA_BENCH_MESSAGES!, "utf8"))
const body = { tag: "body", parent: null, children: [], text: "" } as StubNode
const dispose = render(() => App({ messages }), body)
const sequence: string[] = PHASE === "type" ? [..."quarterly report"].concat(Array.from({ length: 16 }, () => "Backspace")) : Array.from({ length: 30 }, () => "ArrowDown")
let text = ""
function press(key: string) {
  if (PHASE === "type") {
    text = key === "Backspace" ? text.slice(0, -1) : text + key
    handlers.onInput({ value: text })
  } else handlers.onKeyDown({ key, preventDefault() {} })
}
const own = new Map<string, number>()
jsc.heapStats()
const a = jsc.heapStats()
const b = jsc.heapStats()
for (const type of Object.keys(b.objectTypeCounts)) own.set(type, b.objectTypeCounts[type] - (a.objectTypeCounts[type] ?? 0))
const WARM = Number(process.env.WARM ?? "3")
const perLoop: number[] = []
const perLoopKeys: number[] = []
function sumDelta(s2: any, s1: any, s0: any) { let t = 0; for (const type of Object.keys(s2.objectTypeCounts)) t += s2.objectTypeCounts[type] - (s1.objectTypeCounts[type] ?? 0) - (s1.objectTypeCounts[type] - (s0.objectTypeCounts[type] ?? 0)); return t }
const totals = new Map<string, number>()
let keys = 0
let dropped = 0
const before = { ...stats }
for (let loop = 0; loop < LOOPS; loop++) {
  for (const key of sequence) {
    const s0 = jsc.heapStats()
    const s1 = jsc.heapStats()
    press(key)
    const s2 = jsc.heapStats()
    if (s2.objectCount < s1.objectCount || s2.heapSize < s1.heapSize || sumDelta(s2, s1, s0) < 0) { dropped++; continue }
    perLoop[loop] = (perLoop[loop] ?? 0) + sumDelta(s2, s1, s0)
    perLoopKeys[loop] = (perLoopKeys[loop] ?? 0) + 1
    if (loop < WARM) continue
    keys++
    for (const type of Object.keys(s2.objectTypeCounts)) {
      const delta = s2.objectTypeCounts[type] - (s1.objectTypeCounts[type] ?? 0) - (s1.objectTypeCounts[type] - (s0.objectTypeCounts[type] ?? 0))
      totals.set(type, (totals.get(type) ?? 0) + delta)
    }
  }
}
const sum = [...totals.values()].reduce((x, y) => x + y, 0)
const per = (n: number) => (n / (LOOPS * sequence.length)).toFixed(0)
console.log(`${PHASE}: ${keys} keys measured (dropped for gc ${dropped}); objects per key ${(sum / keys).toFixed(0)}: ${[...totals].sort((x, y) => y[1] - x[1]).slice(0, 12).map(([t, c]) => `${t} ${(c / keys).toFixed(0)}`).join(", ")}`)
console.log(`per key: elements ${per(stats.elements - before.elements)} texts ${per(stats.texts - before.texts)} inserts ${per(stats.inserts - before.inserts)} setProps ${per(stats.setProps - before.setProps)} removes ${per(stats.removes - before.removes)}`)
console.log(`per loop: ${perLoop.map((v, i) => (v / perLoopKeys[i]).toFixed(0)).join(' ')}`)
console.log(`setProp by name per key: ${[...byName].map(([n, c]) => `${n} ${(c / (LOOPS * sequence.length)).toFixed(1)}`).join(', ')}`)
dispose()
