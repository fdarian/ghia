---
"@ghia/native": minor
"@ghia/react": minor
"@ghia/solid": minor
---

The document can be written before the first `render()` in Solid and React, as in a browser: `document.createElement`, `document.head.appendChild(style)`, `el.textContent = css`, `document.getElementById(...)` and `document.body.appendChild(portalHost)` work with no root, and the first root of the window mounts those same objects (`document.documentElement`, `head`, `body`, everything in them, their attributes, style, listeners and observers), so a `<style>` added before `render()` applies its sheet and a `const body = document.body` held from before is the mounted one. An adapter registers its node factory with `registerNodeFactory(name, factory)` from `@ghia/native/host` (the factory also makes the document's pre-render `<html>`, `<head>` and `<body>`: `createDocumentElements(document)`) and takes them at the root's mount with `takePreRenderDocumentElements(renderer, name)`; with several adapters registered `document.createElement` throws and names them, and with none (native-only tests) the document keeps its JS-only stand-ins. Imported CSS is still appended to `head` at the mount, so it follows what was written to `head` before `render()`
