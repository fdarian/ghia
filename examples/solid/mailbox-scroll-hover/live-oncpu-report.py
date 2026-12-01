#!/usr/bin/env python3
"""On-CPU main-thread profile of the bench's type and navigate phases, Ghia against GPUI.

  python3 live-oncpu-report.py <run dir> [--top N]

<run dir> is the output of `SAMPLE=1 live-ab-tiers.sh`: runs.jsonl plus <arm>-<pair>.<phase@label>.txt `sample` files for type@steady,
navigate@steady and idle@post. Per sample file only the main thread's call graph is read. A sample whose leaf frame is a blocking wait
(mach_msg*, __psynch_cvwait, kevent, semaphore waits, ...) is dropped, which leaves the samples where the thread was on a CPU.

  calibration   on-CPU samples x 1 ms against the main thread's CPU ms of the same phase (live-phase.ts counters)
  buckets       each on-CPU sample goes to one bucket: malloc/free/memmove when the leaf is an allocator or memcpy, else the bucket of
                the innermost frame that a pattern below matches (Ghia: every frame under apply_batch is applyBatch). The samples of
                idle@post, per second, times the seconds the sample ran beyond the phase, are subtracted (the sampler covers a little
                idle before and after the keys). ms per key = share of the (net) on-CPU samples x the main thread's CPU ms / keys.
  symbols       leaf self time by symbol (Rust v0 names reduced to their last identifiers).
"""
import json
import re
import sys
from collections import Counter, defaultdict
from pathlib import Path

KEYS = {"type": 32, "navigate": 30}

WAIT_LEAVES = re.compile(
    r"^(mach_msg2?(_trap|_overwrite)?|mach_msg_overwrite|__psynch_cvwait|__psynch_mutexwait|__workq_kernreturn|kevent(64|_id|_qos)?|"
    r"semaphore_(timed)?wait(_trap|_signal_trap)?|__ulock_wait2?|__semwait_signal|__select|select|poll|__sigwait|nanosleep|usleep|"
    r"__wait4|read|__read_nocancel|__recvmsg|swtch_pri|thread_switch|_dispatch_mach_msg_hash|mach_wait_until|__ulock_wait)$"
)

ALLOC_NAME = re.compile(r"^(__rust_(alloc|dealloc|realloc)\w*|__rdl_\w+|mi_\w+)$")
ALLOC_MEM = re.compile(r"^(_platform_(memmove|memcpy|memset|bzero|memcmp)|__bzero|memmove|memcpy|memset)$")


def is_allocator_leaf(name, lib):
    if "libsystem_malloc" in lib:
        return True
    return bool(ALLOC_NAME.match(name)) or (("libsystem_platform" in lib) and bool(ALLOC_MEM.match(name)))


