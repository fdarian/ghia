---
"@ghia/native": patch
---

macOS: a hover on a row inside an `overflow: auto` or `scroll` div that transitions a colour (Tailwind's `transition-colors`) is a patched frame, as is each tick of its run, where the hover and every tick were frames built whole (`unpatchable.RunningInScroller`, which is gone). A wheel step while the run goes on is a frame built whole (`scrollPatch.reasons.Clock`), and the translate is back when the run ends. A running row that a scroll took wholly out of its scroller's clip is built whole too (`Hover:OutsideClip`, `Commit:OutsideClip`), so the picture and the operation log agree with a frame built whole; an idle row outside the clip stays patched. The 20 crossings of the perf gate's `hover-scroller-transition` are 20 patched frames of 72 units where they were 20 frames built whole (1544 elements built, 4860 skipped, before; 144 built, none skipped, after).
