---
"ghia": patch
"@ghia/native": patch
---

`ghia dev` with a plugin that injects tags no longer loads `@ghia/native` twice: the prelude (the app id and `dom-globals`) is one virtual module, `virtual:ghia/prelude`, so Vite externalizes `@ghia/native` for it as for the entry, instead of inlining the package's modules into the runner beside the ones the entry loads natively (119 modules evaluated twice, and `ownerDocument` threw "The document has not been created yet"). The document readers of `@ghia/native` also go through the `globalThis` slot that every copy of the module shares, so a second copy (`bun --hot`) agrees on the document.
