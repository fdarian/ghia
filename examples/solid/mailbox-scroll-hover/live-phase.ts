// Runs input phases of ghia-bench's harness against a live window and prints what they cost, split by thread and by CPU tier.
//   bun mailbox-scroll-hover/live-phase.ts <pid> [phase[@label] ...]      (default: hover)
// phase is idle | scroll | hover | type | navigate (the harness's own, run with the same `benchhelper phase` arguments bench.ts uses)
// or own:path | own:row | own:out (posted with live-poster.ts instead of the harness; EVENTS=480 and RATE=120 set their count and rate).
// `@label` only names the run in the output and the JSONL ("type@first"). The harness's bench order for one process is
//   idle scroll hover type@first navigate@first type@2 navigate@2 type@steady navigate@steady
// <pid> is a process you started (`live.tsx` here with `focus: false`, or a bench app launched with benchhelper launch); the
// harness posts its events with CGEventPostToPid to that pid and nothing else, takes no screenshot and does not move the real cursor.
//   GHIA_BENCH_HELPER  path of ghia-bench's harness/bin/benchhelper (default: ~/code/fdarian/ghia-bench/harness/bin/benchhelper)
//   IDLE_SECONDS=10    length of an idle phase (the bench's)
//   POLL_MS=50         how often the threads' counters are read; a sampler perturbs what it measures, so keep it coarse
//   BUCKET_MS=250      width of the buckets of the instructions timeline (0 turns it off)
//   JSONL=<path>       append one raw record per phase (every thread, every tier, process totals, reconciliation)
//   RUN_META='{"app":"ghia","pair":1}'  merged into every JSONL record
//   SAMPLE_PHASES="type@steady:6,navigate@steady:5"  run `sample <pid> <seconds> 1 -file <SAMPLE_PREFIX>.<phase@label>.txt` (1 ms, call graph of every
//                      thread) around those phases only, started 0.3 s before the harness; the number is the sample's length in seconds
//                      (the phase plus about a second of slack). SAMPLE_PREFIX is required with it. Samplers perturb: the phase's counters
//                      are those of a sampled run.
//   XCTRACE_PHASES="type@steady:9,navigate@steady:8"  record `xcrun xctrace record --attach <pid>` around those phases only: the number is the recording's
//                      time limit in seconds, counted from the moment xctrace reports tracing started (--notify-tracing-started, awaited with
//                      notifyutil), so the harness starts after the recording has. Output <XCTRACE_PREFIX>.<phase@label>.trace; XCTRACE_PREFIX is
//                      required with it. XCTRACE_TEMPLATE="CPU Counters" is the template, XCTRACE_OPTIONS=<file> its --recording-options JSON.
//                      xctrace perturbs the phase as `sample` does: the counters printed for it are those of a traced run.
//   PHASE_LOG=<path>   append "name t0 t1 cpu_ms=.. main_ms=.. instr_m=.." per phase (seconds on the mach_absolute_time clock)
// Per thread and tier (tier 0 = Super, 1 = Performance on an M-series Pro/Max with Super cores), from
// proc_pidinfo(PROC_PIDTHREADCOUNTS): instructions, cycles, CPU time, energy. Process totals come from proc_pid_rusage
// (RUSAGE_INFO_V6) read at the same instants. A thread that exits during a phase (JIT workers do) keeps its last polled
// value; what it did after its last poll, and threads born and dead between two polls, show up as the reconciliation gap.
import { dlopen, ptr } from "bun:ffi"
import { appendFileSync } from "node:fs"
import { homedir, loadavg } from "node:os"

