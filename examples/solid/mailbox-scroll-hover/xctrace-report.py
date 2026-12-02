#!/usr/bin/env python3
"""Reads the CPU Counters (CPU Bottlenecks mode) tables of xctrace traces recorded by live-ab-tiers.sh (XCTRACE_PHASES).

  xctrace-report.py bottlenecks <trace>...     per thread group: cycles, front-end (Instruction Delivery), back-end (Instruction Processing),
                                               discarded (flushed work, branch mispredicts) and useful (retired) shares of the issue bandwidth
  xctrace-report.py bottleneck-stacks <trace> [--bun-symbols PATH] [--top N]
                                               the CountingModeSamples table (a stack per high-bottleneck sample), bucketed by binary image and symbol

The MetricTable rows are the intervals between context switches: a cycle count and, for each of four slot-based bottleneck fractions
that sum to 1, the share of the issue bandwidth lost to it. Weighting a fraction by the interval's cycles gives the share per thread.
"""
import collections
import re
import subprocess
import sys
import xml.etree.ElementTree as ET


def export(trace, schema):
    out = subprocess.run(
        ["xcrun", "xctrace", "export", "--input", trace, "--xpath", f'/trace-toc/run[@number="1"]/data/table[@schema="{schema}"]'],
        capture_output=True, text=True, check=True,
    ).stdout
    return ET.fromstring(out)


class Refs:
    """xctrace XML writes an element once with an id and later rows point at it with ref."""

    def __init__(self):
        self.table = {}

    def resolve(self, element):
        for sub in element.iter():
            if "id" in sub.attrib:
                self.table[sub.attrib["id"]] = sub
        return self.table[element.attrib["ref"]] if "ref" in element.attrib else element


def thread_group(name):
    if name.startswith("Main Thread"):
        return "main"
    if re.match(r"(Heap Helper|JSC Heap|JIT Worklist|JSCWarmUp|mi-scavenger|Bun Pool|Bun Thread|DFG|FTL|Wasm)", name):
        return "jsc"
    return "other"


def bottleneck_rows(trace):
    refs = Refs()
    for row in export(trace, "MetricTable").find("node").findall("row"):
        cells = [refs.resolve(child) for child in row]
        yield {
            "metric": cells[2].text,
            "thread": cells[4].attrib["fmt"],
            "value": float(cells[6].text),
            "core": cells[7].attrib["fmt"],
        }


def report_bottlenecks(trace):
    cycles = collections.defaultdict(float)
    slots = collections.defaultdict(lambda: collections.defaultdict(float))
    pending = None
    orphans = 0
    # The five rows of an interval come in order: cycle, then the four fractions.
    for row in bottleneck_rows(trace):
        if row["metric"] == "cycle":
            pending = row
            key = (thread_group(row["thread"]), "S" if "S Core" in row["core"] else "P")
            cycles[key] += row["value"]
            continue
        if pending is None:
            # A table that starts on a fraction row has no cycle count to weight it by.
            orphans += 1
            continue
        key = (thread_group(row["thread"]), "S" if "S Core" in row["core"] else "P")
        slots[key][row["metric"]] += row["value"] * pending["value"]
    if orphans:
        print(f"{trace}: skipped {orphans} fraction row(s) before the first cycle row", file=sys.stderr)
    print(f"== {trace}")
    print(f"{'group':6} {'core':4} {'Mcycles':>9} {'front-end%':>10} {'back-end%':>10} {'discard%':>9} {'useful%':>8}")
    for group in ("main", "jsc", "other"):
        for core in ("S", "P", None):
            keys = [(group, core)] if core else [(group, "S"), (group, "P")]
            total = sum(cycles[key] for key in keys)
            if total == 0:
                continue
            share = lambda metric: 100 * sum(slots[key][metric] for key in keys) / total
            print(f"{group:6} {core or 'all':4} {total / 1e6:9.1f} {share('delivery'):10.1f} {share('processing'):10.1f} {share('discarded'):9.1f} {share('useful'):8.1f}")


