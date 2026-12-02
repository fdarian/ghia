---
"@ghia/native": patch
---

A hover on a row inside an in-flow `overflow: auto` or `scroll` div is a patched frame, where it was built whole (`unpatchable.Outside`): a candidate that holds an element the build excludes from every record (a scroller, a `position: sticky` or `fixed` box, a `display: contents` box, a collapsed table, a virtual list, an `<anchored>`, a `highlight`, a `layout` box or an `onScroll` listener on a scroll container) is refused up front, so the rows below it are patch roots of their own, as the rows of a positioned scroller are
