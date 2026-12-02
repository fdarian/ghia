---
"@ghia/native": patch
---

A hover on a row inside an in-flow `overflow: auto` or `scroll` div is a patched frame again where nothing runs on it, and a hover that starts a colour transition there is declined as `RunningInScroller` instead of `Outside`: an element above a scroller, a `position: sticky` or `fixed` box, a `display: contents` box, a collapsed table, a virtual list, an `<anchored>`, a `highlight`, a `layout` box or an `onScroll` listener on a scroll container is no patch root candidate any more (the scan sees what the build excludes from every record before it enters the element), so the rows below it are patch roots of their own, as the rows of a positioned scroller are