const pid = Number(process.argv[2])
if (!Number.isInteger(pid) || pid <= 0) throw new Error("usage: live-phase.ts <pid> [phase[@label] ...]")
const phases = process.argv.length > 3 ? process.argv.slice(3) : ["hover"]
const helper = process.env.GHIA_BENCH_HELPER ?? `${homedir()}/code/fdarian/ghia-bench/harness/bin/benchhelper`
const POLL_MS = Number(process.env.POLL_MS ?? "50")
const BUCKET_MS = Number(process.env.BUCKET_MS ?? "250")
const IDLE_SECONDS = process.env.IDLE_SECONDS ?? "10"
const samplePhases = new Map<string, number>(
  (process.env.SAMPLE_PHASES ?? "").split(",").filter(Boolean).map((entry) => {
    const [name, seconds] = entry.split(":")
    return [name!, Number(seconds)] as [string, number]
  }),
)
const samplePrefix = process.env.SAMPLE_PREFIX
if (samplePhases.size > 0 && !samplePrefix) throw new Error("SAMPLE_PHASES needs SAMPLE_PREFIX")
const xctracePhases = new Map<string, number>(
  (process.env.XCTRACE_PHASES ?? "").split(",").filter(Boolean).map((entry) => {
    const [name, seconds] = entry.split(":")
    return [name!, Number(seconds)] as [string, number]
  }),
)
const xctracePrefix = process.env.XCTRACE_PREFIX
if (xctracePhases.size > 0 && !xctracePrefix) throw new Error("XCTRACE_PHASES needs XCTRACE_PREFIX")
const runMeta: Record<string, unknown> = process.env.RUN_META ? JSON.parse(process.env.RUN_META) : {}

const PROC_PIDTASKINFO = 4
const PROC_PIDLISTTHREADIDS = 28
const PROC_PIDTHREADID64INFO = 15
const PROC_PIDTHREADCOUNTS = 34
const THREADINFO_SIZE = 112
const TASKINFO_SIZE = 96
const libSystem = dlopen("/usr/lib/libSystem.B.dylib", {
  proc_pidinfo: { args: ["i32", "i32", "u64", "ptr", "i32"], returns: "i32" },
  mach_absolute_time: { args: [], returns: "u64" },
  mach_timebase_info: { args: ["ptr"], returns: "i32" },
  proc_pid_rusage: { args: ["i32", "i32", "ptr"], returns: "i32" },
})
const timebase = new Uint32Array(2)
libSystem.symbols.mach_timebase_info(ptr(timebase))
const ticksToNs = (ticks: number | bigint) => Number((BigInt(ticks) * BigInt(timebase[0]!)) / BigInt(timebase[1]!))
const nowNs = () => ticksToNs(libSystem.symbols.mach_absolute_time())

// <sys/resource.h> struct rusage_info_v6 (RUSAGE_INFO_V6 = 6, 464 bytes); offsets checked with offsetof against the SDK header.
const RUSAGE_INFO_V6 = 6
const RUSAGE_SIZE = 464
// kind: "ticks" are mach absolute time (converted to ns), "count" are plain counters, "level" is a byte count read as it is
// (not differenced over the window). footprintBytes is ri_phys_footprint, maxFootprintBytes its lifetime maximum.
const RUSAGE_FIELDS = {
  userNs: { offset: 16, kind: "ticks" },
  systemNs: { offset: 24, kind: "ticks" },
  pkgIdleWakeups: { offset: 32, kind: "count" },
  interruptWakeups: { offset: 40, kind: "count" },
  qosDefaultNs: { offset: 160, kind: "ticks" },
  qosMaintenanceNs: { offset: 168, kind: "ticks" },
  qosBackgroundNs: { offset: 176, kind: "ticks" },
  qosUtilityNs: { offset: 184, kind: "ticks" },
  qosLegacyNs: { offset: 192, kind: "ticks" },
  qosUserInitiatedNs: { offset: 200, kind: "ticks" },
  qosUserInteractiveNs: { offset: 208, kind: "ticks" },
  instructions: { offset: 248, kind: "count" },
  cycles: { offset: 256, kind: "count" },
  runnableNs: { offset: 288, kind: "ticks" },
  superUserNs: { offset: 304, kind: "ticks" },
  superSystemNs: { offset: 312, kind: "ticks" },
  superInstructions: { offset: 320, kind: "count" },
  superCycles: { offset: 328, kind: "count" },
  energyNj: { offset: 336, kind: "count" },
  superEnergyNj: { offset: 344, kind: "count" },
  footprintBytes: { offset: 72, kind: "level" },
  maxFootprintBytes: { offset: 240, kind: "level" },
} as const
type ProcessField = keyof typeof RUSAGE_FIELDS | "contextSwitches"
type ProcessTotals = Record<ProcessField, number>
const RUSAGE_KEYS = Object.keys(RUSAGE_FIELDS) as (keyof typeof RUSAGE_FIELDS)[]
const PROCESS_FIELDS = [...RUSAGE_KEYS.filter((field) => RUSAGE_FIELDS[field].kind !== "level"), "contextSwitches" as const]
const LEVEL_FIELDS = RUSAGE_KEYS.filter((field) => RUSAGE_FIELDS[field].kind === "level")

