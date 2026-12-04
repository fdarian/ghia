# ghia

## 0.15.0

### Minor Changes

- 96835a6: A bare CSS import applies as a stylesheet: `import "./app.css"` (any language Vite compiles, PostCSS, CSS modules with their class maps) adds one `<style>` to the head of every window's document, before the body's `<style>` elements and constructed sheets. `ghia dev` updates it on edit without running the entry again (a CSS module re-runs its importers). `ghia build` turns the CSS into code in the bundle and writes no `.css` file, and the other assets a build emits are now written to `dist`. `?inline`, `?raw` and `?url` behave as in Vite. `@ghia/native/imported-styles` exports `updateStyle` and `removeStyle`. StyleX builds with no glue when the app imports a CSS file, and `ghia dev` runs StyleX's own dev runtime unchanged.
- 20166e7: The document can be written before the first `render()` in Solid and React, as in a browser: `document.createElement`, `document.head.appendChild(style)`, `el.textContent = css`, `document.getElementById(...)` and `document.body.appendChild(portalHost)` work with no root, and the first root of the window mounts those same objects (`document.documentElement`, `head`, `body`, everything in them, their attributes, style, listeners and observers), so a `<style>` added before `render()` applies its sheet and a `const body = document.body` held from before is the mounted one. An adapter registers its node factory with `registerNodeFactory(name, factory)` from `@ghia/native/host` (the factory also makes the document's pre-render `<html>`, `<head>` and `<body>`: `createDocumentElements(document)`) and takes them at the root's mount with `takePreRenderDocumentElements(renderer, name)`; with several adapters registered `document.createElement` throws and names them, and with none (native-only tests) the document keeps its JS-only stand-ins. Imported CSS is still appended to `head` at the mount, so it follows what was written to `head` before `render()`. StyleX's dev mode (`@stylexjs/unplugin`) works unchanged under `ghia dev`: its runtime writes `<style id="__stylex_virtual__">` into the head before or after the first `render()`. The adapter registers before any script reads the document, as a browser has its DOM before any script: `solid()` and `react()` declare a register module (`@ghia/solid/register`, `@ghia/react/register`, new exports that only register the factory) through the new `registerPreludeCandidate` of ghia's plugin API (the framework, the modules to import and whether it compiles an entry; a registration replaces an earlier one of the same name, as the same plugin objects resolve again), whatever the order of the plugins, and ghia chooses once the entry is final: its entry transform and the `virtual:ghia/prelude` of `ghia dev`'s HTML scripts import the register module right after `@ghia/native/dom-globals` (one framework registered loads its adapter whatever its `include` and `exclude` say; with several, the one that compiles the entry, and an entry that none or more than one compiles throws an error that names them). The elements an adapter's previous evaluation made (a `ghia dev` full reload) are dropped, and a root that fails to start before it binds the pre-render elements leaves them, with what was written, to the next root, and one that fails after it bound them tears them down as an unmount does, so nodes code holds are placed in the next root. A node code made or put in a window's tree survives the unmount of that window's root: it is released with the root (no window, no native element) and can be placed in the next root or in another window, in both adapters. A node in no window answers `getAnimations()` `[]` and `hasPointerCapture()` `false`, and `click()` on it delivers the `click` to its JS listeners and ancestors, as a browser's detached element does. In React the rest of its members answer as Solid's do with no root: `setPointerCapture`, `releasePointerCapture`, `requestPointerLock`, `animate`, `requestSubmit` and a webview's methods throw, `setImage` and `setImagePixels` do nothing, and a text control keeps its selection in JS. A React node in a window's pre-render tree refuses a node of another window at insertion, as Solid does. A React node made by `document.createElement` has the members of its type (`select()`, `selectionStart`, `setImage()`, `requestSubmit()`) without a ref handing it out. A root that fails to start and whose release fails too throws one flat `AggregateError` with the start's message.
  
  Assigning `selectionStart`, `selectionEnd` or `selectionDirection` on an `<input>` or `<textarea>` works as in the DOM (one `setSelectionRange` that keeps the other two), mounted or in no window, in both adapters.
- daba3d7: `window.location`, `window.history`, `localStorage` and `sessionStorage` exist on the native build, so `@solidjs/router` and other History API routers run unchanged. `history` is an in-memory session history with `pushState`, `replaceState`, `back`, `forward`, `go`, `popstate` and `hashchange` (`PopStateEvent` and `HashChangeEvent` are globals); a navigation that would load a document, and `location.reload()`, throw `NotSupportedError`. `localStorage` persists to `~/Library/Application Support/<appId>/Local Storage/localStorage.json`; `ghia({ appId })` names the directory and defaults to the `name` in `package.json`.
  
  `<a>` and `<area>` have the link members of the HTML standard (`href` resolved against `location.href`, `origin`, `protocol`, `host`, `hostname`, `port`, `pathname`, `search`, `hash`, `target`, `download`, `rel`, `relList`, `referrerPolicy` and more), and a click that nothing canceled on an `<a href>` follows a fragment link; any other URL only warns once. A click on `<A>` or `<a>` inside `@solidjs/router`'s `<Router>` navigates.
- cbae2c5: `@font-face` in a sheet registers the face with the window's text system, under the family the rule names: `font-family`, `src` (`url()` of a path, a `file://` or a `data:` URL, and `local()`, with `format()` hints), `font-weight`, `font-style`, `font-stretch` and `unicode-range`, under `@media`, `@supports` and `@layer`. TrueType, OpenType, WOFF and WOFF2 files load; a file that cannot load is skipped with a reason and the next `src` item is tried. Text that uses the family is laid out again once the face is there. `ghia()` inlines a font that CSS text (`import css from "./app.css?inline"`) refers to as a `data:` URL in `ghia dev` and `ghia build`, which is what a sheet can load.
- 55fd1e3: WOFF and WOFF2 fonts load: an `@font-face` `src` of `url(font.woff2) format("woff2")` (a path, a `file://` URL or a `data:` URL), `registerFont()` and the window `fonts` option take `.woff` and `.woff2` files as well as `.ttf` and `.otf`, and `@supports font-format(woff2)` is true. A broken file, or one without the family, full or PostScript name or an "m" glyph, is skipped with a log, and the next `src` item is tried. `ghia()` turns a `.woff` or `.woff2` `url()` in the CSS of a Vite app into a `data:` URL, as it does for `.ttf`. macOS reads both through Core Text, which the zed fork now hands them to.

### Patch Changes

- b301df8: `ghia dev` is a dev origin for the app and its plugins: `fetch("/path")` (any URL on the origin of `location`) is answered by the Vite dev server's middlewares in the process, with no port, and the custom events a plugin sends with `server.ws.send` reach `import.meta.hot.on`, while `import.meta.hot.send` reaches `server.ws.on`. Other origins use the real `fetch`. The tags a plugin injects with `transformIndexHtml` are applied on every start and full reload: scripts in a browser's order (classic first, then modules and deferred scripts, with the entry where a body module script would be, so head and `body-prepend` tags run before it and `body` tags after it), `<style>` and `<link rel="stylesheet">` as stylesheets of every window; any other tag is warned about once and ignored. A link is fetched with a stylesheet's headers and a script with a script's, a `src` is resolved against `location` (the base stripped for modules), the relative imports of an injected inline module resolve against the root's `index.html`, `nomodule` scripts and alternate stylesheets are skipped, and a script or stylesheet that fails is logged instead of stopping the app (a classic script that throws also fires `error` on `window`). Each classic script has a lexical scope of its own, and a page without `<ghia-entry>` warns once and runs the entry last. A middleware's `res.destroy(err)` is a network error, a closed response closes its request (`req.on("close")`), and `res.end(small)` finishes with nobody reading the body. The socket is forwarded when the `ghia` environment is created, before any plugin's `configureServer`; `server.ws` is also the `client` environment's hot channel.
- be0a202: `ghia dev` with a plugin that injects tags no longer loads `@ghia/native` twice: the prelude (the app id and `dom-globals`) is one virtual module, `virtual:ghia/prelude`, so Vite externalizes `@ghia/native` for it as for the entry, instead of inlining the package's modules into the runner beside the ones the entry loads natively (119 modules evaluated twice, and `ownerDocument` threw "The document has not been created yet"). The document readers of `@ghia/native` also go through the `globalThis` slot that every copy of the module shares, so a second copy (`bun --hot`) agrees on the document.
- Updated dependencies [77cb55d]
- Updated dependencies [c573a87]
- Updated dependencies [fcdf485]
- Updated dependencies [d5cdaab]
- Updated dependencies [cc783b8]
- Updated dependencies [f757705]
- Updated dependencies [96835a6]
- Updated dependencies [be0a202]
- Updated dependencies [7fab67f]
- Updated dependencies [9e37c1e]
- Updated dependencies [2e6fcfc]
- Updated dependencies [011320b]
- Updated dependencies [5781875]
- Updated dependencies [26104cc]
- Updated dependencies [f69769a]
- Updated dependencies [20166e7]
- Updated dependencies [cccc297]
- Updated dependencies [5d8f10b]
- Updated dependencies [ca463a6]
- Updated dependencies [93e35b3]
- Updated dependencies [8666606]
- Updated dependencies [9afd3d1]
- Updated dependencies [974af01]
- Updated dependencies [aea3c55]
- Updated dependencies [f27cc77]
- Updated dependencies [6593f76]
- Updated dependencies [858f61f]
- Updated dependencies [f1d4951]
- Updated dependencies [5e825b5]
- Updated dependencies [5969b04]
- Updated dependencies [facb508]
- Updated dependencies [daba3d7]
- Updated dependencies [e3acd3f]
- Updated dependencies [2280620]
- Updated dependencies [734d830]
- Updated dependencies [ce75fe2]
- Updated dependencies [d826176]
- Updated dependencies [3064b0e]
- Updated dependencies [8671761]
- Updated dependencies [520d6a5]
- Updated dependencies [5197549]
- Updated dependencies [f2abc02]
- Updated dependencies [17e0ecd]
- Updated dependencies [89f8d8c]
- Updated dependencies [cbae2c5]
- Updated dependencies [5fb8a50]
- Updated dependencies [1550c03]
- Updated dependencies [5fbf6b4]
- Updated dependencies [b6ca5ae]
- Updated dependencies [9ed9ca4]
- Updated dependencies [e874ce2]
- Updated dependencies [55fd1e3]
  - @ghia/native@0.15.0

## 0.14.0

### Performance

- The HTML parser (parse5) loads on the first `DOMParser.parseFromString`, `innerHTML`, `outerHTML`, `insertAdjacentHTML` or HTML paste and not at startup, so a plain app starts with 0.4 MB less JS heap and, run from the bundle, 12 to 17 ms and about 2.5 MB less footprint. The web (wasm) build no longer bundles parse5.
- The frame of a key, click or other input that reaches an idle window is drawn and presented by the frame loop right after the tick that dispatched it and the microtasks that tick's handlers queued (as a browser paints after an input task and its microtasks), where it waited for the display link's first vsync (7 to 10 ms at 120 Hz) before. The renderer has two new methods for it, `startedLinksPending()` and `stepStartedLinks()`; `tick()` itself draws nothing. `GPUIX_INPUT_FRAME_OFF=1` restores the wait.

### Fixes

- A scroll no longer freezes while frames take longer than a vsync. The macOS pump ran display-link frame steps back to back in one tick for as long as the link had another one queued, so wheel events were not read and JS did not run for 0.1 to 2 s at a time, and the page kept presenting a frozen scroll. A tick now runs at most one frame step, and the next tick reads the events first.
- Each key event from the keyboard gets its own microtask checkpoint on both sides: `tick()` ends its pump before a `keydown`, `keyup` or modifier change when an event or a frame step came first, and after sending it, and the frame loop ticks again at once, so an editor that commits its update in a microtask (Lexical) applies every key that was waiting, where it used to keep the first and lose the rest. With `frameMs` set the timer path ticks again on the next turn of the event loop (`keyEventPending()`) instead of waiting out the frame. There is still no checkpoint between the listeners of one event or between a key's `keydown` and its `input`, and mouse events handled in one pump share one. The test renderer gets `postNativeKeys`, `pumpNativeEvents`, `setYieldAfterKeyEvent` and `keyEventPending` to drive that pump.

### Dependencies

- Updated dependencies [efdc58a]
- Updated dependencies [32cb7c2]
- Updated dependencies [dbd63d6]
- Updated dependencies [698580c]
- Updated dependencies [5493465]
- Updated dependencies [08786e0]
- Updated dependencies [1ab5788]
- Updated dependencies [c8a846d]
- Updated dependencies [76853dd]
- Updated dependencies [5340a15]
- Updated dependencies [40e4657]
- Updated dependencies [d5d8a2c]
- Updated dependencies [3ecd502]
- Updated dependencies [f610c70]
- Updated dependencies [c126e2d]
- Updated dependencies [a6a5504]
- Updated dependencies [d402189]
- Updated dependencies [bb0bcaf]
- Updated dependencies [7b8e480]
- Updated dependencies [2e41294]
- Updated dependencies [f926534]
- Updated dependencies [b3097eb]
- Updated dependencies [88ba15f]
- Updated dependencies [b0e1a44]
- Updated dependencies [08ab88f]
- Updated dependencies [4a289c4]
- Updated dependencies [7080a6a]
- Updated dependencies [a0347c3]
- Updated dependencies [7f27601]
- Updated dependencies [ed5fd5a]
- Updated dependencies [c8a846d]
- Updated dependencies [fe19c6a]
- Updated dependencies [7c06a8a]
- Updated dependencies [11ad59a]
- Updated dependencies [8d56654]
- Updated dependencies [3fce838]
- Updated dependencies [97d4d8e]
- Updated dependencies [fcc869d]
- Updated dependencies [f807bac]
- Updated dependencies [ad6380d]
- Updated dependencies [8fdb2e6]
- Updated dependencies [866fd8c]
- Updated dependencies [ed8e9ad]
- Updated dependencies [75882f5]
  - @ghia/native@0.14.0

## 0.13.0

### Breaking changes

- **`ghia()` returns two plugins** (the main one and `ghia:workers`), so code that used its result as one `Plugin` indexes into it. `ghia build` writes every chunk flat into `dist/` (no `assets/` directory), and the compiled binary no longer loads a `bunfig.toml` or `.env` from the directory it is launched in.

### Features

**Toolchain**

- `ghia build` bundles Workers the app starts with `new Worker(new URL("./file.ts", import.meta.url))`, in UI or server code, into the single executable.

### Performance

- A wheel on a scroller is a scroll write, so a scroll listener that reads `scrollTop` no longer forces a layout pass per wheel event. A caret blink is no longer a whole frame after a stylesheet sets `white-space`.

### Fixes

- A full reload under `ghia dev` unmounts the roots before running the entry again, as a page reload does.
- `ghia dev` no longer fails at startup in a directory that contains an HTML page.

## 0.12.1

### Dependencies

- Updated dependencies [9100adc]
- Updated dependencies [9100adc]
- Updated dependencies [a1ba92a]
- Updated dependencies [57bab8d]
- Updated dependencies [5bf8afb]
- Updated dependencies [14d6582]
- Updated dependencies [14d6582]
- Updated dependencies [4a139f0]
- Updated dependencies [381e84f]
- Updated dependencies [a5db856]
- Updated dependencies [6c9f646]
- Updated dependencies [a424e75]
- Updated dependencies [3b381be]
- Updated dependencies [14d6582]
- Updated dependencies [6719139]
- Updated dependencies [a0cfc02]
- Updated dependencies [14d6582]
- Updated dependencies [14d6582]
- Updated dependencies [9282468]
- Updated dependencies [14d6582]
- Updated dependencies [e1c7649]
- Updated dependencies [5a6650c]
- Updated dependencies [14d6582]
- Updated dependencies [14d6582]
- Updated dependencies [afade40]
  - @ghia/native@0.12.1

## 0.12.0

New package: `ghia`, the toolchain for Ghia apps, in one install like `vite` or `astro`.

### Features

**Toolchain**

- `ghia({ entry, server })` is a Vite plugin that defines a `ghia` environment whose modules resolve like a browser page's (browser export conditions, every dependency bundled except `@ghia/native` and its subpaths, which load natively) and injects `@ghia/native/dom-globals` ahead of the entry.
- The `ghia` command runs under Bun: `ghia dev` runs the app with HMR, and `ghia build` emits `dist/main.js` (which runs with plain `bun`) and compiles it into `dist/app`, one executable that embeds Bun and the native addon (about 128 MB). Both take `-c, --config <file>`, `ghia build --no-compile` skips the compile, and the `compile: { outfile }` option of `ghia()` moves the binary.
- `ghia dev [entry]` and `ghia build [entry]` take the app entry as an optional argument, resolved against the Vite root, which replaces the `entry` option of `ghia()` (so one Vite config can serve several entry files). `dev()` and `build()` take it as the `entry` option, and it is the input of the `ghia` build.
- The same two are exported as `dev(options)`, which resolves to a handle that can `close()`, and `build(options)`, which takes `compile: false` for `--no-compile`.
- With `server`, a second `server` environment runs your server code in a Bun Worker, and the UI reaches it through the `serverPort` `MessagePort` from `virtual:ghia/server` (types in `ghia/client`); the server entry is `export default function serve(port)` and returns a function that detaches its handler, and `ghia build` also emits `dist/server.js`, which the compiled binary carries. The built UI reports an error from the server Worker instead of waiting on a port nobody answers. An edit to a server module reloads the server in dev, on the same port; a call in flight at that moment may go unanswered.
- Under vitest, `ghia()` applies the same resolve conditions, inlines every dependency, loads the addon natively and installs the globals before each test file.
- A full reload of the UI in `ghia dev` clears the module runner's caches, HMR data included, before it runs the entry again, so hot updates keep working after a reload and the old run's modules can be collected.

### Dependencies

- Updated dependencies [8fcd806]
- Updated dependencies [7528529]
- Updated dependencies [8fe6300]
- Updated dependencies [9be6797]
- Updated dependencies [c936c56]
- Updated dependencies [d711914]
- Updated dependencies [521b773]
- Updated dependencies [c4b1800]
- Updated dependencies [0a746f2]
- Updated dependencies [4ee7fa6]
- Updated dependencies [57e782f]
- Updated dependencies [c4e29c2]
- Updated dependencies [4c7d9c6]
- Updated dependencies [d246bac]
- Updated dependencies [7419c3b]
- Updated dependencies [134e72b]
- Updated dependencies [5a6ecc0]
- Updated dependencies [fe4feb4]
- Updated dependencies [05929b1]
- Updated dependencies [4944439]
- Updated dependencies [c0e1eb7]
- Updated dependencies [1ed2c72]
- Updated dependencies [fcc0d2e]
- Updated dependencies [cef50f9]
- Updated dependencies [b871632]
- Updated dependencies [c6a6271]
- Updated dependencies [4e79714]
- Updated dependencies [69e9c2b]
- Updated dependencies [671330d]
- Updated dependencies [3ed3d47]
- Updated dependencies [c642e6a]
- Updated dependencies [523e8dd]
- Updated dependencies [bd73d27]
- Updated dependencies [a0b62db]
- Updated dependencies [a198da5]
- Updated dependencies [863db25]
- Updated dependencies [ec13354]
- Updated dependencies [439271f]
- Updated dependencies [9bce77d]
- Updated dependencies [f6b9458]
- Updated dependencies [77be0bf]
- Updated dependencies [4b90976]
- Updated dependencies [c668d7f]
- Updated dependencies [8d9a70f]
- Updated dependencies [dec3bf7]
- Updated dependencies [a0d537f]
  - @ghia/native@0.12.0