# (name, regex on the symbol, regex on the library). A frame matches a bucket when either one does. Order matters inside one frame.
BUCKETS = [
    ("Metal encode/present", r"metal_renderer|MetalRenderer|nextDrawable|CAMetalLayer|MTL|AGX|IOGPU|IOAccel|IOSurface", r"Metal|AGX|IOGPU|IOAccel|MPS|libMTL"),
    ("text shaping / CoreText", r"text_system|layout_line|shape_line|shape_text|CTLine|CTFont|CTRun|TTypesetter|TLine|TRun|TFont|TShaper|OTL::|TGlyph|CGGlyph|CGFont|CGBitmap|"
     r"raster_bounds|rasterize|glyph|gpuix_native\d+text|\d+atomic_inline|\d+inline", r"CoreText|FontServices|FontParser|libFontParser"),
    ("GPUI layout (taffy)", r"taffy|compute_layout|request_layout|LayoutEngine|layout_as_root|layout_root|gpuix_native\d+layout|measure", r"^$"),
    ("GPUI prepaint/paint/scene", r"prepaint|paint|Scene|scene|BoundsTree|bounds_tree|insert_primitive|Hitbox|\d+sticky|reuse_", r"^$"),
    ("Ghia build_element/render (GPUI: app render)", r"build_element|build_plan|build_content|build_virtual|build_patch|GpuixView|\d+retain|\d+tape|replay|resolve_style|style_desc|StyleDesc|"
     r"gpuix_native\d+style|state_styles|retained_tree|Render\d+render|\d+Mailbox|processor|\d+input\d|TextInput|apply_filter|state_style", r"^$"),
    ("napi/Bun glue (addon side)", r"napi|tick_c_callback|GpuixRenderer\d+tick|sync_dispatch|pump_events|native_callb|call_js|threadsafe|gpuix_native\d+events|gpuix_native\d+focus|gpuix_native\d+forms|"
     r"EventPayload|element_tree", r"^$"),
    ("JS (JSC/Bun, unsymbolicated)", r"^\?\?\?$|JSC|WTF::|^bun", r"^$"),
    ("CA/AppKit/event handling", r"CA::|^NS|^_NS|^-\[|^\+\[|^CF|^__CF|^_CF|TSM|IMK|^_DPS|ReceiveNextEvent|gpui_macos|objc_msgSend|^_dispatch|^dispatch_|^__dispatch|^_os_|^os_",
     r"AppKit|QuartzCore|HIToolbox|CoreFoundation|Foundation|CoreGraphics|SkyLight|libdispatch|libobjc|HIServices|ApplicationServices|CoreVideo|CoreUI|IOKit|CarbonCore|libxpc|libsystem_trace|CoreServices|RunningBoard|libswift|TextInput|InputMethod"),
]
# Inclusive time: a sample counts once for every entry whose pattern matches any frame of its stack (raw symbol, or library for the second).
INCLUSIVE = [
    ("handle_key_event (AppKit key delivery into the app)", r"handle_key_event", None),
    ("  JS handlers called from native (sync_dispatch::call)", r"sync_dispatch7backend4call", None),
    ("  GPUI/Ghia dispatch_event", r"6Window14dispatch_event|dispatch_keystroke", None),
    ("App::flush_effects", r"flush_effects", None),
    ("step_window (display-link frame step)", r"step_window", None),
    ("Window::draw", r"6Window4draw(?![a-z_])", None),
    ("  build_next_frame (layout, prepaint, paint)", r"build_next_frame", None),
    ("  Metal draw_frame", r"10draw_frame|draw_frame", None),
    ("tick / pump_events (Ghia tick_c_callback)", r"GpuixRenderer4tick|tick_c_callback", None),
    ("applyBatch", r"apply_batch", None),
    ("text layout (layout_line)", r"layout_line", None),
    ("CoreText / FontParser (any frame)", None, r"CoreText|FontParser"),
]
APPLY = re.compile(r"apply_batch|applyBatch|BatchOp")
OTHER = "other"
ALLOC = "malloc/free/memmove"
ORDER = [b[0] for b in BUCKETS] + [ALLOC, OTHER]
APPLY_BUCKET = "Ghia applyBatch/retained tree"
ORDER.insert(0, APPLY_BUCKET)
COMPILED = [(name, re.compile(sym), re.compile(lib)) for name, sym, lib in BUCKETS]

LINE = re.compile(r"^([ +!:|]*?)(\d+) (.*)$")
MAIN = re.compile(r"^    \d+ Thread_\d+.*(Main Thread|com\.apple\.main-thread)")


def readable(frame):
    if not frame.startswith("_R"):
        return re.sub(r"\(.*", "", frame)[:90]
    text = re.sub(r"C[a-z][0-9A-Za-z]{5,}_", "", frame)
    identifiers, position = [], 0
    while position < len(text):
        if text[position].isdigit():
            end = position
            while end < len(text) and text[end].isdigit():
                end += 1
            length = int(text[position:end])
            candidate = text[end:end + length]
            if length > 0 and len(candidate) == length and re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", candidate):
                identifiers.append(candidate)
                position = end + length
                continue
        position += 1
    return "::".join(identifiers[-3:]) if identifiers else frame[:90]