const rusageBuffer = new ArrayBuffer(RUSAGE_SIZE)
const rusageView = new DataView(rusageBuffer)
const rusageAddress = ptr(rusageBuffer)
const taskBuffer = new ArrayBuffer(TASKINFO_SIZE)
const taskView = new DataView(taskBuffer)
const taskAddress = ptr(taskBuffer)
function readProcess(): ProcessTotals {
  if (libSystem.symbols.proc_pid_rusage(pid, RUSAGE_INFO_V6, rusageAddress) !== 0) throw new Error(`proc_pid_rusage failed for ${pid}`)
  if (libSystem.symbols.proc_pidinfo(pid, PROC_PIDTASKINFO, 0n, taskAddress, TASKINFO_SIZE) !== TASKINFO_SIZE) throw new Error(`proc_pidinfo(PROC_PIDTASKINFO) failed for ${pid}`)
  const totals = {} as ProcessTotals
  for (const field of Object.keys(RUSAGE_FIELDS) as (keyof typeof RUSAGE_FIELDS)[]) {
    const spec = RUSAGE_FIELDS[field]
    const raw = rusageView.getBigUint64(spec.offset, true)
    totals[field] = spec.kind === "ticks" ? ticksToNs(raw) : Number(raw)
  }
  // struct proc_taskinfo: pti_csw at offset 80, a task-wide counter that keeps the context switches of exited threads.
  totals.contextSwitches = taskView.getInt32(80, true)
  return totals
}

// PROC_PIDTHREADCOUNTS (34) is not in the public SDK headers (xnu bsd/sys/proc_info_private.h). Layout, confirmed against
// proc_pid_rusage totals: struct proc_threadcounts { u16 ptc_len (tier count); u16 reserved; u32 reserved; then ptc_len x
// struct proc_threadcounts_data { u64 instructions, cycles, user_time_mach, system_time_mach, energy_nj } }.
const TIER_STRIDE = 40
const MAX_TIERS = 4
const TIER_NAMES = ["Super", "Perf", "Tier2", "Tier3"]
type Tier = { instructions: number; cycles: number; cpuNs: number; energyNj: number }
type ThreadSample = { name: string; tiers: Tier[] }
type Snapshot = { tNs: number; process: ProcessTotals; threads: Map<string, ThreadSample> }

const idBuffer = new BigUint64Array(1024)
const idAddress = ptr(idBuffer)
const infoBuffer = new ArrayBuffer(THREADINFO_SIZE)
const infoView = new DataView(infoBuffer)
const infoAddress = ptr(infoBuffer)
const countsBuffer = new ArrayBuffer(8 + MAX_TIERS * TIER_STRIDE)
const countsView = new DataView(countsBuffer)
const countsAddress = ptr(countsBuffer)
const decoder = new TextDecoder()

