---
"@ghia/native": patch
---

Scroll perf: a wheel step over a `div` scroller that brings a child culling left out into reach builds that child where it is in the translate (`getPatchCounters().scrollPatch.runsRebuilt`), instead of drawing a frame built whole