def parse_frame(rest):
    rest = re.sub(r"\s+\+\s+\d+\s+\[0x[0-9a-f]+\]$", "", rest)
    m = re.match(r"^(.*?)\s+\(in ([^)]*)\)(.*)$", rest)
    if not m:
        return rest.strip(), ""
    name, lib, tail = m.group(1), m.group(2), m.group(3)
    if name == "???":
        offset = re.search(r"load address 0x[0-9a-f]+ \+ (0x[0-9a-f]+)", tail)
        name = f"???+{offset.group(1)}" if offset else name
    return name, lib


def main_stacks(path):
    """Yields (self sample count, [(symbol, lib)] from the root to the leaf) for the main thread."""
    lines = Path(path).read_text(errors="replace").split("\n")
    start = next(i for i, line in enumerate(lines) if MAIN.match(line))
    stack, nodes = [], []
    for line in lines[start:]:
        if re.match(r"^    \d+ Thread_", line) and nodes:
            break
        m = LINE.match(line)
        if not m:
            continue
        depth, count = len(m.group(1)), int(m.group(2))
        while stack and stack[-1]["depth"] >= depth:
            stack.pop()
        node = {"depth": depth, "count": count, "frame": parse_frame(m.group(3)), "kids": 0}
        if stack:
            stack[-1]["kids"] += count
        stack.append(node)
        nodes.append((node, [n["frame"] for n in stack]))
    for node, frames in nodes:
        own = node["count"] - node["kids"]
        if own > 0:
            yield own, frames


def classify_frame(name, lib):
    base = "???" if name.startswith("???") else name
    for bucket, sym, lib_re in COMPILED:
        if sym.search(base) or (lib_re.pattern != "^$" and lib_re.search(lib)):
            return bucket
    return None


def classify(frames):
    """(bucket, caller bucket for allocator samples)."""
    caller = OTHER
    for name, lib in reversed(frames):
        if name == "<deduplicated_symbol>":
            continue
        bucket = classify_frame(name, lib)
        if bucket:
            caller = bucket
            break
    if any(APPLY.search(name) for name, _ in frames) and caller not in ("text shaping / CoreText", "Metal encode/present"):
        caller = APPLY_BUCKET
    if is_allocator_leaf(*frames[-1][::-1][::-1]):
        return ALLOC, caller
    return caller, caller


def profile(path):
    """Counters for one sample file: total main-thread samples, on-CPU samples, buckets, caller of allocator samples, leaf symbols."""
    total = oncpu = 0
    buckets, alloc_callers, leaves, inclusive = Counter(), Counter(), Counter(), Counter()
    for count, frames in main_stacks(path):
        total += count
        leaf = frames[-1][0]
        if WAIT_LEAVES.match(leaf):
            continue
        oncpu += count
        for label, sym, lib in INCLUSIVE:
            if any((sym and re.search(sym, name)) or (lib and re.search(lib, library)) for name, library in frames):
                inclusive[label] += count
        bucket, caller = classify(frames)
        buckets[bucket] += count
        if bucket == ALLOC:
            alloc_callers[caller] += count
        # Ghia's GPUI is inside the addon (.node), GPUI's own app is the executable: both are "app" so shared symbols line up.
        leaf_lib = "app" if re.search(r"\.node$|^Mailbox-GPUI$", frames[-1][1]) else frames[-1][1]
        leaves[(readable(leaf), leaf_lib)] += count
    return {"total": total, "oncpu": oncpu, "buckets": buckets, "alloc_callers": alloc_callers, "leaves": leaves, "inclusive": inclusive}


# the second type / navigate of the session ran without a sampler; the sampler roughly doubles the main thread's CPU time
UNSAMPLED = {}