function snapshot(): Snapshot {
  const tNs = nowNs()
  const totals = readProcess()
  const bytes = libSystem.symbols.proc_pidinfo(pid, PROC_PIDLISTTHREADIDS, 0n, idAddress, idBuffer.byteLength)
  if (bytes <= 0) throw new Error(`proc_pidinfo(PROC_PIDLISTTHREADIDS) failed for ${pid}`)
  const threads = new Map<string, ThreadSample>()
  for (let index = 0; index < bytes / 8; index++) {
    const id = idBuffer[index]!
    // A thread that exits between the listing and these reads makes them fail: it is simply not in this snapshot.
    if (libSystem.symbols.proc_pidinfo(pid, PROC_PIDTHREADID64INFO, id, infoAddress, THREADINFO_SIZE) !== THREADINFO_SIZE) continue
    const written = libSystem.symbols.proc_pidinfo(pid, PROC_PIDTHREADCOUNTS, id, countsAddress, countsBuffer.byteLength)
    if (written < 8) continue
    const tierCount = Number(countsView.getBigUint64(0, true) & 0xffffn)
    if (tierCount > MAX_TIERS || written < 8 + tierCount * TIER_STRIDE) throw new Error(`unexpected PROC_PIDTHREADCOUNTS layout: ${tierCount} tiers in ${written} bytes`)
    const tiers: Tier[] = []
    for (let tier = 0; tier < tierCount; tier++) {
      const base = 8 + tier * TIER_STRIDE
      tiers.push({
        instructions: Number(countsView.getBigUint64(base, true)),
        cycles: Number(countsView.getBigUint64(base + 8, true)),
        cpuNs: ticksToNs(countsView.getBigUint64(base + 16, true) + countsView.getBigUint64(base + 24, true)),
        energyNj: Number(countsView.getBigUint64(base + 32, true)),
      })
    }
    const raw = new Uint8Array(infoBuffer, 48, 64)
    const end = raw.indexOf(0)
    threads.set(String(id), { name: decoder.decode(raw.subarray(0, end < 0 ? 64 : end)), tiers })
  }
  return { tNs, process: totals, threads }
}

type Procs = { tNs: number; procs: { pid: number; instructions: number; userNs: number; sysNs: number }[] }
type PhaseResult = { name: string; rusageBefore: Procs; rusageAfter: Procs; rusageAfterTail: Procs; inputs: { tNs: number }[] }

type PosterOutput = { beforeNs: number; afterNs: number; instructionsBefore: number; instructionsAfter: number; events: number }
function fromPoster(name: string, output: PosterOutput): PhaseResult {
  const sample = (tNs: number, instructions: number): Procs => ({ tNs, procs: [{ pid, instructions, userNs: 0, sysNs: 0 }] })
  return {
    name,
    rusageBefore: sample(output.beforeNs, output.instructionsBefore),
    rusageAfter: sample(output.afterNs, output.instructionsAfter),
    rusageAfterTail: sample(output.afterNs, output.instructionsAfter),
    inputs: Array.from({ length: output.events }, () => ({ tNs: 0 })),
  }
}

const instructionsOf = (sample: Procs) => sample.procs.reduce((total, proc) => total + proc.instructions, 0)
const nearestIndex = (snapshots: Snapshot[], tNs: number) => {
  let best = 0
  for (let index = 1; index < snapshots.length; index++) {
    if (Math.abs(snapshots[index]!.tNs - tNs) < Math.abs(snapshots[best]!.tNs - tNs)) best = index
  }
  return best
}

type Group = "main" | "jsc" | "other"
const GROUP_LABELS: Record<Group, string> = { main: "main thread", jsc: "JSC/Bun helpers", other: "GPUI/Metal/other" }
const JSC_NAME = /JIT|Heap Helper|JSC|Bun|mi-scavenger|WTF|DFG|FTL|Garbage|Marking/i
const groupOf = (id: string, name: string, mainId: string): Group => (id === mainId ? "main" : JSC_NAME.test(name) ? "jsc" : "other")

type ThreadDelta = { id: string; name: string; group: Group; exited: boolean; tiers: Tier[] }
const zeroTier = (): Tier => ({ instructions: 0, cycles: 0, cpuNs: 0, energyNj: 0 })

