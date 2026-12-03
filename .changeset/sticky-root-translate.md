---
"@ghia/native": patch
---

macOS: a `position: sticky` header in a `div` scroller no longer makes every wheel tick a whole frame (the sticky feed of examples/solid/plain-scroll drew 0 of 720 ticks as a translate). The header is a root of the scroller that the translate builds where it is stuck when it meets the clip (`getPatchCounters().scrollPatch.runsRebuilt`) and moves with the content when it is clear of it, so the picture, the boxes (`getBoundingClientRect` of the stuck header too) and the hits are what the translate off gives. A sticky box that is no root of the scroller still holds the translate (`NotRelocatable.layered`).
