---
"@ghia/native": minor
---

A hover that only paints is a patched frame on a `position: relative` or `absolute` card with `z-index: auto` that holds positioned children (a Tailwind `relative` card with an `absolute` badge, a `relative` row with a `relative` dot). Such a card paints as a stacking context at 0 (CSS 2.1 Appendix E), so what is lifted in it stays in it; this holds while nothing in it can have a `z-index` other than 0 (in its style, any state or container block, a `var()`, an animation, Motion, or a transition list that can match `z-index`), no animation or transition (a script's `element.animate()` included) is running or filling on a `z-index` in it or on a `visibility` in or above it, and not under an element that sets `visibility` (in any block, an animation or Motion). Where one can, the card is built whole as before. Paint, hit and tab order are unchanged. A static row with a `relative` child is still built whole.
