---
"@ghia/native": patch
---

macOS: a window opens about 11 ms faster (it no longer asks AppKit for its native tab group), the first frame no longer loads the system font for the root scroller's line height (about 1.5 ms, 30M instructions on the perf-gate mount), and a window that has presented nothing for a second gives back the spare drawables of its Metal layer (about 7 MiB of footprint at 1x after a burst of frames). A `<virtual-list>` or scroller that gets a line-based wheel delta resolves its line height at that wheel tick.