function threadDeltas(snapshots: Snapshot[], firstIndex: number, lastIndex: number, mainId: string): ThreadDelta[] {
  const first = snapshots[firstIndex]!
  const last = snapshots[lastIndex]!
  // The latest value polled anywhere in the window: a thread that exited keeps the last one it was seen with.
  const latest = new Map<string, ThreadSample>()
  for (let index = firstIndex; index <= lastIndex; index++) {
    for (const [id, sample] of snapshots[index]!.threads) latest.set(id, sample)
  }
  const deltas: ThreadDelta[] = []
  for (const [id, after] of latest) {
    const before = first.threads.get(id)
    const tiers = after.tiers.map((tier, index) => {
      const base = before?.tiers[index] ?? zeroTier()
      return {
        instructions: tier.instructions - base.instructions,
        cycles: tier.cycles - base.cycles,
        cpuNs: tier.cpuNs - base.cpuNs,
        energyNj: tier.energyNj - base.energyNj,
      }
    })
    deltas.push({ id, name: after.name, group: groupOf(id, after.name, mainId), exited: !last.threads.has(id), tiers })
  }
  return deltas
}

const exitedSummary = (gone: ThreadDelta[]) => {
  const counts = new Map<string, number>()
  for (const delta of gone) counts.set(delta.name || "(unnamed)", (counts.get(delta.name || "(unnamed)") ?? 0) + 1)
  return [...counts].map(([name, count]) => (count > 1 ? `${name} x${count}` : name)).join(", ")
}

const sumTiers = (tiers: Tier[]): Tier =>
  tiers.reduce((total, tier) => ({
    instructions: total.instructions + tier.instructions,
    cycles: total.cycles + tier.cycles,
    cpuNs: total.cpuNs + tier.cpuNs,
    energyNj: total.energyNj + tier.energyNj,
  }), zeroTier())
const addTiers = (a: Tier[], b: Tier[]): Tier[] => {
  const length = Math.max(a.length, b.length)
  return Array.from({ length }, (_, index) => sumTiers([a[index] ?? zeroTier(), b[index] ?? zeroTier()]))
}

const ipc = (tier: Tier) => (tier.cycles > 0 ? (tier.instructions / tier.cycles).toFixed(2) : "  - ")
const m = (value: number) => (value / 1e6).toFixed(1)
const mib = (bytes: number) => (bytes / (1024 * 1024)).toFixed(1)
const cell = (tier: Tier) =>
  `${m(tier.instructions).padStart(8)} ${m(tier.cycles).padStart(8)} ${ipc(tier).padStart(5)} ${m(tier.cpuNs).padStart(7)} ${m(tier.energyNj).padStart(7)}`
const TIER_HEADER = `${"Minstr".padStart(8)} ${"Mcycles".padStart(8)} ${"IPC".padStart(5)} ${"cpu ms".padStart(7)} ${"mJ".padStart(7)}`

function printThreadTable(deltas: ThreadDelta[], tierCount: number) {
  const names = TIER_NAMES.slice(0, tierCount)
  const header = names.map((name) => `${`[${name}]`.padEnd(8)} ${TIER_HEADER}`).join(" | ")
  console.log(`  ${"thread".padEnd(44)} ${header} | ${"[all]".padEnd(8)} ${TIER_HEADER}`)
  const totalCycles = deltas.reduce((total, delta) => total + sumTiers(delta.tiers).cycles, 0)
  for (const group of ["main", "jsc", "other"] as Group[]) {
    const members = deltas.filter((delta) => delta.group === group)
    if (members.length === 0) continue
    members.sort((a, b) => sumTiers(b.tiers).cycles - sumTiers(a.tiers).cycles)
    const shown = members.filter((delta) => group === "main" || sumTiers(delta.tiers).cycles >= totalCycles * 0.01)
    const rest = members.filter((delta) => !shown.includes(delta))
    const print = (label: string, tiers: Tier[]) => {
      const cells = Array.from({ length: tierCount }, (_, index) => `${"".padEnd(8)} ${cell(tiers[index] ?? zeroTier())}`)
      console.log(`  ${label.padEnd(44)} ${cells.join(" | ")} | ${"".padEnd(8)} ${cell(sumTiers(tiers))}`)
    }
    for (const delta of shown) print(`${group} ${delta.id} ${delta.name || "(unnamed)"}${delta.exited ? " *exited" : ""}`.slice(0, 44), delta.tiers)
    if (rest.length > 0) print(`${group} +${rest.length} smaller thread(s)`, rest.reduce((total, delta) => addTiers(total, delta.tiers), [] as Tier[]))
    print(`== ${GROUP_LABELS[group]} (${members.length})`, members.reduce((total, delta) => addTiers(total, delta.tiers), [] as Tier[]))
  }
}

