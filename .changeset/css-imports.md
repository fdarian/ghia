---
"@ghia/native": minor
"ghia": minor
---

A bare CSS import applies as a stylesheet: `import "./app.css"` (any language Vite compiles, PostCSS, CSS modules with their class maps) adds one `<style>` to the head of every window's document, before the body's `<style>` elements and constructed sheets. `ghia dev` updates it on edit without running the entry again (a CSS module re-runs its importers). `ghia build` turns the CSS into code in the bundle and writes no `.css` file, and the other assets a build emits are now written to `dist`. `?inline`, `?raw` and `?url` behave as in Vite. `@ghia/native/imported-styles` exports `updateStyle` and `removeStyle`. StyleX builds with no glue when the app imports a CSS file; `ghia dev` still needs a bridge until it has a dev origin.