def load_runs(out):
    records = [json.loads(line) for line in open(out / "runs.jsonl") if line.strip()]
    runs = {}
    for record in records:
        if record["label"] == "2":
            UNSAMPLED[(record["arm"], record["pair"], record["phase"])] = record
        if re.fullmatch(r"steady\d*", record["label"]):
            runs[(record["arm"], record["pair"], record["phase"], record["label"])] = record
    return runs


def main_cpu_ms(record):
    main = next(t for t in record["threads"] if t["id"] == record["mainId"])
    return sum(t["cpuNs"] for t in main["tiers"]) / 1e6, sum(t["cycles"] for t in main["tiers"]) / 1e6, sum(t["instructions"] for t in main["tiers"]) / 1e6


def analyse(out):
    runs = load_runs(out)
    result = defaultdict(lambda: defaultdict(list))
    for (arm, pair, phase, label), record in sorted(runs.items()):
        if phase not in KEYS:
            continue
        sample = out / f"{arm}-{pair}.{phase}@{label}.txt"
        idle_path = out / f"{arm}-{pair}.idle@post.txt"
        if not sample.exists():
            continue
        data = profile(sample)
        idle = profile(idle_path)
        idle_seconds = idle["total"] / 1000
        extra = max(0.0, data["total"] / 1000 - record["seconds"])
        idle_rate = {key: value / idle_seconds for key, value in idle["buckets"].items()}
        net = Counter({key: max(0.0, data["buckets"][key] - idle_rate.get(key, 0) * extra) for key in set(data["buckets"]) | set(idle_rate)})
        idle_oncpu_rate = idle["oncpu"] / idle_seconds
        sampled_ms, cycles, instr = main_cpu_ms(record)
        cpu_ms, unsampled_cycles, _ = main_cpu_ms(UNSAMPLED[(arm, pair, phase)])
        keys = KEYS[phase]
        net_total = sum(net.values())
        result[(arm, phase)]["runs"].append({
            "pair": pair, "seconds": record["seconds"], "sample_ms": data["total"], "extra_s": extra, "oncpu": data["oncpu"], "idle_rate": idle_oncpu_rate,
            "net_oncpu": net_total, "main_cpu_ms": sampled_ms, "unsampled_ms": cpu_ms, "main_cycles": cycles, "main_instr": instr, "keys": keys,
            "ms_per_key": {key: net[key] / net_total * cpu_ms / keys for key in ORDER},
            "raw_ms_per_key": {key: data["buckets"][key] / keys for key in ORDER},
            "cycles_per_key": {key: net[key] / net_total * unsampled_cycles / keys for key in ORDER}, "unsampled_cycles": unsampled_cycles,
            "sampled_ms_per_key": {key: net[key] / net_total * sampled_ms / keys for key in ORDER},
            "inclusive": {k: data["inclusive"][k] / data["oncpu"] * cpu_ms / keys for k, _, _ in INCLUSIVE},
            "alloc_callers": data["alloc_callers"], "leaves": data["leaves"], "buckets": data["buckets"],
        })
    return result


def mean(values):
    values = list(values)
    return sum(values) / len(values)