function helperCommand(base: string): string[] {
  if (base.startsWith("own:")) {
    return [process.execPath, `${import.meta.dir}/live-poster.ts`, String(pid), base.slice(4), process.env.EVENTS ?? "480", process.env.RATE ?? "120"]
  }
  // The same arguments as bench.ts's runPhase: no --capture, and --seconds only for idle.
  return [helper, "phase", "--pid", String(pid), "--name", base, ...(base === "idle" ? ["--seconds", IDLE_SECONDS] : [])]
}

const XCTRACE_START_TIMEOUT_MS = 30_000

// Starts an xctrace recording of the app and returns once tracing has started (xctrace posts a Darwin notification then).
async function startXctrace(spec: string) {
  const seconds = xctracePhases.get(spec)
  if (seconds === undefined) return undefined
  const notification = `ghia.xctrace.started.${process.pid}.${spec.replace(/[^a-z0-9]/gi, "")}`
  const waiter = Bun.spawn(["notifyutil", "-1", notification], { stdout: "ignore", stderr: "ignore" })
  await Bun.sleep(300)
  const output = `${xctracePrefix}.${spec}.trace`
  const args = ["xctrace", "record", "--template", process.env.XCTRACE_TEMPLATE ?? "CPU Counters", "--attach", String(pid), "--time-limit", `${seconds}s`, "--no-prompt", "--notify-tracing-started", notification, "--output", output]
  if (process.env.XCTRACE_OPTIONS) args.push("--recording-options", process.env.XCTRACE_OPTIONS)
  const tracer = Bun.spawn(["xcrun", ...args], { stdout: "ignore", stderr: "pipe" })
  let timer: ReturnType<typeof setTimeout> | undefined
  const outcome = await Promise.race([
    waiter.exited.then(() => "started" as const),
    tracer.exited.then(() => "exited" as const),
    new Promise<"timeout">((resolve) => {
      timer = setTimeout(() => resolve("timeout"), XCTRACE_START_TIMEOUT_MS)
    }),
  ])
  clearTimeout(timer)
  if (outcome === "started") return tracer
  waiter.kill()
  if (outcome === "timeout") {
    tracer.kill()
    throw new Error(`xctrace did not start tracing within ${XCTRACE_START_TIMEOUT_MS / 1000} s`)
  }
  throw new Error(`xctrace exited before tracing started: ${await new Response(tracer.stderr).text()}`)
}

