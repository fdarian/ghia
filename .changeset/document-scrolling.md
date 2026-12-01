---
"@ghia/native": minor
---

The document scrolls through `<html>`, as in a browser. Content taller than the window overflows `<body>` (which stays 100% high) and scrolls the viewport with the wheel, the keys, a bar, `scrollIntoView` and `scrollTo` on the root; `position: fixed` boxes stay put, and an app that fits the window (`height: 100%`, `h-screen`) has no range and no bar. The viewport takes its `overflow` from `<html>`, or from `<body>` when `<html>`'s is `visible` (so `body { overflow: hidden }` is a scroll lock that code can still scroll past), `visible` becoming `auto` and `clip` `hidden`, and the canvas takes `<body>`'s background when `<html>` has none. `getComputedStyle` answers with what was declared. `window.scrollTo`, `scrollX` and the document's `scroll` event come next.