def main():
    out = Path(sys.argv[1])
    top = 30
    if "--top" in sys.argv:
        top = int(sys.argv[sys.argv.index("--top") + 1])
    result = analyse(out)
    arms = ["ghia", "gpui"]
    for phase in KEYS:
        keys = KEYS[phase]
        print(f"\n===== {phase} ({keys} keys), steady, main thread, runs: " + ", ".join(f"{a} {len(result[(a, phase)]['runs'])}" for a in arms))
        print("calibration (mean over runs): sample window, on-CPU samples, idle-corrected on-CPU samples, main thread CPU ms (live-phase), ratio")
        for arm in arms:
            runs = result[(arm, phase)]["runs"]
            print(f"  {arm:<5} window {mean(r['sample_ms'] for r in runs):7.0f} ms (phase {mean(r['seconds'] for r in runs) * 1000:.0f})  on-CPU {mean(r['oncpu'] for r in runs):7.0f}"
                  f"  net {mean(r['net_oncpu'] for r in runs):7.0f}  main CPU sampled {mean(r['main_cpu_ms'] for r in runs):6.1f} ms (unsampled {mean(r['unsampled_ms'] for r in runs):5.1f})  ratio gross {mean(r['oncpu'] / r['main_cpu_ms'] for r in runs):.2f} net {mean(r['net_oncpu'] / r['main_cpu_ms'] for r in runs):.2f}"
                  f"  per-run ratios " + " ".join(f"{r['oncpu'] / r['main_cpu_ms']:.2f}" for r in runs)
                  + f"  main Mcycles {mean(r['main_cycles'] for r in runs):.0f} Minstr {mean(r['main_instr'] for r in runs):.0f}")
        print(f"\nms per key by bucket: net on-CPU share x the UNSAMPLED main CPU ms of the same session's 2nd {phase} / {keys}; 'as sampled' scales by the sampled phase's CPU ms; raw = on-CPU samples x 1 ms / keys")
        print(f"   {'bucket':<48}{'ghia':>8}{'gpui':>8}{'diff':>8}   {'gh smpl':>8}{'gp smpl':>8}{'diff':>7}   {'ghia raw':>9}{'gpui raw':>9}")
        sums = [0.0, 0.0]
        for bucket in ORDER:
            g = mean(r["ms_per_key"][bucket] for r in result[("ghia", phase)]["runs"])
            p = mean(r["ms_per_key"][bucket] for r in result[("gpui", phase)]["runs"])
            gs = mean(r["sampled_ms_per_key"][bucket] for r in result[("ghia", phase)]["runs"])
            ps = mean(r["sampled_ms_per_key"][bucket] for r in result[("gpui", phase)]["runs"])
            gr = mean(r["raw_ms_per_key"][bucket] for r in result[("ghia", phase)]["runs"])
            pr = mean(r["raw_ms_per_key"][bucket] for r in result[("gpui", phase)]["runs"])
            sums[0] += g
            sums[1] += p
            if max(abs(g), abs(p), gr, pr) >= 0.005:
                print(f"   {bucket:<48}{g:8.3f}{p:8.3f}{g - p:8.3f}   {gs:8.3f}{ps:8.3f}{gs - ps:7.3f}   {gr:9.3f}{pr:9.3f}")
        print(f"   {'sum':<48}{sums[0]:8.3f}{sums[1]:8.3f}{sums[0] - sums[1]:8.3f}")
        print(f"\nMcycles per key by bucket (share x the unsampled main thread's cycles of the 2nd {phase}: ghia {mean(r['unsampled_cycles'] for r in result[('ghia', phase)]['runs']):.0f}M, gpui {mean(r['unsampled_cycles'] for r in result[('gpui', phase)]['runs']):.0f}M)")
        sums = [0.0, 0.0]
        for bucket in ORDER:
            g = mean(r["cycles_per_key"][bucket] for r in result[("ghia", phase)]["runs"])
            p = mean(r["cycles_per_key"][bucket] for r in result[("gpui", phase)]["runs"])
            sums[0] += g
            sums[1] += p
            if max(abs(g), abs(p)) >= 0.005:
                print(f"   {bucket:<48}{g:8.3f}{p:8.3f}{g - p:8.3f}")
        print(f"   {'sum':<48}{sums[0]:8.3f}{sums[1]:8.3f}{sums[0] - sums[1]:8.3f}")
        print("inclusive on-CPU time per key (ms, unsampled scale; nested entries overlap):")
        for label, _, _ in INCLUSIVE:
            g = mean(r["inclusive"][label] for r in result[("ghia", phase)]["runs"])
            p = mean(r["inclusive"][label] for r in result[("gpui", phase)]["runs"])
            print(f"   {label:<56}{g:8.3f}{p:8.3f}{g - p:8.3f}")
        print("malloc/free/memmove samples by the bucket of their caller (ms per key, raw samples / keys):")
        for arm in arms:
            callers = Counter()
            for r in result[(arm, phase)]["runs"]:
                for key, value in r["alloc_callers"].items():
                    callers[key] += value / keys / len(result[(arm, phase)]["runs"])
            print(f"   {arm:<5} " + "; ".join(f"{k} {v:.3f}" for k, v in callers.most_common()))

        leaves = {}
        for arm in arms:
            merged = Counter()
            total = 0
            for r in result[(arm, phase)]["runs"]:
                merged.update(r["leaves"])
                total += r["oncpu"]
            leaves[arm] = (merged, total, len(result[(arm, phase)]["runs"]))
        for arm in arms:
            merged, total, n = leaves[arm]
            print(f"\ntop {top} self-time symbols, {arm} main thread, on-CPU ({total} samples over {n} runs; ms/key = samples / runs / {keys})")
            other_arm = [a for a in arms if a != arm][0]
            other = leaves[other_arm][0]
            other_n = leaves[other_arm][2]
            for (name, lib), count in merged.most_common(top):
                theirs = other.get((name, lib), 0) / other_n / keys
                mine = count / n / keys
                flag = ""
                if theirs > 0 and mine > theirs * 1.3 and arm == "ghia":
                    flag = f"  <- in both, ghia {mine:.3f} vs gpui {theirs:.3f} ms/key ({mine / theirs:.1f}x)"
                elif theirs > 0:
                    flag = f"  (both: {other_arm} {theirs:.3f})"
                print(f"   {count / total * 100:5.1f}%  {mine:6.3f}  {name[:70]:<70} [{lib[:22]}]{flag}")
        shared = []
        for (name, lib) in set(leaves["ghia"][0]) & set(leaves["gpui"][0]):
            if lib == "app" or lib.startswith("lib") or lib in ("CoreText",):
                g = leaves["ghia"][0][(name, lib)] / leaves["ghia"][2] / keys
                p = leaves["gpui"][0][(name, lib)] / leaves["gpui"][2] / keys
                if max(g, p) >= 0.03:
                    shared.append((g - p, g, p, name, lib))
        shared.sort(reverse=True)
        print(f"\nsymbols in both apps (GPUI code in the addon vs in the app, system libs), ms/key, largest Ghia-GPUI differences (>= 0.03 in one):")
        for diff, g, p, name, lib in shared[:12] + [("-", "-", "-", "...", "")] + shared[-6:]:
            print(f"   {name[:62]:<62} [{lib[:14]}]  ghia {g if g == '-' else format(g, '.3f')}  gpui {p if p == '-' else format(p, '.3f')}  diff {diff if diff == '-' else format(diff, '+.3f')}")
        js = Counter()
        for (name, lib), count in leaves["ghia"][0].items():
            if name.startswith("???+"):
                js[f"bun +0x{int(name[4:], 16) // 0x400 * 0x400:x}"] += count
            elif name == "???":
                js["JIT code / unmapped (<unknown binary>)"] += count
        print(f"\nGhia JS-bucket leaves grouped (samples over {leaves['ghia'][2]} runs; the Bun binary is stripped, offsets are into Mailbox-Ghia): " + "; ".join(f"{k} {v}" for k, v in js.most_common(10)))
        alloc = {a: sum(v for (name, lib), v in leaves[a][0].items() if is_allocator_leaf(name, lib)) / leaves[a][1] * 100 for a in arms}
        print(f"\nallocator/memcpy leaf share of on-CPU samples: ghia {alloc['ghia']:.1f}%  gpui {alloc['gpui']:.1f}%")


if __name__ == "__main__":
    main()
