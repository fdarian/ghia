---
"@ghia/native": patch
---

A hover on an element with a `mouseenter`, `mouseover` or `pointerenter` listener (or under a `window` or `document` `mouseover` listener) that only changes how elements paint is a patched frame like any other paint hover, no longer a frame built whole. The frame never waited for the handler: what it writes afterwards is a commit, patched when it only paints and built whole when it lays out.