def demangle(name):
    """Enough of Rust's v0 mangling to read crate::module::function: the length-prefixed identifiers, in order."""
    if not name.startswith("_R"):
        return name
    skip = re.compile(r"B[0-9a-zA-Z]*_|s[0-9a-zA-Z]*_")
    parts, index = [], 2
    while index < len(name):
        match = skip.match(name, index)
        if match:
            index = match.end()
            continue
        match = re.compile(r"(\d+)_?").match(name, index)
        if match and match.group(1) != "0":
            length = int(match.group(1))
            parts.append(name[match.end():match.end() + length])
            index = match.end() + length
        else:
            index += 1
    return "::".join(parts) if parts else name


def bucket_of(frame):
    """(bucket, symbol) of a leaf frame: JIT code has no binary; the Bun executable is JSC; the .node is Ghia and GPUI Rust."""
    name, binary = frame
    if binary is None:
        return "JIT/unknown", "(jit)"
    if binary.endswith(".node") or binary.startswith("Mailbox-GPUI"):
        symbol = demangle(name)
        crate = symbol.split("::")[0]
        if crate.startswith("gpuix_native") or crate.startswith("ghia"):
            return "Ghia Rust", symbol
        if crate.startswith("gpui") or crate.startswith("taffy") or crate.startswith("zed"):
            return "GPUI Rust", symbol
        if crate in ("core", "alloc", "std", "hashbrown", "smallvec"):
            return "Rust std", symbol
        return "other Rust/C in addon", symbol
    if binary.startswith("Mailbox-Ghia"):
        return "Bun/JSC", re.sub(r"\(.*", "", name)
    return f"system {binary}", name


def stack_rows(trace, schema="CountingModeSamples"):
    refs = Refs()
    for row in export(trace, schema).find("node").findall("row"):
        cells = [refs.resolve(child) for child in row]
        frames = []
        for frame in cells[4]:
            frame = refs.resolve(frame)
            binary = frame.find("binary")
            frames.append((frame.attrib.get("name", ""), refs.resolve(binary).attrib.get("name") if binary is not None else None))
        yield {"thread": cells[2].attrib["fmt"], "remark": cells[3].attrib["fmt"], "weight": float(cells[5].text) / 1e6, "frames": frames}


def report_stacks(trace, top):
    by_remark = collections.defaultdict(lambda: collections.defaultdict(float))
    symbols = collections.defaultdict(lambda: collections.defaultdict(float))
    totals = collections.defaultdict(float)
    for row in stack_rows(trace):
        if thread_group(row["thread"]) != "main" or not row["frames"]:
            continue
        bucket, symbol = bucket_of(row["frames"][0])
        by_remark[row["remark"]][bucket] += row["weight"]
        symbols[row["remark"]][(bucket, symbol)] += row["weight"]
        totals[row["remark"]] += row["weight"]
    print(f"== {trace}: main-thread 1 ms samples flagged with a remark (ms)")
    for remark in sorted(totals):
        print(f"-- {remark}: {totals[remark]:.0f} ms")
        for bucket, weight in sorted(by_remark[remark].items(), key=lambda item: -item[1]):
            print(f"   {bucket:32} {weight:6.0f} ms {100 * weight / totals[remark]:5.1f}%")
        for (bucket, symbol), weight in sorted(symbols[remark].items(), key=lambda item: -item[1])[:top]:
            print(f"     {weight:5.0f}  [{bucket}] {symbol[:110]}")


if __name__ == "__main__":
    command = sys.argv[1]
    if command == "bottlenecks":
        for trace in sys.argv[2:]:
            report_bottlenecks(trace)
    elif command == "stacks":
        for trace in sys.argv[2:]:
            report_stacks(trace, 12)
    else:
        sys.exit(f"unknown command {command}")