async function runPhase(spec: string) {
  const separator = spec.indexOf("@")
  const base = separator < 0 ? spec : spec.slice(0, separator)
  const label = separator < 0 ? base : spec.slice(separator + 1)
  const snapshots: Snapshot[] = []
  snapshots.push(snapshot())
  const timer = setInterval(() => snapshots.push(snapshot()), POLL_MS)
  const own = base.startsWith("own:")
  const command = helperCommand(base)
  const sampleSeconds = samplePhases.get(spec)
  const sampler =
    sampleSeconds === undefined
      ? undefined
      : Bun.spawn(["sample", String(pid), String(sampleSeconds), "1", "-file", `${samplePrefix}.${spec}.txt`], { stdout: "ignore", stderr: "ignore" })
  if (sampler) await Bun.sleep(300)
  const tracer = await startXctrace(spec)
  const child = Bun.spawn(command, { stdout: "pipe", stderr: "pipe" })
  const [stdout, stderr, code] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited])
  clearInterval(timer)
  snapshots.push(snapshot())
  if (sampler) await sampler.exited
  if (tracer) await tracer.exited
  if (code !== 0) throw new Error(`${command.join(" ")} failed: ${stderr.trim()}`)
  const result: PhaseResult = own ? fromPoster(base, JSON.parse(stdout)) : (JSON.parse(stdout) as PhaseResult)

  const benchInstructions = instructionsOf(result.rusageAfter) - instructionsOf(result.rusageBefore)
  const tail = instructionsOf(result.rusageAfterTail) - instructionsOf(result.rusageAfter)
  const seconds = (result.rusageAfter.tNs - result.rusageBefore.tNs) / 1e9
  const firstIndex = nearestIndex(snapshots, result.rusageBefore.tNs)
  const lastIndex = nearestIndex(snapshots, result.rusageAfter.tNs)
  const first = snapshots[firstIndex]!
  const last = snapshots[lastIndex]!
  const snapshotWindowSeconds = (last.tNs - first.tNs) / 1e9

  const totals: ProcessTotals = {} as ProcessTotals
  for (const field of PROCESS_FIELDS) totals[field] = last.process[field] - first.process[field]
  // Levels are not differenced: they are read at the snapshot nearest the after-instant, as the counters end there.
  for (const field of LEVEL_FIELDS) totals[field] = last.process[field]

  const mainId = [...last.threads.keys()].reduce((lowest, id) => (BigInt(id) < BigInt(lowest) ? id : lowest))
  const deltas = threadDeltas(snapshots, firstIndex, lastIndex, mainId)
  const tierCount = Math.max(...deltas.map((delta) => delta.tiers.length))
  const threadTotal = deltas.reduce((total, delta) => addTiers(total, delta.tiers), [] as Tier[])
  const threadAll = sumTiers(threadTotal)
  const mainDelta = deltas.find((delta) => delta.id === mainId)!
  const mainAll = sumTiers(mainDelta.tiers)
  const mainSuperShare = mainAll.cycles > 0 ? mainDelta.tiers[0]!.cycles / mainAll.cycles : 0
  const helperCycles = deltas.filter((delta) => delta.group === "jsc").reduce((total, delta) => total + sumTiers(delta.tiers).cycles, 0)
  const gone = deltas.filter((delta) => delta.exited)
  const reconcile = {
    instructions: totals.instructions - threadAll.instructions,
    cycles: totals.cycles - threadAll.cycles,
    energyNj: totals.energyNj - threadAll.energyNj,
    superInstructions: totals.superInstructions - (threadTotal[0]?.instructions ?? 0),
    superCycles: totals.superCycles - (threadTotal[0]?.cycles ?? 0),
  }

  const title = label === base ? base : `${base} (${label})`
  console.log(`\n=== ${title}: ${m(benchInstructions)}M instructions by the harness's samples in ${seconds.toFixed(3)} s, ${result.inputs.length} inputs; the 0.5 s tail after: ${m(tail)}M`)
  console.log(`  counters window ${snapshotWindowSeconds.toFixed(3)} s (snapshot error: before ${((first.tNs - result.rusageBefore.tNs) / 1e6).toFixed(1)} ms, after ${((last.tNs - result.rusageAfter.tNs) / 1e6).toFixed(1)} ms); ${snapshots.length} snapshots every ${POLL_MS} ms`)

  if (BUCKET_MS > 0) {
    const buckets: number[] = []
    for (let index = firstIndex + 1; index <= lastIndex; index++) {
      const bucket = Math.floor((snapshots[index]!.tNs - first.tNs) / 1e6 / BUCKET_MS)
      buckets[bucket] = (buckets[bucket] ?? 0) + (snapshots[index]!.process.instructions - snapshots[index - 1]!.process.instructions)
    }
    console.log(`  timeline, M instructions per ${BUCKET_MS} ms: ${Array.from(buckets, (value) => ((value ?? 0) / 1e6).toFixed(0)).join(" ")}`)
  }

  printThreadTable(deltas, tierCount)

  const pipc = totals.cycles > 0 ? (totals.instructions / totals.cycles).toFixed(2) : "-"
  const superIpc = totals.superCycles > 0 ? (totals.superInstructions / totals.superCycles).toFixed(2) : "-"
  console.log("  process (proc_pid_rusage v6, same instants):")
  console.log(`    instructions ${m(totals.instructions)}M  cycles ${m(totals.cycles)}M  IPC ${pipc};  Super: ${m(totals.superInstructions)}M instr ${m(totals.superCycles)}M cycles IPC ${superIpc}, ${((totals.superCycles / totals.cycles) * 100).toFixed(1)}% of cycles`)
  console.log(`    cpu ${m(totals.userNs + totals.systemNs)} ms (user ${m(totals.userNs)} system ${m(totals.systemNs)})  runnable ${m(totals.runnableNs)} ms  energy ${m(totals.energyNj)} mJ (Super ${m(totals.superEnergyNj)})`)
  console.log(`    footprint ${mib(totals.footprintBytes)} MiB (max ${mib(totals.maxFootprintBytes)})`)
  console.log(`    qos cpu ms: interactive ${m(totals.qosUserInteractiveNs)} initiated ${m(totals.qosUserInitiatedNs)} default ${m(totals.qosDefaultNs)} utility ${m(totals.qosUtilityNs)} background ${m(totals.qosBackgroundNs)} maintenance ${m(totals.qosMaintenanceNs)} legacy ${m(totals.qosLegacyNs)}`)
  console.log(`    context switches ${totals.contextSwitches}  interrupt wakeups ${totals.interruptWakeups}  pkg idle wakeups ${totals.pkgIdleWakeups}`)
  console.log(`  main thread: ${m(mainAll.cycles)}M cycles, IPC ${ipc(mainAll)}, Super share of its cycles ${(mainSuperShare * 100).toFixed(1)}%;  JSC/Bun helper threads: ${m(helperCycles)}M cycles`)
  const gap = (value: number, whole: number) => `${m(value)}M (${whole > 0 ? ((value / whole) * 100).toFixed(1) : "-"}%)`
  console.log(`  reconciliation, process minus sum of polled threads: instructions ${gap(reconcile.instructions, totals.instructions)}, cycles ${gap(reconcile.cycles, totals.cycles)}, Super cycles ${gap(reconcile.superCycles, totals.superCycles)}, energy ${gap(reconcile.energyNj, totals.energyNj)}; ${gone.length} thread(s) exited during the window${gone.length > 0 ? ` (${exitedSummary(gone)})` : ""}`)

  const jsonl = process.env.JSONL
  if (jsonl) {
    const record = {
      ...runMeta,
      phase: base,
      label,
      pid,
      tNsBefore: result.rusageBefore.tNs,
      tNsAfter: result.rusageAfter.tNs,
      seconds,
      counterSeconds: snapshotWindowSeconds,
      inputs: result.inputs.length,
      benchInstructions,
      tailInstructions: tail,
      snapshots: snapshots.length,
      pollMs: POLL_MS,
      loadAverage: loadavg(),
      mainId,
      process: totals,
      main: { cycles: mainAll.cycles, instructions: mainAll.instructions, superCycles: mainDelta.tiers[0]!.cycles },
      helperCycles,
      reconcile,
      threads: deltas,
    }
    appendFileSync(jsonl, JSON.stringify(record) + "\n")
  }

  const phaseLog = process.env.PHASE_LOG
  if (phaseLog) {
    const cpuMs = deltas.reduce((total, delta) => total + sumTiers(delta.tiers).cpuNs, 0) / 1e6
    const line = `${base} ${(result.rusageBefore.tNs / 1e9).toFixed(6)} ${(result.rusageAfter.tNs / 1e9).toFixed(6)} cpu_ms=${cpuMs.toFixed(1)} main_ms=${(mainAll.cpuNs / 1e6).toFixed(1)} instr_m=${(benchInstructions / 1e6).toFixed(1)}\n`
    appendFileSync(phaseLog, line)
  }
}

for (const spec of phases) await runPhase(spec)
