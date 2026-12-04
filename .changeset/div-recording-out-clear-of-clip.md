---
"@ghia/native": patch
---

Scroll perf: a wheel step over a `div` scroller builds a root whose recording ran out of its region only when culling would keep it where the scroll puts it, and moves it as it is when culling would leave it out (`getPatchCounters().scrollPatch.runsUncovered` and `runsApart`). A chat of 500 messages: the worst tick of a wheel run 97M to 31M instructions.
