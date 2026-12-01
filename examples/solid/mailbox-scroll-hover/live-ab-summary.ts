// Summarizes the runs.jsonl of live-ab-tiers.sh: the median across pairs, per arm, for the first and steady type and navigate runs.
//   bun mailbox-scroll-hover/live-ab-summary.ts <out dir>
import { readFileSync } from "node:fs"

type ThreadRecord = { tiers: { instructions: number; cycles: number }[] }
type RunRecord = {
  arm: string
  pair: number
  phase: string
  label: string
  loadAverage: number[]
  process: Record<string, number>
  main: { cycles: number; instructions: number; superCycles: number }
  helperCycles: number
  threads: ThreadRecord[]
}

const directory = process.argv[2]
if (!directory) throw new Error("usage: live-ab-summary.ts <out dir>")
const records = readFileSync(`${directory}/runs.jsonl`, "utf8")
  .split("\n")
  .filter((line) => line !== "")
  .map((line) => JSON.parse(line) as RunRecord)

const median = (values: number[]) => {
  const sorted = [...values].sort((a, b) => a - b)
  const middle = Math.floor(sorted.length / 2)
  return sorted.length % 2 === 1 ? sorted[middle]! : (sorted[middle - 1]! + sorted[middle]!) / 2
}

const METRICS: { name: string; of: (record: RunRecord) => number; format: (value: number) => string }[] = [
  { name: "process Minstr", of: (r) => r.process.instructions, format: (v) => (v / 1e6).toFixed(0) },
  { name: "process Mcycles", of: (r) => r.process.cycles, format: (v) => (v / 1e6).toFixed(0) },
  { name: "process IPC", of: (r) => r.process.instructions / r.process.cycles, format: (v) => v.toFixed(2) },
  { name: "main Mcycles", of: (r) => r.main.cycles, format: (v) => (v / 1e6).toFixed(0) },
  { name: "main IPC", of: (r) => r.main.instructions / r.main.cycles, format: (v) => v.toFixed(2) },
  { name: "main Super share", of: (r) => r.main.superCycles / r.main.cycles, format: (v) => `${(v * 100).toFixed(0)}%` },
  { name: "helper-thread Mcycles", of: (r) => r.helperCycles, format: (v) => (v / 1e6).toFixed(0) },
  { name: "runnable ms", of: (r) => r.process.runnableNs / 1e6, format: (v) => v.toFixed(0) },
  { name: "context switches", of: (r) => r.process.contextSwitches, format: (v) => v.toFixed(0) },
]

const arms = [...new Set(records.map((record) => record.arm))]
const columns = ["type@first", "type@steady", "navigate@first", "navigate@steady"]
const pad = (text: string, width: number) => text.padStart(width)

for (const column of columns) {
  const [phase, label] = column.split("@")
  const perArm = arms.map((arm) => records.filter((record) => record.arm === arm && record.phase === phase && record.label === label))
  console.log(`\n${column}   (median over pairs; n = ${arms.map((arm, index) => `${arm} ${perArm[index]!.length}`).join(", ")})`)
  console.log(`  ${"".padEnd(24)}${arms.map((arm) => pad(arm, 12)).join("")}${arms.length > 1 ? pad(`${arms[0]}/${arms[1]}`, 14) : ""}`)
  for (const metric of METRICS) {
    const values = perArm.map((runs) => (runs.length > 0 ? median(runs.map(metric.of)) : Number.NaN))
    const ratio = arms.length > 1 ? pad((values[0]! / values[1]!).toFixed(2), 14) : ""
    console.log(`  ${metric.name.padEnd(24)}${values.map((value) => pad(Number.isNaN(value) ? "-" : metric.format(value), 12)).join("")}${ratio}`)
  }
}

console.log("\n1-min load average at each phase's start-to-end (per run, type@first):")
for (const arm of arms) {
  const loads = records.filter((record) => record.arm === arm && record.phase === "type" && record.label === "first")
    .map((record) => `pair ${record.pair}: ${record.loadAverage[0]!.toFixed(2)}`)
  console.log(`  ${arm.padEnd(10)} ${loads.join("  ")}`)
}
const allLoads = records.map((record) => record.loadAverage[0]!)
console.log(`  min ${Math.min(...allLoads).toFixed(2)} max ${Math.max(...allLoads).toFixed(2)} over all ${records.length} phase runs; discard pairs with high runnable ms or a load spike`)
