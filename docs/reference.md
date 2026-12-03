# Ghia reference

**React and Solid** for [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui), Zed's GPU UI framework.

Write a React or Solid tree in TypeScript. Ghia paints it with Metal. No Electron. No web view for your UI: a `<webview>` shows a page where you ask for one.

`useState` and JSX still apply. Layout, text, and input go through GPUI, not the DOM.

This file is the API contract: every prop, event, style and behavior is documented here in the same change that adds it. Differences from Chrome and the DOM are listed in [fork/deviations.md](./fork/deviations.md). What changed from gpuix, and why, starts at [fork/index.md](./fork/index.md).

![A glass dashboard over a painted sky](./images/mail-app.jpg)

Everything above is Ghia: the glass window, the cards, the schedule,
and native text.

## Quickstart

Install the packages:

```bash
pnpm add --save-exact @ghia/react @ghia/native ghia react
pnpm add -D @types/react typescript vite
```

**Pin your adapter and `@ghia/native` to the same exact version.** Ghia is
still pre-1.0, so a new release can break either package. The adapter pulls
`@ghia/native` with a version range, and that range can install a newer native
binary under an older adapter. Add both as direct dependencies. Upgrade them
together.

`@ghia/react` pulls the native renderer for your platform. Using Solid 1
instead? Start with the [Solid quick start](#solid-quick-start).

### 1. Point TypeScript at the Ghia JSX types

**`jsxImportSource` is required.** Without it TypeScript uses DOM types, so
`<virtual-list>`, `<markdown>`, `<code-block>` and `style.hover` all fail to
typecheck.

```json
{
  "compilerOptions": {
    "target": "ES2022",
    "module": "ESNext",
    "moduleResolution": "bundler",
    "jsx": "react-jsx",
    "jsxImportSource": "@ghia/react",
    "strict": true,
    "skipLibCheck": true,
    "noEmit": true
  }
}
```

The host element types follow React DOM where Ghia behaves as the DOM does, so
code and libraries typed for React DOM check unchanged:

- `className` is the `class` attribute that [stylesheet](#stylesheets) rules
  match, on every host element, so `{...stylex.props(...)}` spreads as it does
  in React DOM. `<style>{css}</style>` is a stylesheet.
- A host `ref` takes a ref object of the tag's DOM interface
  (`useRef<HTMLDivElement>` on a `<div>`, `HTMLInputElement` on an `<input>`,
  `SVGPathElement` on a `<path>`, `HTMLElement` on a tag the DOM does not have,
  such as `<virtual-list>`, and on `<canvas>`, which has no drawing context) or
  of Ghia's instance type (`PublicInstance`, `TextControlInstance`,
  `ImgInstance`, `WebviewInstance`, `FormInstance`). A callback ref is given
  the element as both, so a callback typed for either fits: TanStack Virtual's
  `measureElement`, typed `(node: Element | null) => void`, is a ref as it is.
  As in React DOM, a ref object of a wider DOM type (`RefObject<HTMLElement>`
  on a `<div>`) does not fit. `HostRef<Instance, Tag>` is that type, and
  `motion.*` components take the `ref` of the tag they render. The DOM
  interface names every member lib.dom declares, so a DOM-typed ref and an
  untyped callback ref also offer members Ghia does not have (a `<dialog>`'s
  `showModal`); the ones it has are listed under
  [Listeners and DOM members](#listeners-and-dom-members-on-an-element).
  Without `"DOM"` in `lib` a ref is Ghia's instance type alone.
- Ghia's own components (`Button`, `Select`, `Dialog` and the rest) still take
  `Ref<PublicInstance>`, so a tag's props with a DOM-typed ref
  (`JSX.IntrinsicElements["div"]`) do not spread onto them.

### 2. Add a Vite config

`ghia` is the `ghia dev` and `ghia build` command and the `ghia()` Vite plugin;
`react()` compiles JSX through `@ghia/react` and gives `ghia dev` React Fast
Refresh.

```ts
// vite.config.mts
import { defineConfig } from 'vite'
import { ghia } from 'ghia'
import { react } from '@ghia/react/vite'

export default defineConfig({
  plugins: [ghia({ entry: 'main.tsx' }), react()],
})
```

`ghia()` returns several plugins (the main one, `ghia:workers`, the font and the CSS import plugins), so put its
result in the `plugins` array as it is; do not index into it or wrap it in a
single `Plugin`.

Use `vite.config.mts` when your `package.json` has no `"type": "module"`.

`react()` also makes the bare `react-dom` import resolve to `@ghia/react/react-dom`,
for your modules and for packages in `node_modules` (Base UI imports it in many
modules), under `ghia dev`, `ghia build` and vitest. That module exports what web
libraries use of `react-dom`: `createPortal(children, container, key?)` (the
`@ghia/react` one, so `document.body` and mounted elements are containers),
`flushSync` (the `@ghia/react` one) and `version` (React's), and a default export
object with the same three. Every other `react-dom` export is absent, so a library
that needs `render`, `findDOMNode` or `unstable_batchedUpdates` fails at build
instead of getting a stub. Only the exact `react-dom` is aliased: `react-dom/client`
and `react-dom/server` do not resolve.

### 3. Write the entry file

End the entry file with `render()`. That call creates the window, mounts React, and
starts the frame loop.

```tsx
// main.tsx
import { useState } from 'react'
import { render } from '@ghia/react'

function App() {
  const [count, setCount] = useState(0)
  return (
    <div style={{ padding: 24, backgroundColor: '#1a1a1a', height: '100%' }}>
      <div
        onClick={() => setCount((c) => c + 1)}
        style={{
          padding: 12,
          borderRadius: 8,
          cursor: 'pointer',
          backgroundColor: '#232323',
          hover: { backgroundColor: '#2c2c2c' },
        }}
      >
        <div style={{ color: '#e2e2e2' }}>Count: {count}</div>
      </div>
    </div>
  )
}

render(<App />, { title: 'My App', width: 800, height: 600 })
```

> [!IMPORTANT]
> **Set a `color` on a dark surface.** Text with no `color` paints in the
> default one, black under a light `colorScheme`, so it disappears on a dark
> background. `color` is inherited: set it on the element that holds the text
> or on any ancestor, and every string below it takes it.

### 4. Run it

```bash
ghia dev
```

`ghia dev` runs the app inside its own Bun process with hot reload: a save to a
component is a React Fast Refresh update and keeps the state of the components
around it ([Hot reload](#hot-reload)). `ghia dev app.tsx` runs another entry
file and replaces the `entry` option; `ghia` needs Bun.

`ghia dev` is also the origin the app was loaded from, as a web dev server is: `fetch("/path")` (or a URL on the origin of `location`, `http://localhost/`) is answered by the Vite dev server's middlewares in the same process, with no port, and a plugin's `server.ws.send({ type: "custom", ... })` reaches the app's `import.meta.hot.on` while `import.meta.hot.send` reaches `server.ws.on`. Another origin goes to the real `fetch`, and nothing outside the process can reach the dev server. The tags a plugin injects with `transformIndexHtml` (StyleX's runtime script and stylesheet link, say) are applied around the entry, as a page loading them would: classic scripts first, then module scripts in document order with the app entry where a body module script would be (tags injected to the head or `body-prepend` run before it, those injected to `body` after it), `<style>` and `<link rel="stylesheet">` as stylesheets in every window, and any other tag warned about and ignored; the scripts run once per app, not once per window ([deviations](./fork/deviations.md#several-windows)), and an injected classic script keeps its top-level `let`, `const` and `class` to itself, and in strict mode its `var` and functions stay local too ([deviations](./fork/deviations.md#the-dev-origin-of-ghia-dev), [Dev origin](./fork/web-renderer.md#dev-origin)).

The renderer itself does not need Bun. Ghia uses Node-API native bindings, and
a React app built without `ghia` also runs on Node.js, after you compile TSX to
JavaScript or use a Node-compatible TSX loader; that run has no hot reload.

### 5. Ship a binary

```bash
ghia build
./dist/app
```

`ghia build` writes `dist/main.js` and compiles it into `dist/app`, one
executable that carries Bun and the renderer (about 128 MB), so it runs with no
Bun and no Node install. `ghia build --no-compile` writes `dist/main.js` plus
the Worker files and chunks, all flat in `dist/`, which run with plain `bun`.

A Worker the app starts with `new Worker(new URL('./raster.ts', import.meta.url))`
(a relative string literal, in the UI or the server code) is bundled into
`dist/raster-<hash>.worker.js` and carried by the binary; see
[App Workers](solid.md#app-workers).

For a smaller ship set, run the same React app on
[hermes-node](../hermes/README.md) instead of Bun. That path is
**12 MB** plus a **22 MB** native sidecar. The steps are in that guide.

### 6. Wrap it in an app with an icon

A raw Mach-O has no Dock icon. Use
[cargo-packager](https://github.com/crabnebula-dev/cargo-packager) to wrap the
binary. Config: [Config](https://docs.rs/cargo-packager/latest/cargo_packager/config/struct.Config.html).
CLI: [docs.rs/cargo-packager](https://docs.rs/cargo-packager/latest/cargo_packager/).

```bash
cargo install cargo-packager --locked
```

Build an `.icns` from a 1024 PNG, then pack. Pass the `.icns`, not a 1024 PNG.
cargo-packager rejected a 1024 PNG with `No matching IconType`.

```bash
mkdir AppIcon.iconset
sips -z 16 16 icon-1024.png --out AppIcon.iconset/icon_16x16.png
sips -z 32 32 icon-1024.png --out AppIcon.iconset/icon_16x16@2x.png
sips -z 32 32 icon-1024.png --out AppIcon.iconset/icon_32x32.png
sips -z 64 64 icon-1024.png --out AppIcon.iconset/icon_32x32@2x.png
sips -z 128 128 icon-1024.png --out AppIcon.iconset/icon_128x128.png
sips -z 256 256 icon-1024.png --out AppIcon.iconset/icon_128x128@2x.png
sips -z 256 256 icon-1024.png --out AppIcon.iconset/icon_256x256.png
sips -z 512 512 icon-1024.png --out AppIcon.iconset/icon_256x256@2x.png
sips -z 512 512 icon-1024.png --out AppIcon.iconset/icon_512x512.png
sips -z 1024 1024 icon-1024.png --out AppIcon.iconset/icon_512x512@2x.png
iconutil -c icns AppIcon.iconset -o AppIcon.icns
```

**Bun** (one binary):

```json
{
  "productName": "My App",
  "version": "0.1.0",
  "identifier": "dev.example.app",
  "binariesDir": "dist",
  "outDir": "bundle",
  "binaries": [{ "path": "app", "main": true }],
  "icons": ["AppIcon.icns"],
  "formats": ["app"]
}
```

```bash
cargo packager --release --config packager.json
open "bundle/My App.app"
```

**Hermes** needs the `.node` next to the exe. List it as a **second binary**,
not a resource. Resources go in `Contents/Resources`. `dlopen` looks in
`Contents/MacOS`.

```json
{
  "binaries": [
    { "path": "gpuix-hermes", "main": true },
    { "path": "gpuix-native.darwin-arm64.node", "main": false }
  ]
}
```

`formats` is the host OS only:

| OS | `formats` | Output |
|---|---|---|
| macOS | `"app"`, then `"dmg"` | `.app`, optional `.dmg` |
| Windows | `"nsis"` | setup `.exe` |
| Linux | `"appimage"` | `.AppImage` |

On this machine the Bun chat `.app` is **82 MB**. The Hermes counter `.app`
is **34 MB**.

### 6. Auto-update

Packaging does **not** turn on updates. The running app calls
`checkUpdate` on `@ghia/native`. HTTP uses the same `reqwest_client` as
`<img>`. There is no second native addon.

Host on **GitHub Releases**. Create the release first. CI packs on each OS,
signs, and uploads the bundle plus its `.sig`. The app hits
`https://github.com/OWNER/REPO/releases/latest`. That rewrites to
`https://api.github.com/repos/OWNER/REPO/releases/latest`. The updater
reads `tag_name` and `assets`, then GETs the sibling `{name}.sig`.

Sign once:

```bash
cargo packager signer generate
```

Store the private key and its password as repo secrets
`CARGO_PACKAGER_SIGN_PRIVATE_KEY` and
`CARGO_PACKAGER_SIGN_PRIVATE_KEY_PASSWORD`. Put the **public** key in the app.

```tsx
import { checkUpdate } from '@ghia/native'
import { render } from '@ghia/react'
import { App } from './app'

async function maybeUpdate() {
  const update = await checkUpdate('0.1.0', {
    endpoints: ['https://github.com/OWNER/REPO/releases/latest'],
    pubkey: '<public key from signer generate>',
  })
  if (update) await update.downloadAndInstall()
}

maybeUpdate()
render(<App />)
```

`https://github.com/OWNER/REPO` is the same endpoint.

Packager only builds the **host** OS. Run it on macOS, Linux, and Windows.
`--release` is the packager profile (look in `binariesDir` for a release
binary). It is not `cargo build --release`. Signing is automatic when those
two env vars are set. Source:
[cargo-packager CLI](https://docs.rs/cargo-packager/latest/cargo_packager/).

With `productName: "My App"`, `version: "0.1.0"`, and
`binaries: [{ "path": "app", "main": true }]`, packager writes:

| OS | `formats` | Files in `outDir` (`bundle/`) |
|---|---|---|
| macOS | `"app"` | `My App.app`, then on sign `My App.app.tar.gz` + `My App.app.tar.gz.sig` |
| Linux | `"appimage"` | `app_0.1.0_x86_64.AppImage` + `.sig` |
| Windows | `"nsis"` | `app_0.1.0_x64-setup.exe` + `.sig` |

The macOS updater wants the **`.app.tar.gz`**, not the `.app` and not a
`.dmg`. Packager tars the `.app` only when it signs. Linux and Windows names
use the **binary stem** (`app`), not `productName`. NSIS arch is `x64`, not
`x86_64`. A missing sibling `.sig` is an error.

Create the GitHub release yourself, then pack and upload. `--clobber`
replaces an asset if CI retries. Do **not** upload a feed JSON.

```bash
# macOS
bun build --compile app.tsx --outfile dist/app
cargo packager --release --config packager.json
gh release upload v0.1.0 \
  "bundle/My App.app.tar.gz" \
  "bundle/My App.app.tar.gz.sig" \
  --clobber

# Linux
bun build --compile app.tsx --outfile dist/app
cargo packager --release --config packager.json
gh release upload v0.1.0 \
  bundle/app_0.1.0_x86_64.AppImage \
  bundle/app_0.1.0_x86_64.AppImage.sig \
  --clobber

# Windows
bun build --compile app.tsx --outfile dist/app.exe
cargo packager --release --config packager.json
gh release upload v0.1.0 \
  bundle/app_0.1.0_x64-setup.exe \
  bundle/app_0.1.0_x64-setup.exe.sig \
  --clobber
```

`downloadAndInstall()` replaces the packaged files. It does **not** relaunch.
Quit after it returns, or the next start uses the new app.

HTTPS is in the native crate. This works on **Bun** and **hermes-node**. It
does not exist in the browser wasm build. The repo must be **public**, or
GitHub will 404 the API. Optional: put a Cloudflare cache in front of
`api.github.com`. Same GitHub JSON. Not a custom schema.

## Examples

| Example | Run | What it shows |
|---|---|---|
| **blurred window** | `bun run blurred-window` | A macOS frosted-glass surface using GPUI's native vibrancy backdrop and transparent titlebar |
| **chat** | `bun run chat` | An Ghia app: transparent titlebar, animated sidebar, per-thread transcripts, demo replies, composer, `<markdown>` |
| **timeline** | `bun run timeline` | A video-editor timeline: clip dragging, edge trimming with snapping, playhead scrubbing, marquee selection, zoom under the pointer, and a two-axis pan with a frozen ruler and track column |
| **mail** | `bun run mail` | A Superhuman-style mail client: three panes, thread list, and a Framer newsletter |
| **native-text** | `bun run native-text` | The three native text components with a tab switcher |
| **counter** | `bun run counter` | The smallest possible app: state, events, hover |
| **diff** | `bun run diff` | A diff viewer composed from `<div>` and `<span>` in JS, for comparison |
| **web** | `bun run web` from the repository root | The ChatGPT example rendered in a browser canvas with WebGPU |

They live in [`examples/`](../examples/), which has one `vite.config.mts` for all of them: each script is `ghia dev <entry>`, and `bun run compile` runs `compile-chat.ts`, which is `ghia build chat.main.tsx` plus the app icons and a macOS `.app`. Where an example's `render()` is not in the file that holds its components, the entry is `<name>.main.tsx` (`chat.main.tsx`), so that a component edit is a Fast Refresh update. The commands need a clone of this repo and a local native build.

The web example bundles the same React app and reconciler as the desktop chat
example. wasm-bindgen exposes mutations and event callbacks to the existing
retained tree and `GpuixView`, which run through GPUI's browser platform.

The web build needs nightly Rust and the matching wasm-bindgen CLI:

```bash
rustup toolchain install nightly --component rust-src --target wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.127 --locked
bun run web
```

The generated Wasm uses shared memory, so the page must be cross-origin
isolated. Production servers must send these headers on the **top-level
document**:

```http
Cross-Origin-Opener-Policy: same-origin
Cross-Origin-Embedder-Policy: require-corp
```

`require-corp` then constrains **cross-origin** subresources, which must supply
their own CORS or `Cross-Origin-Resource-Policy`. Serve the JavaScript and the
Wasm from the same origin as the document and nothing else is needed.

`bun run web` rebuilds the Wasm only when `packages/native/wasm` is missing.
After a Rust change, force it:

```bash
bun scripts/web.ts --rebuild
```

#### Hot reload in the browser

`bun run web` serves the example through Bun's frontend dev server, so an edit
to `examples/chat.tsx` arrives as a **React Fast Refresh** update. Components
swap in place and `useState` survives, which means the composer text, the
sidebar selection, and the scroll position all stay where they were. The GPUI
canvas is never re-created and the ~19 MB Wasm module is never re-fetched.

Fast Refresh only applies to a module whose exports are all components. Edit
anything else, such as the entry file, and Bun reloads the page instead. Both
paths are correct; the reload is only slower.

The Wasm half is a **singleton and must never re-evaluate**.
`WebGpuixRenderer::init` fails with `GPUIX web is already running` once its
thread-local app exists, and GPUI's browser platform appends its own canvas to
`<body>`. What protects it is not that it lives in `node_modules`; Bun bundles
it into the same client registry as your app. It is that Bun re-runs only the
**changed** module and then walks upward through its importers, so an unchanged
dependency stays evaluated and cached. Two rules follow:

- do not call `import.meta.hot.accept("./your-app", ...)` in the entry file.
  Bun runs an importer's dependency-accept callback **even when the imported
  module already self-accepted**, so that callback would remount the tree on top
  of a successful refresh and throw away every `useState`
- keep the `@ghia/native` import in a module that can never become a Refresh
  boundary and is never explicitly accepted

The chat example puts a virtualized `<diff>` and a GFM table inside an assistant
turn, inside a scrolling transcript:

![A diff and a markdown table inside a chat turn](./images/chat-diff.png)

Markdown, code and a virtualized diff in one frame:

![Markdown, code and diff rendered together](./images/showcase.png)

## Architecture

Ghia bridges React and Solid to GPUI using a **shared mutation-based runtime**.
Desktop apps use napi-rs; browser apps load the same Rust renderer through
wasm-bindgen. Each framework adapter collects changed elements into one atomic
mutation batch. Rust applies that batch to a retained element tree that GPUI
reads each frame.

```
┌─────────────────────────────────────────────────────────────────┐
│  React or Solid (JavaScript)                                    │
│                                                                 │
│  function App() {                                               │
│    const [count, setCount] = useState(0)                        │
│    return (                                                     │
│      <div style={{ display: 'flex', gap: 8 }}>                  │
│        <div onClick={() => setCount(c => c + 1)}>               │
│          Count: {count}                                         │
│        </div>                                                   │
│      </div>                                                     │
│    )                                                            │
│  }                                                              │
└─────────────────────────────────────────────────────────────────┘
                    │ napi desktop / wasm-bindgen browser
                    │ applyBatch(bytes)   one binary batch:
                    │   createElement 1 "div"
                    │   setStyle 1 {...}
                    │   setRoot 1
                    ▼
┌─────────────────────────────────────────────────────────────────┐
│  Rust host bridge                                               │
│                                                                 │
│  RetainedTree ── stores elements, styles, event flags           │
│       │                                                         │
│       ▼  each GPUI frame                                        │
│  GpuixView::render() → build_element() → GPUI elements          │
└─────────────────────────────────────────────────────────────────┘
                    │
                    ▼
┌─────────────────────────────────────────────────────────────────┐
│  GPUI                                                           │
│                                                                 │
│  Metal, DirectX, Vulkan, or browser WebGPU / WebGL2             │
│  Flexbox layout via Taffy                                       │
└─────────────────────────────────────────────────────────────────┘
```

## Why This Works

GPUI is an **immediate-mode** UI framework — it rebuilds the entire element tree every frame. Instead of fighting this, Ghia embraces it:

1. The React or Solid adapter detects a state change and queues host mutations (`createElement`, `setStyle`, `appendChild`, etc.)
2. `applyBatch()` validates and applies the complete commit to the Rust **RetainedTree**
3. On each GPUI frame, `GpuixView::render()` walks the RetainedTree and calls `build_element()` to produce ephemeral GPUI elements
4. GPUI lays them out (Taffy flexbox) and renders to the GPU
5. Only **changed elements** cross the FFI boundary. The framework adapter sends minimal mutations

React and Solid use the same IDs, mutation queue, event routing, testing API,
automation client, observers, and text-search matcher. Their framework-specific
schedulers and component contexts stay in the adapter packages.

## Mutation API

The mutation surface between JS and Rust is one atomic method. Desktop uses napi and the browser uses wasm-bindgen:

```ts
type MutationHost = Pick<GpuixRenderer, "applyBatch">
```

`createMutationQueue` only needs that. Window size, focus, and selection use smaller host types (`WindowSizeHost`, `SelectionHost`). `NativeRenderer` is `MutationHost` plus those methods, so a fake can implement `applyBatch` alone.

Element IDs are plain numbers generated by an incrementing counter in JS. React may abandon work in concurrent render mode, so Ghia keeps new host nodes in JS until React places the accepted subtree during commit. Only then are its mutations added to the batch. `applyBatch()` applies that accepted commit atomically and marks the Rust view dirty for the next frame.

### Wire format

A mutation batch is one byte array, not text: `applyBatch(bytes: Uint8Array)` on the live, test and wasm renderers. `WireWriter` (`packages/native/js/wire.ts`) writes it into buffers it
reuses from batch to batch, and native decodes it with `batch::wire::decode` (`packages/native/src/batch/wire.rs`) into the
typed ops it applies. All numbers that are not floats are unsigned LEB128 varints (seven bits per byte, low group first,
a set high bit means another byte follows). A decoder accepts a varint padded with zero groups, which is how a writer
fills a width it reserved before it knew the value; no varint is longer than ten bytes.

```
batch   = version:u8  opCount:varint  op * opCount
string  = byteLength:varint  utf8 bytes
id      = varint, at most 2^53 - 1
bool    = u8, 0 or 1
```

`version` is 1. `opCount` is exact: fewer ops than it counts, or bytes left after the last op, is an error. A batch
is atomic: native decodes it whole and resolves every style before it touches an element, so any error leaves the tree as it was.

| opcode | op | after the opcode |
|---:|---|---|
| 1 | `createElement` | id, string element type |
| 2 | `destroyElement` | id |
| 3 | `detachChild` | id |
| 4 | `appendChild` | parent id, child id |
| 5 | `insertBefore` | parent id, child id, before id |
| 6 | `setStyle` | id, string style |
| 7 | `setText` | id, string content |
| 8 | `setEventListener` | id, string event type, bool has handler |
| 9 | `setRoot` | id |
| 10 | `setKeyboardFocusDim` | bool |
| 11 | `setUniversalStyle` | string style; the empty string clears the layer |
| 12 | `setCustomProp` | id, string key, value |
| 13 | `setAttribute` | id, string name, bool present, then (when present) string value |
| 14 | `setStyleSheet` | sheet id, bool present, then (when present) string text |
| 15 | `setAdoptedStyleSheets` | varint count, then that many sheet ids |
| 16 | `setNodeSelection` | bool present, then (when present) anchor id, anchor offset, focus id, focus offset, host id |

A string child is an element of type `"#text"` (a DOM text node): the adapters send `createElement id "#text"` and then `setText`. It takes no style, listener, prop or child, and `setText` is for it only.

**A style is its JSON text**, the exact string `JSON.stringify(style)` gives, with the keys in the order written.
Native interns styles by those bytes and reads `@container` rules from the text, so two styles are one style exactly
when their text is equal. Native does not parse the JSON until it meets a text it has not interned.

**A `setAttribute` carries a name and, when the bool is 1, a value**; 0 removes the attribute and nothing follows it. An
empty value is a present attribute, not a removal.

**A `setStyleSheet` sets the text of a constructed stylesheet**; 0 deletes it. Sheet ids are their own namespace, not element
ids. A sheet applies only while `setAdoptedStyleSheets` lists it (the list replaces the previous one; the order is the order of
the cascade, after the sheets of the document's `<style>` elements). `CSSStyleSheet` and `document.adoptedStyleSheets` send both
([Stylesheets](#stylesheets)).

**A `setNodeSelection` carries the selection of nodes** (`getSelection()` over a `Range`, see [Selection](#selection)) of the root the batch is for: two boundary points, each a node id and a varint offset (UTF-16 code units in a `#text` node, a child index in an element, as in a DOM boundary point), and the id of the editing host that a collapsed selection is the caret of, 0 for none. 0 in the bool clears it. The writer puts it last in the batch, from the selection as it is when the queue flushes, and only when it differs from what the root was sent; a selection that moves to another root clears the one it left. Native paints it (the wash): see [editing.md](./fork/editing.md#painting-the-node-selection).

**A `setCustomProp` value** is a tag byte and its payload:

| tag | value | payload |
|---:|---|---|
| 0 | `null` | none (also `undefined`, a function, `NaN` and the infinities, as `JSON.stringify` writes them) |
| 1 / 2 | `false` / `true` | none |
| 3 | a safe integer, zero or more | varint |
| 4 | a safe integer below zero | varint of its magnitude |
| 5 | any other finite number | 8 bytes, IEEE 754 little endian |
| 6 | string | string |
| 7 | an object or array | string holding its JSON text |

Integers and floats stay apart the way a JSON number is: `5` reaches native as an integer and `1.5` as a float.
An integer beyond 2^53 travels as a float.

The queue (`createMutationQueue`) writes each op as it is enqueued and hands native the finished batch. What is enqueued
while native applies a batch (an `autoFocus` handler, a failed blob image) goes into another buffer, so the batch in
flight is never overwritten. A batch that fails is put back in front of what was written since, except that a
`setStyle` or `setUniversalStyle` native rejects (a style that is not a JSON object; a value that does not parse is dropped by
native, see [Invalid values](#invalid-values)) is cut out by its byte range and the rest is sent again. Where there
is no `TextEncoder` (Hermes) the writer encodes UTF-8 by hand. A plain string (an element type, text, an event type, a custom prop key or string value) that is not well formed
UTF-16 (an unpaired surrogate) is written with U+FFFD in its place. A style or a JSON-valued custom prop is written as its JSON text, where
`JSON.stringify` has turned an unpaired surrogate into the escape `\ud800`; native's JSON parser rejects that, so the batch fails (it is not repaired).
The unknown-opcode, unknown-tag, truncation, overflow, invalid-id and invalid-boolean cases are errors that name the op index and
byte (`Batch op 3: unknown operation 200 (at byte 41)`); an unknown version and bytes left after the last op are
errors too, but outside any op, so they name only the byte (`Failed to decode batch: format version 2, this build reads version 1 (at byte 1)`). Native never skips what it
does not understand.

**`bytes` is a view of a buffer the queue reuses**, valid only while `applyBatch` runs: the next batch overwrites it. A fake
renderer or a spy that keeps what it was given must copy the bytes (`bytes.slice()`) or decode them
(`decodeWireBatchForTest`) inside the call.

`MutationRenderer.setStyle(id, style, styleJson?)` takes the style's JSON text as an optional third argument for a host that
already stringified the style to compare writes: the queue writes that text as it is instead of stringifying again. It must be
`JSON.stringify(style)` exactly.

For tests, `@ghia/native/testing` exports `encodeWireBatchForTest(ops)`, which turns tuples (`["createElement", 1, "div"]`,
`["setStyle", 1, { ... }]`) into the bytes a renderer takes, and `decodeWireBatchForTest(bytes)`, which reads a batch back into those tuples
with styles parsed. The decoder shares no code with `WireWriter`, so it checks what a queue sent against this section.

## Event Flow

Events travel from GPUI back to React through a `ThreadsafeFunction` on desktop
and a wasm-bindgen callback in the browser.

```
User clicks element id=3
       │
       ▼
GPUI delivers the mouse input; the native dispatcher hit-tests it
and works out the target and its path (3, then its ancestors)
       │
       ▼
Rust calls emit_event_full(callback, 3, "click", {x, y, path, ...})
       │
       ▼
Desktop ThreadsafeFunction / browser callback sends EventPayload
       │
       ▼
JS dispatchDomEvent turns the ids into the adapter's elements (target,
currentTarget, relatedTarget) and walks the path: capture handlers from the
outermost ancestor down, then the target's, then bubble handlers back up,
reading eventHandlers.get(id)?.get("click")
       │
       ▼
React handler runs: onClick={() => setCount(c => c + 1)}
       │
       ▼
State update triggers re-render → reconciler sends mutations back to Rust
```

Event handlers are stored in a JS-side registry keyed by `(elementId, eventType)`. Rust only knows **whether** an element has a listener (via `setEventListener`), not the closure itself — the actual handler lives in JS.

## Packages

- **`@ghia/native`**: Rust bindings plus the framework-neutral TypeScript host runtime. It owns host types, mutation batching, renderer state, event routing, observers, native testing, and automation.
- **`@ghia/native/host`**: host contracts, mutation helpers, renderer ownership, window observers, selection observation, and text search, and `isWebBuild` (`true` on the browser build). It reads which build it runs on, so importing it loads the `.node` addon.
- **`@ghia/native/dom-globals`**: a side-effect module that installs the `window`, `document` and no-op scroll globals; `@ghia/native/host` imports it, and the `ghia()` Vite plugin makes it the first import of the app entry, so libraries that read `typeof window` while they load see it.
- **`@ghia/native/testing`**: the shared `TestRenderer` over the real `TestGpuixRenderer`.
- **`@ghia/native/automation`**: the shared automation protocol, client, locators, and process launcher.
- **`@ghia/react`**: the React reconciler and React components, and `react()` (`@ghia/react/vite`), the Vite plugin that compiles React JSX and gives `ghia dev` Fast Refresh. It preserves its existing exports and re-exports shared testing, automation, search, and observer APIs.
- **`@ghia/solid`**: the Solid 1 universal renderer, Solid primitives, motion, Select, Combobox, Tooltip, and `solid()` (`@ghia/solid/vite`), the Vite plugin that compiles Solid JSX.
- **`ghia`**: the `ghia()` Vite plugin, the programmatic `dev()` and `build()`, and the `ghia dev` / `ghia build` commands (built with Effect's CLI). React and Solid apps run and build with them, and take the entry as an argument (`ghia dev [entry]`). `ghia/client` types `virtual:ghia/server`.

Pin the selected adapter and `@ghia/native` to the **same exact version**.
Ghia is still pre-1.0. Breaking changes can land before v1. Upgrade them
together.

### Solid quick start

Install Solid, the Solid adapter and the Vite toolchain:

```bash
pnpm add --save-exact @ghia/solid @ghia/native ghia solid-js
pnpm add --save-dev vite
```

Use Solid's preserved JSX. `solid()` compiles application `.tsx` and `.jsx`
files for Solid's universal renderer and selects the reactive client runtime.

```json
{
  "extends": "@ghia/solid/tsconfig",
  "compilerOptions": {
    "target": "ES2022",
    "module": "ESNext",
    "moduleResolution": "bundler",
    "types": ["vite/client"],
    "strict": true,
    "skipLibCheck": true,
    "noEmit": true
  }
}
```

`@ghia/solid/tsconfig` sets `jsx: "preserve"`, `jsxImportSource: "@ghia/solid"`
and `paths` for the two JSX runtimes, so a library that ships `.tsx` source
type-checks under pnpm. TypeScript replaces `paths` from an extended config, so
an app with its own `paths` copies those two entries; see
[docs/solid.md](./solid.md#typescript).

Host elements take `class` and `classList`, the `class` attribute that
[stylesheet](#stylesheets) rules match, as solid-js does on the web. A `ref`
variable can be typed with the tag's DOM interface (`let list!: HTMLDivElement`)
or as a `HostElement`, and a callback ref is given the element as both, so
TanStack Virtual's `measureElement` is a ref as it is; `motion.*` components
take the `ref` of the tag they render (`SolidHostRef<Tag>`). `SolidHostProps`
without a tag keeps a `HostElement` ref, which fits every element, so props of
that type spread onto any of them. The DOM types are the ones described under
[Point TypeScript at the Ghia JSX types](#1-point-typescript-at-the-ghia-jsx-types).

```ts
// vite.config.mts
import { defineConfig } from 'vite'
import { ghia } from 'ghia'
import { solid } from '@ghia/solid/vite'

export default defineConfig({
  plugins: [ghia({ entry: 'main.tsx' }), solid()],
})
```

```tsx
// main.tsx
import { createSignal } from 'solid-js'
import { render } from '@ghia/solid'

function App() {
  const [count, setCount] = createSignal(0)
  return (
    <div style={{ padding: 24, backgroundColor: '#1a1a1a', height: '100%' }}>
      <div onClick={() => setCount((value) => value + 1)}>
        <div style={{ color: '#e2e2e2' }}>Count: {count()}</div>
      </div>
    </div>
  )
}

render(() => <App />, { title: 'Solid Ghia', width: 800, height: 600 })
```

Run it with `ghia dev`. A save applies a component edit as a hot update
(local signal state resets) and re-runs the entry when no component accepts
the edit. `ghia build` writes `dist/main.js` and compiles it into `dist/app`,
one executable that embeds Bun and the native addon (about 128 MB). `ghia build
--no-compile` writes `dist/main.js` plus the Worker files and chunks, which run with plain `bun`, and
`ghia({ entry, compile: { outfile } })` moves the binary, and `ghia({ appId })` names the app's data directory, `~/Library/Application Support/<appId>`, where
`localStorage` keeps its file ([`location`, `history` and storage](#location-history-and-storage)); it defaults to the `name` in `package.json`.

```bash
ghia dev
ghia build && ./dist/app
```

Why `@ghia/native` is a direct dependency, the hot-reload rules, the vitest
setup and the gotchas are in the [Solid guide](./solid.md#install). A UI that
needs a database, the filesystem or long computations runs that code in a
Worker behind RPC: [Server code](./solid.md#server-code).

`@ghia/solid` targets stable Solid 1.9. Its peer range is `>=1.9 <2`.

#### Solid component libraries

A Solid library is compiled from its JSX source, by `solid()` with the app's other files. A library that publishes it
under the `solid` export condition (Kobalte's `@kobalte/core` does) runs unmodified; the compiled code finds the app's
`@ghia/solid` from inside `node_modules`, even in a pnpm store where the library does not depend on it.

`solid-js/web` is Solid's DOM renderer and Ghia has none, so `solid()` resolves that specifier to
**`@ghia/solid/web`**, in the UI process and in vitest (not in the server Worker). It exports what does not depend
on the DOM:

- everything `solid-js` exports, plus `createComponent`, `effect`, `insert`, `memo`, `mergeProps`, `spread`, `use` and
  `render`;
- `render(code, element, init, options)` is `solid-js/web`'s: it mounts `code` into the element it is given and returns a function
  that disposes it and empties the element. An element that has children keeps them: the code's nodes go after them, and
  a `<Show>` in `code` adds and removes only its own. `document` runs `code` under a root and inserts nothing. `init` is
  what the element is taken to hold already, and `options.owner` is the owner the code runs under (its contexts are
  readable). An `element` that is not of this window's document throws a `TypeError`. It does not open a window; that is
  [`render()`](./solid.md#render) of `@ghia/solid`;
- `spread(node, props, isSVG, skipChildren)` has `solid-js/web`'s signature (`isSVG` is ignored) and returns the props it has written; the compiled JSX of
  `@ghia/solid` uses `solid-js/universal`'s `(node, props, skipChildren)`. Both do what `solid-js/web` does where
  `solid-js/universal` does not: a prop that was in the spread and is not any more is removed (`{...(open() ? { "data-open": "" } : {})}` drops `data-open`, an `onClick` stops firing, a
  `style` is emptied), where `solid-js/universal` leaves its last value on the element. A `children` that changes
  (`<Dynamic component="div">{tab() === 1 ? <List /> : <Detail />}</Dynamic>`) replaces the nodes it inserted before;
- `Dynamic` and `createDynamic`: a string component is a host element given the other props, a function is called as a
  component;
- `Portal`: renders its children into a container `div` appended to `mount` (default `document.body`), removed when
  the portal is disposed; `ref` receives the container. It mounts in a render effect, as `solid-js/web`'s does, so its
  content is in place before an `onMount` or `createEffect` beside it runs. `useShadow` and `isSVG` are accepted and ignored;
- `isServer` (`false`) and `isDev`, which follows the `solid-js` build that loaded: `true` for its dev build (what vitest and
  `ghia dev` resolve), `false` for the production build;

The server-only API is there, with what `solid-js/web`'s browser build does with it: `getRequestEvent`, `useAssets`,
`getAssets`, `Assets`, `HydrationScript`, `generateHydrationScript` and `ssr`, `ssrElement`, `ssrAttribute`,
`ssrClassList`, `ssrStyle`, `ssrSpread`, `ssrHydrationKey`, `escape` and `resolveSSRNode` return `undefined` (so
`getRequestEvent()` is `undefined` on the client, as in a browser); `NoHydration` and `Hydration` render their
children; `getHydrationKey` reads Solid's hydration counter; `renderToString`, `renderToStringAsync` and
`renderToStream` log "is not supported in the browser, returning undefined" and return `undefined`;
`RequestContext` is a symbol. `delegateEvents` and `clearDelegatedEvents` do nothing, because compiled JSX attaches
every handler to its element and never produces delegated `$$event` handlers. `hydrate` throws: there is no
server-rendered DOM in a Ghia window. This is what lets `@solidjs/router` and `@solidjs/meta` compile from their JSX source. `@solidjs/router` runs, its `<Router>` on
[`window.history`](#location-history-and-storage); `@solidjs/meta`'s `Title` does not yet, for want of a `<title>` element
(see [deviations](./fork/deviations.md#solid-adapter)).

A module that imports a name `@ghia/solid/web` does not export (the helpers only the DOM compiler's output calls:
`template`, `setAttribute`, `className`, `classList`, `style`, `addEventListener`, `innerHTML`, ...) fails the build with
an error that names the module and the imports and says they need Solid's DOM renderer. It does not say the library as a
whole is DOM-compiled: a library that publishes its JSX source under the `solid` condition is compiled instead. See
[deviations](./fork/deviations.md#solid-adapter). An app that narrows `solid({ include })` has to keep those
`node_modules` files in it ([the Solid guide](./solid.md#using-solid-component-libraries)).

The full Solid adapter API is in the [Solid guide](./solid.md).

## Building

This section is for **working on Ghia itself**. To build an app with it, see
[Quickstart](#quickstart) instead. Installing the packages needs no Rust
toolchain and no submodule.

### Prerequisites

1. Rust toolchain
2. Node.js 18+
3. Xcode with Metal Toolchain (macOS)

```bash
# Install Metal Toolchain if needed
xcodebuild -downloadComponent MetalToolchain

# Install dependencies
pnpm install

# Check out the pinned GPUI fork
git submodule update --init --recursive

# Build native package
cd packages/native
bun run build

# Build the Vite package (the ghia command and plugin)
cd ../vite
bun run build

# Build React package
cd ../react
bun run build

# Build Solid package
cd ../solid
bun run build

# Run example (use tmux for long-running sessions)
cd ../../examples
bun run counter

# Run the Solid chat (ghia dev)
bun run chat-solid
```

## Usage

```tsx
import React, { useState } from 'react'
import { render } from '@ghia/react'

function App() {
  const [count, setCount] = useState(0)
  return (
    <div style={{ display: 'flex', gap: 8, padding: 16 }}>
      <div
        style={{ backgroundColor: '#3b82f6', borderRadius: 8, padding: 12, cursor: 'pointer' }}
        onClick={() => setCount(c => c + 1)}
      >
        <div style={{ color: '#ffffff' }}>Count: {count}</div>
      </div>
    </div>
  )
}

render(<App />, {
  title: 'My App',
  width: 800,
  height: 600,
  titlebarTransparent: true,
  windowBackground: 'blurred',
  trafficLightX: 16,
  trafficLightY: 17,
})
```

`render()` creates the native window, mounts React, and starts the frame loop.
The red traffic-light button quits the process. Start the app again from the
terminal.

The app ends, and `render()`'s frame loop runs `onTerminated` (`process.exit(0)` in
both adapters), on every way macOS asks it to quit: ⌘Q and the `Quit <appName>` menu
item, the last window closing, and the Dock's Quit, logout and restart. The host exits
the process, not AppKit, so it ends even when the app has other work keeping the event
loop alive (a `Bun.serve`).

| Option | Values | Purpose |
|---|---|---|
| `titlebarTransparent` | boolean | Hide the native titlebar so the app draws chrome under the traffic lights. The window then drags only from the boxes that set [`appRegion: "drag"`](#window-drag-regions) |
| `windowBackground` | `"opaque"` (default), `"transparent"`, `"blurred"` | Window fill. `"blurred"` is the macOS vibrancy backdrop |
| `trafficLightX` / `trafficLightY` | pixels | Traffic-light origin. The chat example uses `(16, 17)` |
| `appearance` | `"system"` (default), `"light"`, `"dark"` | Force the app light or dark, or follow the OS. See [Appearance](#appearance) |
| `kind` | `"normal"` (default), `"panel"` | `"panel"` is a normal window that can be the key window without activating the app, for appearance captures: see [A key window that does not activate the app](#a-key-window-that-does-not-activate-the-app). Anything else throws. `TestRenderer` validates it and opens its offscreen window with it, which is never key either way |
| `transparent` | boolean | Same as `windowBackground: "transparent"` when that option is unset |
| `appName` | string | Name inside the macOS `Hide X` and `Quit X` items. Defaults to `title` |
| `focus` | boolean, default `true` | `false` opens the window behind the active app, like `open -g` |
| `show` | boolean, default `true` | `false` opens the window hidden. Call `activateWindow()` to reveal it |
| `x` / `y` | CSS px | Where the window's top-left opens, in the global space [`screen`](#displays) reports: origin at the primary display's top-left, y down, so a display to the left of or above it is negative. The window opens on the display that contains the point, else the nearest. Both are needed, otherwise the window is centred on the primary display. With `fullscreen: true` it goes fullscreen on that display. As in Electron |
| `fonts` | string[] | Font files (`.ttf`, `.otf`, `.woff`, `.woff2`) read and passed to [`registerFont()`](#custom-fonts) right after the window opens, so `fontFamily: "Inter"` resolves without a system-wide install. Ghia ships no fonts: the app supplies its own files. Paths resolve against the process's current working directory, so pass absolute ones, e.g. `fileURLToPath(new URL("./fonts/Inter-Regular.ttf", import.meta.url))`. An unreadable path makes `render()` throw. On macOS a variable font follows `fontWeight` and `fontVariationSettings`; elsewhere it only renders its default instance, so pass one static file per weight |

Call it again after a save and it remounts the tree on the same window.

### A key window that does not activate the app

Glass tints, accent colours and the traffic lights look different in a window that is not key, and a window opened
with `focus: false` is not key, so a capture of it cannot check the key look. `kind: 'panel'` opens the window as a
non-activating panel (an `NSPanel`): it can be key while another app stays frontmost.

```tsx
render(<App />, { kind: 'panel', focus: true, windowBackground: 'blurred' })
```

- **It is a normal window otherwise.** The same titlebar, `resizable`, close and minimise buttons, `appearance`,
  `windowBackground`, `titlebarTransparent` and traffic-light options, at the normal window level (a panel is not
  raised above other windows, and it is not an overlay or a popup; under `GHIA_TEST_INVISIBLE_WINDOWS=1` a test's panel is
  raised to the floating level, see [fork/testing.md](fork/testing.md#live-windows-in-tests-stay-invisible)).
- **`focus: true` makes it key and does not activate the app.** The frontmost app stays frontmost. The panel then
  receives the keyboard like any key window, **whatever the owner types**, so open it only for a capture, close it
  right after, and never leave one open while the owner works. Focus tests use `GPUIX_BACKGROUND=1` instead
  ([Driving a live window](fork/testing.md#driving-a-live-window)). A test window that is invisible
  ([`GHIA_TEST_INVISIBLE_WINDOWS`](fork/testing.md#live-windows-in-tests-stay-invisible)) is no exception: an invisible non-panel window
  with `focus: true` (the default) becomes key and activates the app (the keyboard goes to a window nobody sees), so a
  test that does not need the keyboard passes `focus: false`.
- **`renderer.isWindowKey()`** is whether AppKit reports the window as the key window. `GPUIX_BACKGROUND=1` and
  `setWindowActive` do not change it. macOS only; it throws elsewhere.
- **`activateWindow()`** still activates the app, since that is what it asks for.
- An unknown `kind` makes `render()` (and `createTestRoot()`) throw. On Windows and Linux a panel is a normal window.


### The macOS menu bar

Ghia installs the application menu bar for you, so a fresh app already answers
`⌘Q`, `⌘H`, `⌥⌘H`, `⌘M`, and `⌘W`. Without it `NSApp.mainMenu` is nil, macOS
paints an empty menu bar, and those shortcuts do not exist at all: AppKit only
provides them through menu items.

```
Apple    <executable>             Edit                  Window
         ├ Services               ├ Cut        ⌘X       ├ (AppKit window tiling)
         ├ Hide <appName>   ⌘H    ├ Copy       ⌘C       ├ Minimize          ⌘M
         ├ Hide Others     ⌥⌘H    ├ Paste      ⌘V       ├ Zoom
         ├ Show All               └ Select All ⌘A       ├ Close Window      ⌘W
         └ Quit <appName>   ⌘Q                          └ (open windows)
```

**`appName` does not set the title of the application menu.** macOS takes that
from the executable, so `bun app.tsx` shows `bun` during development and a
`bun build --compile` binary shows its own file name. Only a real `.app` bundle
changes it. `appName` reaches the items inside the menu, and nothing else.

The **Edit menu** runs the same commands as the keys, and its four items are always enabled: see [Clipboard events](#clipboard-events).

Use **`render()`**, not `createRenderer()`, in the app entry. A full reload
under `ghia dev` re-runs the whole entry on save. `createRenderer()` plus `init()` would then
build a second host. `render()` is idempotent: the first call owns the window,
later calls only remount React.

`createRenderer()`, `createRoot()`, and `startFrameLoop()` stay public for
tests and custom hosts. Pass `{ renderer }` into `render()` when you already
have one.

**One renderer drives one root.** A renderer owns one window, one native root
id, and one event map, so `createRoot()` throws if that renderer already has a
mounted root. Call `unmount()` on the first root before you create another;
`render()` already does that for you.

**`createRoot(container)`** is React DOM's: `container` is an element of a mounted window, and the root renders into it beside
what it holds, as a portal root. It is how an app renders into a window `window.open('')` gave it ([below](#windowopen-and-the-window-object)):

```tsx
const win = window.open('', 'inspector', 'width=480,height=320')
const root = createRoot(win.document.body as PublicInstance)
root.render(<Inspector />)
```

The root belongs to that element's window: `useGpuix()` answers with its renderer, and the window's own root unmounting (the
window closing) unmounts it first, running the effects' cleanups. `root.unmount()` unmounts it alone. The second argument takes
only `onUncaughtError`; the window-level handlers (`onKeyDown`, `onSelectionChange`, ...) belong to the window's own root. The
element must be in a window with a mounted root, or `createRoot` throws a `TypeError`. A call with a renderer, as before, is that
renderer's window root.

Every `createRoot(renderer)` and `render()` registers, for the window, the factory `window.open` asks for an empty root, so
`window.open('')` works from any React app ([window.open](#windowopen-and-the-window-object)). `render()` keeps one slot for each
renderer it is given (`render(node, { renderer })`), and one for the window it opens itself; the runtime-error overlay and
`resetRender()` work on each.

**An element outlives its window.** A library keeps elements past the unmount of
their root and reaches them from a timer or a microtask: Base UI returns focus,
floating-ui measures. Once the window is gone (the test renderer after
`dispose()`, a live renderer after
its last window closed) the members an element reaches answer as a node that is not in
a document does in a browser, instead of throwing: `getBoundingClientRect()` is a zero
rect, `getComputedStyle` reads `""`, `focus()`, `blur()`, `scrollIntoView()` and the
pointer-capture calls do nothing, `matches(":focus")` is `false`, `style`, attribute and
listener changes only change the node, and observers observe nothing. A renderer method
an element cannot reach (the test renderer's `simulate*`, `drawFrame`, `captureScreenshot`)
keeps throwing. `element.ownerDocument.documentElement` is the document's `<html>` after
the unmount, never `null` ([see the document](#dom-classes-and-the-tree)).

### Background launch

`focus: false` opens the window **without taking focus**. The app you were
typing in keeps the caret and the active titlebar. `show: false` goes further
and opens no window at all, so the process runs with a live React tree and
nothing on screen.

```tsx
render(<App />, { title: 'Notes', focus: false })
```

**Turn this on whenever a coding agent runs your app.** An agent that starts
the app to check its work will otherwise yank the window in front of whatever
you are doing, mid-sentence, once per iteration. With `focus: false` the agent
still gets a real GPU-rendered window it can screenshot and click, and you keep
your editor. See [Let an agent drive the app](#let-an-agent-drive-the-app).

`activateWindow()` brings the window forward and focuses it. It is the only way
to reveal a `show: false` window. Reach it from any component with
`useGpuixRequired()`:

```tsx
import { useGpuixRequired } from '@ghia/react'

function Reveal() {
  const renderer = useGpuixRequired()
  return <div onClick={() => renderer.activateWindow?.()}>Show</div>
}
```

Outside React, call it on the renderer that `createRenderer()` returned.

### Window controls

The desktop renderer exposes GPUI's native minimize, zoom, and fullscreen
operations. Reach them through `useGpuixRequired()` or the renderer returned by
`createRenderer()`.

```tsx
function WindowControls() {
  const renderer = useGpuixRequired()
  return (
    <div style={{ display: 'flex', gap: 8 }}>
      <div onClick={() => renderer.minimizeWindow?.()}>Minimize</div>
      <div onClick={() => renderer.zoomWindow?.()}>Zoom</div>
      <div onClick={() => renderer.toggleFullscreen?.()}>Fullscreen</div>
    </div>
  )
}
```

`minimizeWindow()`, `zoomWindow()`, and `toggleFullscreen()` work on macOS,
Windows, Linux, and FreeBSD. `zoomWindow()` uses the platform's native zoom or
maximize operation. These methods are not available in the browser renderer.

`closeWindow()` closes this renderer's window and no other (macOS). The app
ends with its last window, as it does when the user closes it, and a window that
is already gone is a no-op. `isWindowClosed()` says whether the window is gone,
whether the user closed it (the close button, `⌘W`), `closeWindow()` did, or the
app quit; it is `false` before `init()`. `startFrameLoop` calls the
`onWindowClosed` option of the renderer whose window closed while the app goes on
for the others, and `onTerminated` once when the app ends.

A renderer whose window is gone behaves as closed: `applyBatch` only updates the
tree (so unmounting the root of a closed window works), a setter that only means
something for a window that is there (`setWindowTitle`, `setWindowSize`,
`activateWindow`, the window event listeners, `focusNext`, `blur`) does nothing,
and a native call that needs the window to answer (the window's size, bounds,
`captureScreenshot`, simulated input) throws `The window is closed`.

### Several windows on one app

Every `GpuixRenderer` that calls `init()` on a thread gets a window of its own
on the one app of that thread (macOS). The first creates the app and the menu
bar; the next ones open another window with the same options (`title`, `width`,
`height`, `x`, `y`, `kind`, `focus`, and the rest). Each renderer acts on its own
window only: its tree, scroll offsets, focus and events are its own, and the
element ids of two renderers may coincide. An `appearance` option on a window
after the first sets the app's override; a window that names none leaves it. One
frame loop serves all of them: `startFrameLoop(renderer)` for each renderer joins
it, the platform is pumped once per iteration, and `frameMs`, when given, is the
first renderer's.

```ts
const a = createNativeRenderer()
const b = createNativeRenderer()
a.init({ title: "A", width: 300, height: 200, x: 80, y: 120 })
b.init({ title: "B", width: 400, height: 260, x: 460, y: 120 })
startFrameLoop(a, { onTerminated: () => process.exit(0) })
startFrameLoop(b, { onTerminated: () => process.exit(0), onWindowClosed: () => console.log("B closed") })
```

Each window has its own `document` and window target: `documentOf(renderer)` and `windowOf(renderer)` from
`@ghia/native/host` (and `@ghia/native/testing`) give them, see [A document per window](#a-document-per-window). The global
`document` and `window` are the first window's. `window.open()` opens one from script ([below](#windowopen-and-the-window-object));
the adapters render into the windows it opens (`render(code, container)` in Solid, `createRoot(container)` in React), and a window
that an app makes itself with its own renderer gets its root with `createRoot(renderer)`, see [window.md](./fork/window.md#several-windows).

### Window drag regions

With `titlebarTransparent` there is no titlebar to grab, so the page says which
boxes move the window. `appRegion: "drag"` on the bar, `"no-drag"` on the
controls inside it:

```tsx
<div
  style={{
    appRegion: 'drag',
    height: 40,
    display: 'flex',
    flexDirection: 'row',
    alignItems: 'center',
    paddingLeft: 80, // clears the traffic lights
  }}
>
  <div>Inbox</div>
  <div style={{ flexGrow: 1 }} />
  <div style={{ appRegion: 'no-drag' }} onClick={compose}>Compose</div>
</div>
```

The value **inherits**, like `pointerEvents`, so the text and the spacer above
drag too, and a `"drag"` inside a `"no-drag"` inside a `"drag"` works. It does
nothing without `titlebarTransparent`: a window with its native titlebar drags
from that.

Regions follow Electron's `-webkit-app-region`, not hit testing. Every element
with a value contributes its layout box, in tree order, and the **last box that
holds the point wins**: `"drag"` adds, `"no-drag"` cuts. Z-order,
`pointerEvents`, `opacity`, `overflow` and `borderRadius` are ignored, so an
overlay without a value that covers part of the bar does not stop it dragging
there, and a rounded or clipped child still drags over its full box.

Two cases have no region. A `<virtual-list>`'s own box registers none, so
a `"drag"` on it marks nothing itself: its rows do, by inheritance, so the
region is the rows' boxes and not the list's. And a fullscreen window has no
drag regions at all, as in Electron: nothing drags, and the cursor and hover
are the page's.

An inline `<span>` laid out as part of a paragraph's text has no box of its
own, so its region is one rectangle per line it wraps over: the border box of
each line fragment. It inherits and cuts like any other box, so a `"drag"` span
in a `"no-drag"` paragraph drags on its text, on every line, and nowhere else.

What the page sees inside a drag region:

- **A press never arrives.** No `pointerdown`, `mousedown`, `mouseup` or
  `click`, no focus change, no `onMouseDownOutside` elsewhere. It moves the
  window, and a press that starts in a `"no-drag"` box is the page's as usual.
- **The pointer is outside the window.** Over a region with no button held,
  hover leaves and no move events fire; leaving it brings hover back. The
  cursor is the arrow whatever `cursor` says. The wheel still passes.
- **Right click reaches the page on macOS**, and so does ctrl-click, so a bar can
  have its own context menu. Only the left button moves the window.
- **A double click does what the titlebar does.** On macOS that is the user's
  "Double-click a window's title bar" setting (zoom, minimise or nothing); on
  Linux it toggles maximize.

| Platform | Support |
|---|---|
| macOS | Native. The move starts on the press, with no threshold |
| Windows | Native, and the OS owns the whole region: it drags, maximizes on double click and shows the system menu on right click, none of which the page sees |
| Linux | Implemented the same way, right click opens the window menu. Not exercised on a real Linux window yet |

[`examples/titlebar.tsx`](../examples/titlebar.tsx)
is the whole pattern: a drag bar with a button and an input cut out of it.
To test a press in a region, see [Window actions in tests](#window-actions-in-tests).

### Displays

`screen` lists the displays, as Electron's does. It works before the window
opens, so an app can pick where to open.

```ts
import { screen } from '@ghia/react'

screen.getAllDisplays()    // every display, in the order the OS lists them
screen.getPrimaryDisplay() // the one with the menu bar
```

A `Display` has `id`, `label` (the OS's name for it), `bounds` and `workArea`
(`bounds` without the menu bar and Dock), each a `{ x, y, width, height }` in the
global CSS px space of the `x` / `y` window options, `size` and `workAreaSize`
(`{ width, height }` of those two), `scaleFactor` (device pixels per CSS px),
`rotation` (0, 90, 180 or 270), and `internal` (the display built into the
machine). The primary display's `bounds` start at `(0, 0)`.

Both functions work on macOS only and throw elsewhere.

To open on the second display, centred in its work area:

```tsx
import { render, screen } from '@ghia/react'

const primary = screen.getPrimaryDisplay()
const target = screen.getAllDisplays().find((d) => d.id !== primary.id) ?? primary
const width = 800
const height = 600

render(<App />, {
  width,
  height,
  x: target.workArea.x + (target.workArea.width - width) / 2,
  y: target.workArea.y + (target.workArea.height - height) / 2,
})
```

### Appearance

By default the window follows the system light or dark setting. `appearance`
overrides it for the whole app:

```tsx
render(<App />, {
  appearance: 'dark', // 'system' (default) | 'light' | 'dark'
  onAppearanceChange(event) {
    setScheme(event.value) // 'light' | 'dark'
  },
})
```

Change it later, or read what the window is using right now, through the
renderer:

```tsx
function ThemeToggle() {
  const renderer = useGpuixRequired()
  return (
    <div onClick={() => renderer.setAppearance?.('light')}>
      Light (now {renderer.getAppearance?.()})
    </div>
  )
}
```

`setAppearance('system')` goes back to following the OS. `getAppearance()` is the
**effective** appearance, always `"light"` or `"dark"`, even while following the
system. GPUI's vibrant variants are reported as plain `"light"` / `"dark"`. An
unknown string throws, both in the `appearance` option and in `setAppearance`.

`onAppearanceChange` is a **window-level** callback on `render()` / `createRoot()`,
the same attachment as `onSelectionChange`. `event.value` is `"light"` or
`"dark"`. It fires when the effective appearance changes, whether the user
flipped the OS setting or the app called `setAppearance`. It does not fire for
the initial value, so read `getAppearance()` first, or use
`observeAppearance(renderer, subscribe, callback)` from `@ghia/react`, which
does both: it calls `callback` with the current value and then on every event
that `subscribe` delivers. In Solid, `createAppearance()` returns an accessor.

macOS applies `appearance` and `setAppearance`. On Windows and Linux they are
accepted and ignored, and `getAppearance()` reports GPUI's value for the
window. Ghia does not change the default theme of `<code-block>`, `<diff>` or
`<markdown>` with the appearance; pass those your own colors.

`TestRenderer` does what the live renderer does: the `appearance` option and
`setAppearance` apply to the test window, `getAppearance()` reads it back,
`onAppearanceChange` fires, and `light-dark()` and `prefers-color-scheme` follow.
`setAppearance('system')` restores the platform's appearance, and a test window
made without an `appearance` starts there. The override belongs to the platform,
not to the window (on macOS it is the process's `NSApplication.appearance`), so a
test that forces one and does not make another window leaves it set for the rest
of that process.

### matchMedia

`matchMedia(query)` works as it does in a browser: it returns a `MediaQueryList`
with `matches`, `media`, `addEventListener('change', ...)`,
`removeEventListener`, `onchange`, and the legacy `addListener` /
`removeListener`. A `change` event is a `MediaQueryListEvent` with `matches` and
`media`, and it fires only when `matches` flips.

```tsx
import { useMediaQuery, useReducedMotion } from '@ghia/react'

function Sidebar() {
  const wide = useMediaQuery('(min-width: 800px)')
  const reduceMotion = useReducedMotion() // true when the OS asks for less motion
  return wide ? <FullSidebar animate={!reduceMotion} /> : <Rail />
}
```

A query is evaluated against the window it is asked in, so each adapter hands you
one bound to the window your component is rendered in:

| | React | Solid |
|---|---|---|
| Bound `matchMedia` | `useMatchMedia()` | `createMatchMedia()` |
| Boolean that tracks a query | `useMediaQuery(query)` | `createMediaQuery(query)` (the query may be a signal) |
| OS reduced motion | `useReducedMotion()` | `createReducedMotion()` |

Code with no component to ask can import `matchMedia` from the adapter. It uses
the global window, which is the first window that mounted, and throws when no root
is mounted in it. Outside an adapter, `matchMediaFor(renderer)` from `@ghia/native/host`
binds to a renderer, and `windowOf(renderer).matchMedia(query)` is the same for another window.

Supported syntax is Media Queries Level 4: `and`, `or`, `not`, `only`, comma
lists, parentheses, and range syntax such as `(400px <= width < 800px)`. The
media types `all` and `screen` match, `print` and `speech` do not.

| Feature | Value in Ghia |
|---|---|
| `width`, `height`, `aspect-ratio`, `orientation` | The window's content size. `min-` / `max-` prefixes and ranges work. Lengths take `px`, `em`, `rem` (16px), `pt`, `pc`, `in`, `cm`, `mm`, `Q`, `vw`, `vh`, `vmin`, `vmax`. |
| `prefers-color-scheme` | The window's effective appearance, the same value as `getAppearance()`. |
| `prefers-reduced-motion` | The OS "Reduce motion" setting. |
| `prefers-contrast` | `more` when the OS "Increase contrast" setting is on, otherwise `no-preference`. |
| `forced-colors` | Always `none`. |
| `hover`, `any-hover` | Always `hover`. |
| `pointer`, `any-pointer` | Always `fine`. |
| `color`, `monochrome` | `8` and `0`. |

A query item that does not parse is `not all`: it never matches and `media`
reports `not all`. The other items of a comma list still count. A parenthesized
block that names a feature or value Ghia does not know, or whose nested condition has a
syntax error (`((min-width: 1px) and) or (hover)`), is `<general-enclosed>`,
whose result is unknown: false on its own and in an `and`, still unknown under
`not`, and it does not void a true sibling of an `or` (`(unknown) or (min-width:
100px)` matches in a wide window). An item that no window can make true that way
reports `not all`. A stylesheet's `@media` follows the same rule.

The OS settings are read on macOS (`NSWorkspace` accessibility display options)
and change events arrive from its notification. Windows, Linux and FreeBSD have
no OS read yet and report no preference. `prefers-color-scheme` changes arrive
on every desktop platform that reports appearance changes.

Resizing the window re-evaluates the size queries (`width`, `height`,
`aspect-ratio`, `orientation`) with no timer: the renderer reports each change of
the window's content size, and `change` fires when a list's result flips. A
`MediaQueryList` with no listener is not subscribed to anything.

Under test, the OS settings start as "no preference" regardless of the machine.
`TestRenderer.setMediaFeatures({ reducedMotion: true })` changes them and
delivers the `change` events, and `TestRenderer.setWindowSize(width, height)`
resizes the window the same way. The window is 1x, as headless Chrome's is, whatever display
the machine has: `createTestRoot({ scaleFactor: 2 })` opens it at the scale of a retina display,
and `TestRenderer.setWindowScaleFactor(2)` gives it that for the frames after it. The factor
stays until it is set again (`setWindowSize` does not reset it), and a screenshot is the
window's size times it. The window is the size asked, as headless Chrome's is, even when it is
wider or taller than the machine's displays (`createTestRoot({ width, height })` and `setWindowSize`
are not capped to a screen). `prefers-color-scheme` reports the system
appearance and cannot be flipped, for the reason given under Appearance.
The "Show scroll bars" setting (see [Scrollbars](#scrollbars)) works the same way:
`TestRenderer.setScrollbarStyle("classic" | "overlay")`.

### File picker

`promptForPaths()` opens the operating system's file picker. It resolves with
the selected absolute paths, or `null` when the user cancels.

```tsx
import { useGpuixRequired } from '@ghia/react'

function AttachFiles() {
  const renderer = useGpuixRequired()

  const attach = async () => {
    const paths = await renderer.promptForPaths?.({
      files: true,
      multiple: true,
      prompt: 'Attach',
    })
    if (paths) console.log(paths)
  }

  return <div onClick={attach}>Attach files</div>
}
```

With no options, the picker selects one file. Set `directories: true` to select
directories instead. macOS can select files and directories in one prompt;
Windows and Linux require one kind per prompt. Invalid options and platform
picker failures reject. The browser method rejects because browsers return
`File` objects, not operating-system paths. An injected custom renderer can
omit this optional capability.

On the current Windows GPUI backend, the system dialog does not distinguish
cancellation from other `IFileDialog::Show` errors, so both resolve with
`null`. This needs a fix in GPUI before Ghia can report those errors.

`accept` filters the selectable files with the HTML `accept` syntax:
extensions, MIME types and `type/*` wildcards, separated by commas and
case-insensitive.

```tsx
await renderer.promptForPaths?.({ accept: '.png,.jpg,image/*,application/pdf' })
```

A file matches when it matches any entry, `*/*` matches everything, and
directories are never filtered. A token that is neither `.ext` nor
`type/subtype` rejects the prompt, so a typo cannot silently widen the picker.
macOS and Linux apply the filter. Windows ignores `accept` for now, because
its GPUI backend has no filter support and a MIME type needs an extension
table there; filter the returned paths yourself.

### EyeDropper

On macOS, `EyeDropper` is defined globally and works as in the browser:

```tsx
if (typeof EyeDropper !== 'undefined') {
  const controller = new AbortController()
  const { sRGBHex } = await new EyeDropper().open({ signal: controller.signal })
  // '#ff8000'
}
```

`open()` shows the system magnifier and resolves with a lowercase `#rrggbb` in
sRGB. It rejects with an `AbortError` when the user presses Escape, and with
`signal.reason` when `signal` aborts. Windows and Linux do not define
`EyeDropper`, like a browser without it. It is a global only; nothing is
imported.

macOS cannot dismiss the magnifier from code. After an abort the picker stays
on screen until the user clicks or presses Escape, and `open()` rejects with an
`InvalidStateError` until then. The test renderer cannot run it, so test your
handling with a stub `EyeDropper`.

| Platform | `focus: false` | `show: false` |
|---|---|---|
| macOS | window orders in front without becoming key, like `open -g` | honored |
| Windows | `SW_SHOWNOACTIVATE` | honored |
| Linux | **ignored**, the window opens focused | **ignored** |

The process still gets a **Dock icon** on macOS. GPUI sets the regular
activation policy, so there is no menu-bar-agent mode yet. For a real
background daemon, run the app from a `launchd` agent in
`~/Library/LaunchAgents/`; launchd never activates the process.

### Custom fonts

`registerFont()` makes a font that is not installed on the machine available to
`fontFamily`. It takes the bytes of a **TrueType, OpenType, WOFF or WOFF2** file
(`.ttf`, `.otf`, `.woff` or `.woff2`).

```tsx
import { readFileSync } from 'node:fs'
import { useGpuixRequired } from '@ghia/react'

function LoadFonts() {
  const renderer = useGpuixRequired()
  useEffect(() => {
    renderer.registerFont?.(readFileSync('./Inter-Regular.ttf'))
  }, [renderer])
  return <div style={{ fontFamily: 'Inter' }}>Hello</div>
}
```

The `fonts` window option is a convenience over this: `render(<App />, { fonts: [path] })`
and `createTestRoot({ fonts: [path] })` read each file and call `registerFont()` with its
bytes as soon as the renderer exists, so the same checks apply. An unreadable path throws
naming the path, before any window opens. Relative paths resolve against the process's
current working directory.

Text that already named the family repaints with the font once it is
registered, so there is no need to register before the first render. Register
every weight and style of a family you use; text picks the closest one.

The font must have family, full and PostScript names and a glyph for `"m"`.
GPUI aborts the process on a font without the names, and silently drops a font
without the glyph, so `registerFont()` throws for both and for bytes that are
not a font. Fonts load into the process and last until it exits.

A WOFF or WOFF2 file is unpacked and named by the platform's font loader (Core Text on macOS), so
it needs the same names and glyph, and a file the loader cannot read throws. The browser
renderer does not have this method, use `FontFace` there.

### Let an agent drive the app

Make focus opt-in through the environment, so a human run behaves normally and
an agent run stays out of the way:

```tsx
render(<App />, {
  title: 'Notes',
  focus: process.env.GPUIX_BACKGROUND !== '1',
})
```

```bash
bun app.tsx                      # you: window comes to the front
GPUIX_BACKGROUND=1 bun app.tsx   # agent: window opens behind your editor
```

`launch()` passes `env` straight through, so an agent script sets it once and
every screenshot, click, and assertion runs on a window that never interrupts
you:

```ts
import { launch } from '@ghia/react/automation'

const app = await launch({
  command: 'bun',
  args: ['app.tsx'],
  env: { GPUIX_BACKGROUND: '1' },
})

await app.getByTestId('bump').waitFor()
await app.getByTestId('bump').click()
await app.screenshot({ path: 'tmp/after-click.png' })
await app.close()
```

**Automation does not need the window to be key.** `click()` hits the last
painted bounds and `screenshot()` reads the GPU surface, so both work while the
window sits behind your editor, and even on a `show: false` window that is not
on screen at all.

```
  agent ──►  launch({ env: { GPUIX_BACKGROUND: '1' } })
                │
                ▼
           GPU window renders and paints without activation
                │
                ├──►  getByTestId(..).click()   ✓  hits the last painted bounds, focuses the input
                ├──►  screenshot({ path })      ✓  reads the GPU surface
                ├──►  fill() / press()          ✓  uses the live input pipeline, onFocus fires
                └──►  close()

  you   ──►  keep typing, your editor stays frontmost the whole time
```

**`GPUIX_BACKGROUND=1` is read by the library, not only by your entry file.** A
window that is not the active window fires no focus events, as in Chrome: no
`onFocus`, no `:focus-visible`, no caret, and `focusElement(id)` focuses nothing
visible, until the window is activated. An agent cannot activate the window
without taking your keyboard, so a window opened while the variable is `1`
emulates focus, as Chrome does with CDP's `Emulation.setFocusEmulationEnabled`.
The window behaves as active for focus:

- `onFocus`, `onBlur`, `focusin` and `focusout` fire on a click, on `focusElement`,
  `focus()`, `autoFocus` and Tab, and `:focus`, `:focus-visible` and the
  `focus`, `focusVisible` and `focusWithin` styles apply;
- an `<input>` and a `<textarea>` draw and blink their caret, and so does the caret of a focused editing host;
- text from `fill()` and `press()` arrives together with the focus events, in a
  window that is not key as in one that is.

It changes nothing else. The window is still not the key window and the app is
not activated, so the appearance things that follow the key state (glass tints,
accent colours, the cursor, tracking areas that exist only while the window is
key) keep their inactive look. Frame throttling and `inactive_frame_interval`
(`None`, see [frames-and-wakes.md](fork/frames-and-wakes.md#windows-that-are-not-key-78))
follow the real state too. There is no window-level `focus` or `blur` event
(nor `document.hasFocus()`); the first frame of an emulating window is the page
loading with focus emulation on, so an element focused before it (`autoFocus`)
fires its `onFocus` then, and `blur()` blurs the focused element as in any
window. Activating the window while emulating fires nothing again, and
`setWindowActive(false)` on a test window does not blur anything.

The variable is read once when the window opens; setting it later changes no
window. Unset (or any value but `1`) a window behaves as before.

Prefer `createTestRoot()` when you can. It opens **no window at all**, so
nothing can steal focus and keyboard input works. Reach for `launch()` plus
`focus: false` when the check needs a real window, real GPU paint, or a real
process.

### flushSync

The root is a **concurrent root**, so React commits in a later microtask.
`flushSync` forces the render and the commit to finish before it returns, the
same as in `react-dom`.

```tsx
import { flushSync } from '@ghia/react'

flushSync(() => setSidebarOpen(true))
```

It flushes **React only**, down to one `applyBatch` call. After it returns the
native retained tree is up to date, including styles and text.

It does **not** wait for GPUI. Layout and paint still happen on the next frame,
exactly like the browser paints after a DOM mutation. To see pixels, wait a
frame in the app, or call `renderer.flush()` in a test.

Use it when an ordering bug depends on the commit landing first: an unmount
before a remount, or a state change before you feed the next event.

### Partial redraw

A window on macOS draws only the part of the picture that a frame changed (a hover patch, a list scroll, a scrollbar's fade) and keeps the rest of the picture of the frame before. A list scroll copies the pixels of the list that stay and draws only what scrolled in. It is always on and has no option; the picture is the same as a whole draw, and only the GPU work changes. On the mailbox of ghia-bench (1280 x 800 at scale 1) a patch frame is 0.28 ms of GPU time instead of 0.84 and a frame built whole 0.92 instead of 0.85. A frame is drawn whole when the scene has an effect group (`opacity` below 1, `filter`, `backdropFilter`, a mask, a clip path), a surface or a native view, the window is transparent, or the window was resized: [docs/fork/paint-and-transforms.md](fork/paint-and-transforms.md#partial-redraw). `TestRenderer` has `presentFrame()` and `capturePartialPicture(path)` for tests of the picture.

## Debug frame overlay

GPUI paints frame-time stats into the window after layout. The overlay is not
a React element. A React FPS label would update every frame and cause more work.

```tsx
render(<App />, { title: 'My App', debugFrameOverlay: 'full' })
```

| Mode | What you see |
|---|---|
| `hidden` | nothing (default) |
| `minimal` | last draw time, e.g. `8.3 MS` |
| `full` | `CUR`, `1%`, `10%`, `MAX`, `FRAMES` |

Or call the renderer:

```ts
renderer.setDebugFrameOverlay('full')
renderer.cycleDebugFrameOverlay()
renderer.resetDebugFrameOverlayStats()
renderer.getDebugFrameOverlay() // 'hidden' | 'minimal' | 'full'
renderer.getDebugFrameOverlayStats()
// { currentMs, p90Ms, p99Ms, maxMs, frames, samples }
```

`p90Ms` is the overlay **10%** line. `p99Ms` is the **1%** line. Those are the slow tail.

The overlay shows **draw time**, not FPS. `8.3 MS` is about 120 Hz.

The chat example has a regression test for this: `examples/chat.perf.test.tsx`. It times mount, wheel draw, and sidebar clicks. It asserts p95, not every frame.

The default example suite excludes this hardware-timing test so shared CI runner variance does not fail functional checks. Run it explicitly on the target Mac:

On macOS, `THROTTLE=utility` restarts the process under `taskpolicy -c utility`. That pins work to E-cores. It is an **M1/M2 Air CPU** proxy, not Chrome 6x. GPU and RAM stay fast. `THROTTLE=background` is slower.

```bash
cd examples
THROTTLE=utility bun run test:perf
THROTTLE=utility bun run chat
```

## Hot reload

### 1. End the entry with `render()`

```tsx
// main.tsx
import { render } from '@ghia/react'
import { App } from './app'

render(<App />, { title: 'My App', width: 800, height: 600 })
```

```tsx
// app.tsx
export function App() {
  return <div style={{ padding: 16 }}>hello</div>
}
```

Keep `render()` out of the module that holds your components. Do **not** call
`createRenderer()` or `init()` here: a full reload re-runs the entry, and a
second `init()` would open a second window.

### 2. Start the app with `ghia dev`

```bash
ghia dev
```

This is the same command for Solid: [Solid hot reload](./solid.md#hot-reload).
`ghia dev` is a Vite dev server whose `ghia` environment runs inside the `ghia`
process, next to the native addon; `react()` in the Vite config (step 2 of the
[quick start](#quickstart)) adds React Fast Refresh to it.

### 3. Save the file

```
save a component module  ►  Fast Refresh swaps the components  ►  tree updates in place
save anything else       ►  the entry runs again                ►  render() remounts React
                     │
                     ▼
              GpuixRenderer, window, GPU stay
```

A module is a Fast Refresh boundary when every export is a component. An edit
to one re-renders its components with the new code and **keeps their `useState`,
and the state of every component around them**; the entry does not run again.
An edit to a module that is not a boundary (the entry, a file that also exports
a constant or a function) goes up to the modules that import it, and an edit
nothing accepts is a full reload: the entry runs again, `render()` remounts
React on the same window, and `useState` resets. The reload unmounts the old
tree before the entry runs, as a page reload does, so what the entry writes to
`document` before `render()` (a class on `document.documentElement`, a listener
on `document.body`) reaches the new tree's elements once
([the document before `render()`](#dom-classes-and-the-tree)). Hot updates keep working after
a full reload.

**Stays:** window, GPU device, native `.node` addon, GPUI scroll physics, and on
a Fast Refresh update also `useState`.

**Resets on a full reload:** `useState`, focus, React event handlers.

`react()` installs the refresh runtime as the first import of the entry, before
any component module loads. Without `react()` in the Vite config, JSX does not
compile; with the plugin but without that import, the first component module
throws `@vitejs/plugin-react can't detect preamble`. `vite.config`, the native
addon and `node_modules` are not hot; restart `ghia dev`.

Native `.node` edits still need a rebuild. See [Developing the Rust side](#developing-the-rust-side).

On **macOS**, `startFrameLoop` calls `renderer.tick()` when the main run loop has
work, instead of polling every 8 ms: a block on the main queue (which includes a
display-link frame step), a run-loop timer or an input event (AppKit's event
thread posts to the main queue, because nothing else wakes a main run loop that
JavaScript's event loop owns). The display link
runs only while a window asks for frames, so an idle window arms no timer and
gets one wake, a second after its last frame, to release spare drawables, and no
more until it draws again. Each tick drains only ready AppKit events and Core Foundation
sources, then returns without blocking JavaScript I/O. Wakes coalesce while
JavaScript is busy, and work that arrived meanwhile wakes the next tick. Input
wakes JavaScript as it arrives, once per batch of events, not at the next vsync.
A key event (`keydown`, `keyup`, a modifier change) is the exception: it gets a
tick of its own, with the events or the frame step before it ending their tick
first, so each key has a microtask checkpoint on both sides, as a browser gives
each key task ([frames-and-wakes.md](fork/frames-and-wakes.md#one-key-event-per-pump)).
The tick that ended for a key wakes the loop again at once, and `renderer.keyEventPending()`
reports it; with `frameMs` set, the timer path ticks again on the next turn of the
event loop in that case instead of waiting out `frameMs`. Mouse events queued
together are still handled in one tick.

A visible window that is not the key window animates at the display rate. A
window that is occluded or minimised gets no frames; animations keep time and
catch up when it shows.

Pass `{ frameMs }` to `startFrameLoop` to use fixed-rate timer polling instead.
Call `.stop()` on the returned handle to clear the wake callback.
For manual pumping, `renderer.setFrameWakeCallback(() => renderer.tick())`
registers a weak callback after `init()`. It returns `true` on macOS and `false`
on other platforms. Pass `null` to unregister; an already queued callback may
still arrive. The callback fires when the main run loop has work, not only for
frames, and fires again after the next `tick()`, so a manual caller needs no
timer.

A **runtime throw does not freeze the window.** The frame loop catches errors from
`tick()`, native event callbacks catch throws from React handlers, and `render()`
installs `uncaughtException` / `unhandledRejection` listeners so bun stays alive.
The window shows the stack and a **Reload** button that remounts the last
`render()` tree. A full reload under `ghia dev` also remounts. The process does not exit.

An error thrown while a frame's changes are flushed (releasing removed nodes, or applying
the batch to native) does not stop the flushes after it. Releasing the removed nodes and
sending the batch run apart, so a throw in the first never skips the second, and every
removed node is released even when another throws. When the flush was scheduled by a
change, the error goes to the root's `onUncaughtError`, and to `console.error` when the
root has none. In the Solid adapter, when code asked for the work (`root.render()`,
`root.flush()`, `root.flushSync()`, `root.dispatch()`, `root.unmount()`), the error is
thrown to that caller once all of it ran: the one error as it was, or an `AggregateError`
when several steps threw (its `errors` can hold further `AggregateError`s). `createRoot` and `render` in either adapter that fail to start release what they took, and throw the failure of the start as it was; if the release fails too, they throw one flat `AggregateError` whose `message` is the start's message and whose `errors` are the start's failure first, then the release's. `flushSync(fn)`
and `dispatch` run the flush even when `fn` throws, and throw both errors when both did.
React's root has `render()` and `unmount()` only: `unmount()` releases every step (the
tree, `<html>`, the listeners) and throws what failed the same way.

The Solid adapter treats a component's value that is an object but not a node as nothing:
it renders no content in its place (an empty text node holds the position) and calls
`console.warn("Unrecognized value. Rendered nothing in its place", value)` once for that
object. solid-refresh in dev makes a component that threw on mount render such an object
(`{ name: "[solid-refresh]Name" }`), which `solid-js/web` does not handle either way
(it leaves the previous content, and stringifies the object inside an array); see
[deviations.md](./fork/deviations.md#solid-adapter).

An error thrown by an **event handler** (an element's, or a `window` or `document`
listener's) does not stop the dispatch: the remaining handlers still run. The error
goes to the renderer's `onError` option when there is one, and otherwise is reported
as uncaught (`reportError`), like a DOM listener's. A simulate call in the test
renderer never rethrows it, so a test that expects the error passes `onError`.

On **Windows and Linux**, GPUI runs its normal blocking native event loop on one
dedicated Rust UI thread. `tick()` does not pump that loop. It only reports
whether the UI thread is still inside `Platform::run`. `startFrameLoop` still
creates a JavaScript timer so last-window-close can return false and `render()`
can `process.exit`, matching macOS. All platforms use GPUI's native platform,
window, renderer, input, scroll, clipboard, keyboard, and IME implementations.
The embedded macOS run-loop extension comes from the pinned GPUI fork.

> [!IMPORTANT]
> On macOS, never drive `tick()` from a `setImmediate` loop. That spins at tens of thousands of
> ticks per second and burns **73% CPU on a completely idle app**, versus **1%** when
> paced.

## Native animations

Use **`motion.div`** to animate from an initial style to a target style. React
sends the target once. Rust calculates intermediate values and requests GPUI
frames until the transition finishes, without a React render or N-API call for
each frame.

### Animate a target

```tsx
import { motion } from '@ghia/react'

function WelcomeCard() {
  return (
    <motion.div
      initial={{ width: 0, opacity: 0 }}
      animate={{ width: 320, opacity: 1 }}
      transition={{ duration: 0.25, ease: 'easeOut' }}
      style={{ overflow: 'hidden' }}
    >
      <div style={{ color: '#ffffff' }}>Welcome</div>
    </motion.div>
  )
}
```

Set **`initial={false}`** when the element must mount at its `animate` target, the
last value of a keyframe list, with nothing animating. Leave `initial` out and the
element mounts as it is and animates to `animate`, as Motion for React does: a
plain value runs from the element's own value, a [keyframe list](#keyframes) from
its first keyframe, so `animate={{ opacity: [0, 1, 0] }}` with
`transition={{ repeat: Infinity }}` pulses from the first frame. An
`AnimatePresence` with `initial={false}` blocks the mount animation of the
children it first renders, and an element that mounts later animates as usual.
Later `animate` changes still transition normally. If
a target changes while motion is active, the next transition starts from the
current visible value, so reversing an animation does not jump.

A property that `initial` does not name starts from the element's own `style`
value, as Motion for React reads it from the DOM, and otherwise from the CSS
initial value (`0` for padding, margin and radii, `1` for `opacity`,
`transparent` for `backgroundColor`, the element's `color` for the border colours,
`outlineColor` and `textDecorationColor`), or the inherited value for `color`: the parent's colour, or the
scheme's black or white at the root. An unset `width`, `height`, `minWidth`,
`minHeight`, `maxWidth` or `maxHeight` starts from the size layout gave the
element, read back from the previous frame. The measurement only fixes the
numbers: the clock starts at the style change, as for any other animation, so a
measurement that arrives frames later starts the animation that far in.

An unset border width (`borderTopWidth` and the other three sides) starts from the
width a `border` shorthand gives, or `medium` (`3px`), as in Chrome, and so does an
unset `outlineWidth`. The side's style does not enter: a `none` or `hidden` side lays
out with no border whatever its width animates to, but the animation under it already
runs from `3px`, so `animate={{ borderTopWidth: 7 }}` is `5px` halfway with or without a
`borderStyle`.

Where CSS computes an unset property to a keyword there is nothing to blend from:
`aspectRatio` is `auto` and `lineHeight` is `normal` (or a length, for a `motion`, which
takes a number only), and as in CSS those begin at their target. The unset `top`, `right`, `bottom`, `left` and `flexBasis` are `auto` too,
but `auto` is a value of its own there: it flips with a length, see below.
`fontSize` and `fontWeight` are inherited, so an unset one starts from the
computed value: the parent's (`fontSize: "2em"` computes against it as well),
or the initial `16px` and `400` at the root. So are `textUnderlineOffset`, `lineHeight`
(a number, which is what a `motion` takes), `visibility`, `borderSpacing` and the
other table properties, and `pointerEvents`: an unset one starts from the parent's.

### Targets and timing

Any `StyleDesc` longhand whose value is a number, a length, a colour, a filter list or a shadow
list can be animated, in `animate`, `initial` and `exit`:

| Target | Range or unit |
|---|---|
| `width`, `height`, `minWidth`, `minHeight`, `maxWidth`, `maxHeight` | any length, zero or greater, or `"auto"` (see below) |
| `top`, `right`, `bottom`, `left` | any length, may be negative, or `"auto"` (discrete, see below) |
| `marginTop`, `marginRight`, `marginBottom`, `marginLeft` | any length, may be negative, or `"auto"` (discrete, see below) |
| `paddingTop` ... `paddingLeft` | any length, zero or greater |
| `flexBasis` | any length, zero or greater, or `"auto"` or `"content"` (discrete, see below) |
| `rowGap`, `columnGap`, the four `border*Radius` corners | any length, zero or greater |
| `borderTopWidth` ... `borderLeftWidth`, `outlineWidth`, `fontSize` | any length without a `%` (a `fontSize` `%` is of the parent's, so px), zero or greater |
| `outlineOffset` | any length without a `%`, may be negative |
| `scrollbarWidth`, `lineHeight` (a number), `flexGrow`, `flexShrink`, `aspectRatio` | numbers, zero or greater |
| `opacity` | `0` through `1` |
| `zIndex` | an integer: it blends as a real and rounds half up, as in Chrome (`0` to `10` is `3` a quarter in and `8` at three quarters); an unset one is `auto`, which does not blend |
| `borderSpacing` | one or two lengths without a `%`, zero or greater; both blend, and layout is given whole pixels (Chrome keeps the spacing in a `short`, so `2.5px` is `2px`) |
| `verticalAlign` | a length or a percentage of the line height (a length and a percentage blend as a `calc()`); a keyword (`baseline`, `sub`, `top`, ...) is discrete against a length and another keyword |
| `fontWeight` | `1` through `1000`, or a keyword such as `"bold"` |
| `fontVariationSettings` | `'"wght" 650, "wdth" 90'`, or `normal` |
| `textUnderlineOffset` | `auto`, or any length or percentage, may be negative |
| `textDecorationThickness` | `auto`, `from-font`, or any length or percentage; a negative one paints a device pixel, as zero does |
| `backgroundColor`, `color`, `borderColor`, `borderTopColor` ... `borderLeftColor`, `outlineColor`, `textDecorationColor`, `scrollbarColor`, `selectionColor` | any colour Ghia parses |
| `boxShadow` | one shadow or a list |
| `filter` | `none` or a list of `blur()`, `brightness()`, `contrast()`, `grayscale()`, `hue-rotate()`, `invert()`, `opacity()`, `saturate()`, `sepia()` and `drop-shadow()`; see below |

`padding`, `margin`, `inset`, `borderWidth`, `borderColor`, `borderRadius`, `gap` and `flex` are shorthands that
expand to their longhands, so `animate={{ borderRadius: 8 }}` also overrides a
`borderTopLeftRadius` in `style`. When a description names a shorthand and one of
its longhands, the one written later wins, as in CSS. `flex` is `flexGrow`, `flexShrink`
and `flexBasis`, as CSS animates it, written as it is in a style (`"1 1 0px"`, a lone
number `n` is `n 1 0%`): `"1 1 0px"` to `"3 1 100px"` is `"2 1 50px"` halfway. (The logical
shorthands such as `paddingBlock` are not targets: animate the sides. A motion value cannot be
bound to `flex`: bind the three longhands.)

A shorthand written with several values gives each side, axis or corner its own
value, and each animates on its own:

```tsx
<motion.div
  initial={{ padding: '4px 8px', borderRadius: '10px 20px / 5px' }}
  animate={{ padding: '12px 24px 12px 8px', borderRadius: '50%' }}
/>
```

A corner moves both its radii, so `"50%"` is an ellipse on a wide box and
`"10px / 20px"` to `"30px / 40px"` is `"20px / 30px"` halfway. Keyframes of such
strings split frame by frame.

**`auto` margins, insets and `flexBasis`.** CSS cannot interpolate `auto` with a length,
so a pair of them is discrete: `marginLeft: "auto"` to `100` is `auto` until the eased progress
reaches a half and `100px` after, in `animate`, keyframes and CSS animations, and a CSS
transition runs it only under `transition-behavior: allow-discrete` (otherwise it jumps).
`flexBasis: "content"` is a keyword of the same kind, discrete against a length and against `auto`.
An unset margin is `0`, which blends, and an unset inset or `flexBasis` is `auto`, which flips.
`margin: "0 auto"` gives each side its own.

Naming a discrete property (`display`, `position`, `overflowX`, `pointerEvents`, `tableLayout`, ...) or an
unknown key is an error, not a silent no-op; a CSS transition runs them (see
[CSS transitions](#css-transitions)).

**Lengths.** A length is its px and its percentage, whatever unit it is written
in, and two lengths blend part by part, as Chrome blends them: `calc(100% - 20px)`
to `calc(50% + 10px)` is `calc(75% - 5px)` halfway, and `20px` to `50%` is
`calc(10px + 25%)`. `em`, `rem` and the viewport units are px by then, from the
element's font size and the window (a motion value keeps `em` and `rem` until it is
applied, see [Motion values](#motion-values)). A `calc()` that comes out negative is clamped,
and a target that is negative whatever the basis is an error, as is a `%` where CSS
takes none (the border widths and the outline). A spring or a retarget keeps its
speed on each part. The percentage stays a share of its basis, so a parent that
resizes mid-animation is followed exactly and nothing is measured. The basis is
the containing block, or the border box for a corner radius. `height` and `width`
also move to or from `"auto"`:

- The sizes, insets, margins, padding and `flexBasis` resolve a `%` against the
  parent's content box, along the axis CSS uses: `width`, `minWidth`, `maxWidth`,
  `left`, `right`, all four margins and all four paddings against its width
  (`marginTop` and `paddingTop` too, as in CSS), `height`, `minHeight`,
  `maxHeight`, `top` and `bottom` against its height, and `flexBasis` against the
  main size of the flex container (its height in a `column`, its width otherwise).
  The percentage follows the parent if it resizes mid-flight, and the style
  settles on the unit you asked for. A root element has no parent, so it resolves
  against the window's content size, as the initial containing block does in a
  document. An absolute box resolves against its nearest positioned ancestor's
  padding box in layout, but motion measures the parent's content box, so the two
  differ by the padding of that parent (and by the ancestor, when the parent is
  not positioned).
- A `%` `height` follows CSS when the parent's height is not definite: it behaves
  as `auto`, so the animation runs to the content height (and the style settles on
  the `%`, which lays out as `auto`). A height is definite when it is in px, a `%`
  that itself resolves, an absolute box with `top` and `bottom`, or a flex item
  its definite container sizes (the main size of a column, the stretched cross
  size of a single-line row). Grid items are never counted as definite, so a `%`
  height in a grid cell with fixed rows runs to the content height. An absolute
  or fixed box always resolves its `%` height. `minHeight` and `maxHeight` keep
  their share of the parent's height.
- `height: "auto"` is the height the content wants. The target follows the
  content while it grows (a spring keeps its velocity), the end is rounded up to
  a whole device pixel so nothing clips, and the style goes back to a literal
  `auto` when the animation settles. `height: 0` to `"auto"` and back is an
  accordion. An element that is not painted (inside a `display: none` subtree)
  has nothing to measure and jumps to its target.
- `width: "auto"` is the same for the width the content wants: `width: 0` to
  `"auto"` and back is a horizontal accordion. It animates through `motion`, CSS
  transitions and CSS animations. Transitions and animations need
  `interpolateSize: "allow-keywords"`, as for `height`, and `animate` is not gated
  by it. The content's width needs an extra layout of the element's subtree, so
  an element that can animate `width` to or from `auto` pays one more layout per
  frame, and the natural width is measured one frame after the element is first
  painted. The clock still starts at the style change.

Only `auto` and an unset start (see above) need a measurement; every other
length, `calc()` and mixed unit included, is exact from the first frame.

**Colours** interpolate with premultiplied alpha, so a fade to `transparent`
keeps its hue. The space depends on who animates. In `motion` (`animate`,
springs, motion values) every pair blends in Oklab, like
`color-mix(in oklab, ...)`: a red to blue move does not pass through a dull
purple. CSS transitions and CSS animations follow CSS Color 4 instead: when both
colours of a pair are written in a legacy syntax (hex, a name including
`transparent`, `rgb()`, `rgba()`, `hsl()`, `hsla()`) they blend in sRGB, so
`red` to `blue` passes through `#800080`; any other pair (`oklch()`, `lab()`,
`oklab()`, `hwb()`, `color()`, `color-mix()`, or a legacy colour against one of
those) blends in Oklab. Each pair of neighbouring keyframes picks its own space,
`light-dark()` has the syntax of the side it picks, and `currentColor` counts as
a modern syntax. A transition interrupted midway continues in the space its
current colour was blended in. Overshoot is clamped to sRGB.
Targets and keyframes take any colour a style does, and they resolve in the
element's colour context: `currentColor` is the element's own `color` (the
parent's for `color` itself), `light-dark()` follows its `colorScheme`, and
`color-mix()` and `color()` work too. A new `color`, `colorScheme` or window
appearance resolves them again and the track runs to the new colour. CSS
animation keyframes and `<svg>` `fill` and `stroke` do the same. A CSS transition
judges a change by computed values, as browsers do: `light-dark()` computes to
the colour its scheme picks, so a flip of `colorScheme` or of the window
appearance starts a transition on a property that has one (or restarts a running
one whose end it changes, from the value showing); a running transition whose end
colour is the same after the flip is left alone. `currentColor` computes to
itself, so a new `color` starts no transition of its own on a `currentColor`
property: it follows the colour showing each frame, including a `color`
transition.
`hover` and `active` colours of an ancestor are not part of that context. A
motion value is not tied to one element, so its colours resolve as on a root with
`colorScheme: "light dark"` and keep what they resolved to.

**Box shadows** animate per layer (offset, blur, spread and colour). When the
lists differ in length, the shorter one is padded with `0 0 0 0 transparent`
layers, as CSS does. If a layer's `inset` differs between the two lists, the
shadow switches at the halfway point instead of interpolating.

**`fontVariationSettings`** blends per axis between two values that name the same
axes (in any order). Any other pair, `normal` against a list included, is discrete
and flips at the halfway point. `animate`, keyframes and `@keyframes` flip with no
opt-in; a CSS transition runs the flip only with `allow-discrete`
(`transition: 'font-variation-settings 1s allow-discrete'`). A keyframe track of three or more
values flips as a whole when any two of its values differ. An unset start is the
inherited value. A `<span>` animates it too, by `motion.span`, a CSS transition or a CSS animation: the
paragraph is laid out again each frame.

**`textUnderlineOffset` and `textDecorationThickness`** blend between two lengths (a percentage is of `1em`
and blends with px as a `calc()`), on an element and on a `<span>`. `auto` and `from-font` are no length, so a
pair that has one flips at the halfway point, and a CSS transition runs that flip without `allow-discrete`, as
Chrome's does for these two. An unset thickness starts from `auto`, which is not inherited. An unset offset starts
from the offset it inherits, which is `auto` when no ancestor sets one. The painted thickness is a whole number of
device pixels (see [Inline text](#inline-text)), so an animated one steps from line to line, and a negative
thickness (which an animation can pass through) paints one device pixel, as zero does.

The **transition** uses seconds, like Motion for React:

| Option | Default | Values |
|---|---:|---|
| `duration` | `0.3` | Non-negative seconds |
| `delay` | `0` | Non-negative seconds |
| `ease` | `"easeOut"` | `"linear"`, `"ease"`, `"easeIn"`, `"easeOut"`, `"easeInOut"`, `[x1, y1, x2, y2]`, or a CSS timing function string (`"ease-in"`, `"steps(4, jump-start)"`, `"linear(0, 0.25 75%, 1)"`) |

**`filter` blends as the Filter Effects spec says.** Two lists with the same functions at the same
positions blend function by function (a blur radius as a length, `hue-rotate()` as an angle,
`drop-shadow()` by offset, radius and colour). A shorter list is padded with the identity of each missing
function (`blur(0)`, `brightness(1)`, `grayscale(0)`, ...), and `none` is the empty list, so `none` to
`blur(4px) brightness(1.5)` blends both functions from their identity. Lists that name different functions
at some position flip at the halfway point of the eased progress. Blur, brightness, contrast and
saturate stay at zero or above under a spring's overshoot, and the amounts of the 0 to 1 functions are held
to that range. The same rules hold for CSS transitions, CSS keyframes, Web Animations and Motion keys, and a
filter animation is paint only, so it patches. A `url()` filter does not animate.

**A target's own `transition`** is Motion's: `animate`, `exit`, a variant and each `while*` target take a
`transition` beside their keys (`exit={{ scale: 0.6, transition: { duration: 0.1 } }}`). It replaces the
component's `transition` as a whole for the keys of that target (there is no `inherit`), and the rules
below then run on it, so a target whose transition holds only a `delay` keeps the default of each key.
A target without one plays with the component's. `exit` plays with its own, never `animate`'s; the way back
out of a `while*` plays with `animate`'s own, not the gesture's. `initial` accepts a `transition` and ignores
it, as Motion does. A list of variant names plays all of them with the last transition among them (Motion
gives each name's keys that name's transition).

**Per-property transitions** use Motion's shape. A property uses
`transition[property]`, then `transition.default`, then the curve fields at the
top level. Each level replaces the next as a whole, it is never merged, and every
property keeps its own `delay`.

**The default transition** is Motion's, per key. A property whose transition
describes no curve (there is none, or it holds only `delay`, `repeat`, `repeatType`
and `repeatDelay`) runs:

| Keys | Default |
|---|---|
| More than two keyframes, any key | `easeOut` over 0.8 s |
| `x`, `y`, `z`, `translateX`, `translateY`, `translateZ`, `rotate`, `rotateX`, `rotateY`, `rotateZ`, `skew`, `skewX`, `skewY`, `transformPerspective` | a spring: stiffness 500, damping 25, rest speed 10 |
| `scale`, `scaleX`, `scaleY` | a spring: stiffness 550, damping 30 (critically damped, `2 * sqrt(550)`, towards 0) |
| everything else (`opacity`, `width`, colours, `scaleZ`, ...) | `cubic-bezier(0.25, 0.1, 0.35, 1)` over 0.3 s |

Any other field, `type` or `ease` or `duration` among them, makes the transition
describe the curve, and the curve fields you leave out take their usual defaults
(a tween of 0.3 s with `easeOut`, a spring of stiffness 100). As in Motion, a
transition that has an entry for another key, `{ x: { duration: 0.5 } }`, counts as
describing the curve of the keys it has no entry for, so they run the 0.3 s `easeOut`
tween; a `delay` beside `default` or an entry is not inherited by it. The `transition`
of a variant or a gesture target replaces the component's as a whole. `animate(value,
target)` on a motion value is a key with no name: never a spring.

```tsx
<motion.div
  animate={{ opacity: 1, backgroundColor: '#3b82f6', paddingLeft: 24 }}
  transition={{
    duration: 0.3,
    opacity: { duration: 0.15, ease: 'linear' },
    paddingLeft: { type: 'spring', stiffness: 300, damping: 24 },
  }}
/>
```

A key in `transition` that is neither a curve field, `default`, nor an animatable
property is an error. Changing the target or transition of one property
restarts only that property, from where it is now; the others keep running.
A property left out of a later `animate` keeps running toward its old target.

Variants and shared layout animations are not available yet. See
[Keyframes](#keyframes) for lists of values.
**Exit** uses `AnimatePresence`, like Motion for React.

### Move, scale and turn

A `motion` component takes Motion's transform keys in `animate`, `initial`, `exit`, variants, keyframe lists, gestures and
`style`. They move the painted element, so a tick lays nothing out and costs a patched frame
(see [Frame cost in tests](#frame-cost-in-tests)).

```tsx
<motion.div
  initial={{ x: -24, scale: 0.96, opacity: 0 }}
  animate={{ x: 0, scale: 1, opacity: 1 }}
  transition={{ type: 'spring', duration: 0.3, bounce: 0 }}
/>
```

| Key | Value | At rest |
|---|---|---|
| `x`, `y`, `translateX`, `translateY` | a number (px) or a CSS length; a `%` is of the element's own border box | `0` |
| `scale`, `scaleX`, `scaleY` | a number, or a percentage in a static `style` | `1` |
| `rotate`, `rotateZ`, `skew`, `skewX`, `skewY` | degrees, or a CSS angle (`"0.25turn"`, `"1rad"`), also in a motion value | `0` |
| `originX`, `originY` | a fraction of the border box (`0.5`, the default, is the middle) or a CSS length | `0.5` |
| `z`, `translateZ` | a number (px) or a CSS length without `%`, toward the viewer | `0` |
| `rotateX`, `rotateY` | degrees, or a CSS angle | `0` |
| `scaleZ` | a number | `1` |
| `transformPerspective` | a distance in px, from 0 up: `perspective(<n>px)` in front of the element's own transform | `0` (none) |
| `originZ` | a number (px) or a CSS length without `%`; replaces the depth of `transformOrigin` | `0` |

- **They compose in Motion's order**, around the origin: `transformPerspective`, `x`, `y`, `z`, `translateX`, `translateY`,
  `translateZ`, `scale`, `scaleX`, `scaleY`, `scaleZ`, `rotate`, `rotateX`, `rotateY`, `rotateZ`, `skew`, `skewX`, `skewY`.
  Any one of them replaces the `transform` string of the same element, as in Motion, so use one or the other.
- **On a `motion` component `scale` and `rotate` are Motion's**, a factor and degrees; on a plain element they are the CSS
  properties of [Transforms](#transforms), which take strings too. Tweens, springs, keyframes, `transition` per key and
  [motion values](#motion-values) bind to every key (`style={{ x: motionValue }}`). A motion value that drives an angle key
  holds a number of degrees or a CSS angle, and the two mix in degrees (`0` to `"1turn"` passes `"180deg"`); it reads back in
  degrees (`"0.5turn"` is `"180deg"`).
- **An element with a key off its default is a stacking context and the containing block of its `absolute` and `fixed`
  children**, as with a `transform`. Keys all at their defaults (`x: 0`, `scale: 1`) are `transform: none`, as in Motion,
  which writes no transform for them: no context and no containing block until a key moves, and the frame where one leaves or
  returns to its default is a layout frame. Motion's `none` also replaces a static `style.transform` on the same element.
- **`transform` is a key of its own.** `animate`, `initial`, `exit`, variants, keyframe lists and the gestures take a CSS
  transform list or `none`, and a motion value holding one (`"translateX(10px) rotate(45deg)"`) can be bound to `transform`.
  It is the element's transform list: Motion's keys beside it are ignored, as in Motion, and a static `style.transform` is
  replaced by the keys or by it. Two lists blend as a CSS transition blends them. Other CSS transform properties (`translate`,
  `rotate`, `scale`, `transformOrigin`) animate through [CSS transitions](#css-transitions) and
  [CSS animations](#css-animations); `x` is not a CSS property, and `transition: all` leaves the keys alone. Name it in the
  `transition` prop of the component.

```tsx
<motion.div
  initial={{ transform: 'translateX(-24px) rotate(-8deg)' }}
  animate={{ transform: 'translateX(0) rotate(0deg)' }}
/>
```
- **The depth keys** (`z`, `translateZ`, `scaleZ`, `rotateX`, `rotateY`, `originZ`) are seen the way the CSS functions they stand for
  are: through a `perspective` on the parent or the element's own `transformPerspective`, or inside a
  `transformStyle: 'preserve-3d'` chain (see [Three dimensions](#three-dimensions)). Without either, a `rotateX` is a vertical
  squash and `z` moves nothing. `perspective` and `perspectiveOrigin` are the CSS properties of the element: put them on the
  parent, in `style` or in `animate`, where they tween like any length (`perspective: 'none'` against a length flips at the
  middle). The depth keys tween, spring and bind to motion values like the others, and their ticks are patched frames.
- **Reduced motion** makes the keys jump to their target, as it does `width` and `top` (see
  [MotionConfig and reduced motion](#motionconfig-and-reduced-motion)). CSS transforms are not reduced.
- A `<span>` ignores all of them (see [Animate an inline span](#animate-an-inline-span)).

### Springs

Set **`type: "spring"`** to animate with a damped spring instead of a timed
curve. Rust evaluates the spring analytically each frame, so it does not depend
on the frame rate, and it needs no React render or N-API call per frame.

```tsx
<motion.div
  animate={{ top: row * 32 }}
  transition={{ type: 'spring', duration: 0.16, bounce: 0 }}
/>
```

Describe a spring one of two ways. Mixing the two forms is an error.

| Form | Options | Defaults |
|---|---|---|
| Physics | `stiffness`, `damping`, `mass` | `100`, `10`, `1` |
| Duration | `duration` (seconds to settle, `0.01` to `10`), `bounce` (`0` to `1`) | `0.8`, `0.3` |

`bounce: 0` is critically damped, so it settles without overshoot; larger values
oscillate longer. The duration form is converted to stiffness and damping with
the same formula as Motion's `spring()`. `stiffness`, `damping`, and `mass` must
be greater than `0`; `sqrt(stiffness / mass)` and `damping / (2 * mass)` must be
at most `1e6`.

These apply to every spring:

| Option | Default | Values |
|---|---:|---|
| `delay` | `0` | Non-negative seconds. The element holds its start until the delay passes |
| `restDelta` | `0.5`, or `0.005` when the move is under 5 | Distance from the target, in the property's unit, under which the spring may settle. The percentage part of a length is in percentage points, and its defaults are the tight ones. Not read by a spring given by `duration` and `bounce` |
| `restSpeed` | `2`, or `0.01` when the move is under 5 | Speed, in units per second, under which the spring may settle (percentage points per second for the percentage part). Not read by a spring given by `duration` and `bounce` |

`ease` is not accepted with `type: "spring"`, and the spring options are not
accepted without it.

A spring **keeps its speed when the target changes**. Moving `top` from one row
to the next while it is still travelling bends the path instead of stopping and
restarting, which is what makes a hover highlight glide between rows. A tween
that is interrupted by a spring hands over its current speed as well. A spring
interrupted by a tween starts the tween from rest.

Springs overshoot, so the applied value is clamped to the property's range
(`opacity` to `0..1`, lengths that cannot be negative to zero or greater, colours
to sRGB), while the spring itself keeps the unclamped value. Margins, insets and
shadow offsets are not clamped. Targets are still validated as before. A colour
or shadow spring carries its speed per channel when the target changes. A spring ends as Motion's does: one given by
`duration` and `bounce` when `duration` has passed, one of physics at the first multiple of 50 ms at which every animated
value is within `restDelta` and `restSpeed` of its target. `onMotionComplete` fires then, and from then on the value is the
target itself (a value that is within its thresholds at some instants and not at others no longer stops short of it), for a
`motion` element and a motion value (`animate(value, 1, spring)`) alike.

`AnimatePresence` exit works with springs: the child leaves after the spring
settles. A spring drives the [transform keys](#move-scale-and-turn) like any other.

### Keyframes

A property in `animate` or `exit` takes a list of values instead of one. It
moves through them in order over one `duration`, spread evenly.

```tsx
<motion.div
  animate={{ width: [0, 120, 80], opacity: [0, 1, 0.6] }}
  transition={{ duration: 1, ease: 'linear' }}
/>
```

A `null` stands for the keyframe before it, or for the value the property
starts from when it comes first: `width: [null, 100, 60]` leaves from wherever
the element is. A list of one value is that value. The same list works in
`exit`, which leaves `AnimatePresence` once the last keyframe plays, and on
`motion.path`, `motion.circle` and the other SVG shapes
(`strokeDasharray: ['4', '2']` is two keyframes).

| Option | Default | Values |
|---|---:|---|
| `times` | evenly spaced | One number per keyframe, from `0` to `1` and ascending. Keyframes before the first or after the last time hold their value |
| `ease` | `"easeOut"` | One easing for every segment, or a list with one per segment (one fewer than the keyframes) |
| `repeat` | `0` | Extra iterations after the first. `Infinity` loops for ever and `onMotionComplete` never fires |
| `repeatType` | `"loop"` | `"loop"` plays every iteration from the first keyframe, `"reverse"` plays odd iterations backwards in time (their easing runs backwards too), `"mirror"` plays them through the keyframes in reverse order with the same timing and easing |
| `repeatDelay` | `0` | Seconds held on the last value between iterations |

`duration` is the length of one iteration. A `times` or `ease` list in a shared
transition (the top level or `default`) applies to the properties whose
keyframes it fits and is left out for the others, which use the rest of the
transition (an `ease` list left out becomes the default ease): in `animate={{ width: [0, 50, 100], height: 10 }}`
with `times: [0, 0.2, 1]`, only `width` follows the times. To give a property
its own, name it: `transition={{ duration: 1, width: { times: [0, 0.2, 1] } }}`.
That list must fit the property's keyframes: one of the wrong length makes the
description invalid, so the element does not animate and the renderer logs a
warning. A spring animates between two keyframes only and takes `repeat` but not
`times` or an `ease` list.

```tsx
<motion.div
  animate={{ opacity: [0.4, 1] }}
  transition={{ duration: 0.8, ease: 'easeInOut', repeat: Infinity, repeatType: 'mirror' }}
/>
```

A list is keyframes unless it is itself one value of the property: a shadow
list, or a list of numbers for `strokeDasharray`. Keyframes of those are a list
of lists. `animate(value, [..], transition)` on a [motion value](#motion-values)
takes the same lists and transition fields.

### Animate SVG shapes

`motion.path`, `motion.circle`, `motion.ellipse`, `motion.rect`, `motion.line`,
`motion.polyline`, `motion.polygon`, `motion.g`, `motion.image`, `motion.text`,
`motion.tspan`, `motion.feGaussianBlur`, `motion.feOffset`, `motion.feFlood` and
`motion.feDropShadow` animate the attributes of a shape inside an `<svg>`. They
take the same `initial`, `animate`, `exit` and `transition` as `motion.div`,
including per-key transitions, springs and `AnimatePresence`, but the keys are
SVG attributes instead of style.

```tsx
<svg viewBox="0 0 100 100" width={100} height={100} style={{ color: '#5ca9ff' }}>
  <motion.path
    d="M10 50 L90 50"
    stroke="#000"
    strokeWidth={8}
    initial={{ pathLength: 0 }}
    animate={{ pathLength: 1 }}
    transition={{ duration: 1, ease: 'easeInOut' }}
  />
</svg>
```

| Key | Value |
|---|---|
| `pathLength`, `pathOffset`, `pathSpacing` | Numbers, Framer's normalised draw: `pathLength` is the stroked fraction of the outline (default 1), `pathOffset` moves where the stroke starts, `pathSpacing` is the gap after it (default 1, one dash). They set the dash for you, so do not combine them with `strokeDasharray` |
| `strokeDasharray`, `strokeDashoffset` | A number, a list or `"4 2"`, and a number. Lists of different lengths are repeated to a common length |
| `strokeWidth`, `opacity`, `fillOpacity`, `strokeOpacity` | Numbers. Opacities are `0..1` |
| `fill`, `stroke`, `floodColor` | Colours, interpolated like `backgroundColor` (premultiplied alpha, Oklab in `motion`). `none` counts as transparent |
| `floodOpacity` | A number, `0..1` |
| `cx`, `cy`, `r`, `rx`, `ry`, `x`, `y`, `width`, `height`, `x1`, `y1`, `x2`, `y2` | Numbers in user units |
| `stdDeviation`, `dx`, `dy`, `refX`, `refY`, `fontSize`, `letterSpacing` | Numbers in user units. `stdDeviation` blurs by one number on both axes |
| `d` | Path data. Both paths are made absolute first; with the same commands every number is interpolated, otherwise the value switches halfway through the progress (or when a spring passes halfway) |

A key that `initial` does not name starts from the element's own attribute, and
then from the SVG default (`fill` black, `stroke` transparent, opacities 1,
`strokeWidth` 1, `stdDeviation` and `dx` 0). `r`, `width`, `fontSize` and similar have no default, so an animation of
one that the element does not declare jumps to its target. Naming a key that is
not in the table, or a style such as `backgroundColor`, is an error.

#### CSS keyframes on SVG properties

[CSS animations](#css-animations) animate SVG properties too, without `motion`:
a shape's `style` takes `animation` (and its longhands), and `defineKeyframes`
takes the SVG properties CSS animates. This is the way to write a stroke that
draws itself in:

```tsx
defineKeyframes('draw', { from: { strokeDashoffset: 180 }, to: { strokeDashoffset: 0 } })

<svg viewBox="0 0 200 100" width={200} height={100}>
  <path
    d="M10 50 L190 50"
    stroke="#000"
    strokeWidth={4}
    strokeDasharray={180}
    style={{ animation: 'draw 1s ease-out forwards' }}
    onAnimationEnd={() => console.log('drawn')}
  />
</svg>
```

- **Properties.** `fill`, `stroke`, `strokeWidth`, `strokeDasharray`,
  `strokeDashoffset`, `strokeOpacity`, `strokeMiterlimit`, `fillOpacity`,
  `opacity`, `floodColor`, `floodOpacity`, `stopColor`, `stopOpacity`,
  `fontSize`, `letterSpacing`, `cx`, `cy`, `r`, `rx`, `ry`, `x`, `y`, `width`,
  `height` and `d` (path data, or `path("...")` as in CSS), each on the elements
  a browser applies it to. A value is a number in user units (a `"12px"` string
  is read as 12), a colour, a dash list or path data, as for `motion`.
  `pathLength`, `pathOffset` and `pathSpacing` are Framer's draw keys, and `x1`
  to `y2`, `stdDeviation`, `dx`, `dy`, `refX` and `refY` are attributes and not
  CSS properties: `defineKeyframes` refuses them. A name that is both a style and
  an SVG property (`opacity`, `width`, `height`, `fontSize`) is the SVG one on a
  shape and the style on any other element; a property with no meaning on the
  element it reaches (`r` on a `<div>`, `backgroundColor` on a `<circle>`) is
  ignored, as a browser computes it and never paints it
- **Where it runs.** On a shape, a group or any other element in the `<svg>`
  (`style` takes the `animation` and `transition` properties only, as the shape is painted by its
  `<svg>`), and on the `<svg>` itself. The `<svg>`'s values are written on its
  root, so the shapes inherit them as in CSS (`fill`, `stroke`, `strokeWidth`,
  the dash properties and `fontSize` inherit; a shape's own attribute wins over
  an inherited value). A shape's animation beats its attribute, its group's
  value and its own `motion`. A missing `from` or `to` is the value the shape
  has without the animation: its attribute, else the nearest ancestor's for an
  inherited property (`fontSize` falls back to the font the `<svg>` inherits,
  16px by default), else CSS's initial value. That is `0` for `strokeDashoffset`,
  `cx`, `cy`, `r`, `x`, `y` and `letterSpacing`, `1` for `strokeWidth` and the
  opacities, `4` for `strokeMiterlimit`, black for `fill`, `stopColor` and
  `floodColor`, and `none` for `stroke`, `strokeDasharray` and `d`. `rx`,
  `ry`, `width` and `height` are `auto`
- **Events and Web Animations.** `onAnimationStart`, `onAnimationEnd` and the
  rest fire from the shape and bubble, and `getAnimations()` on its ref lists its
  `CSSAnimation`s and `CSSTransition`s, which play back like any other
  ([Web Animations](#web-animations))
- **Paint.** A paint of `none` against a colour swaps halfway, as in Chrome (it
  does not fade, as in `motion`). A keyframe may write `none` or `auto` against a
  value (`strokeDasharray`, `d`, `rx`, `ry`, `width`, `height`, and a missing
  endpoint of them): that interval swaps halfway, and each interval of a property
  with several keyframes decides on its own, so a blend followed by a swap blends
  first. Dash lists of different lengths repeat to a common length, and
  paths blend when their commands match (relative commands are made absolute and
  implicit repeats written out) and swap halfway otherwise. The flags of an arc
  never decide it: the radii, rotation and end point blend, and each flag is its
  blend rounded half up
- **Transitions.** A change of an SVG attribute on a shape or the `<svg>` runs a
  [CSS transition](#css-transitions) when that element declares one in its
  `style` (`style={{ transition: 'fill 1s' }}`), for the properties above, as
  Chrome runs it for the same change of the attribute or of the inline style.
  Adding an attribute runs from the property's initial value and removing one runs
  to it. A transition declared in the same update as the change runs it. A shape
  follows a change of an inherited property above it (`fill`, `strokeWidth`, ...)
  unless it sets its own, and the `<svg>` transitions the attributes it sets, with
  its shapes showing the value in between. A property that does not blend (a paint,
  a dash list or a path against `none`, a path of other commands, `auto` against a
  length) does not run, and swaps halfway under `transition-behavior: allow-discrete`.
  `getAnimations()` lists a `CSSTransition` per property with the CSS name
  (`stroke-dashoffset`), and the events are the ones of a box and bubble to the
  `<svg>`. A property a `motion` animation drives is not transitioned, as on a box

The attributes that are not CSS properties above are neither keyframed nor
transitioned ([deviations](./fork/deviations.md#motion)).

Because the `<svg>` is rasterised as one image, an animated shape paints a new
image every frame. The `<svg>` keeps the image it last painted and drops it from
the texture atlas when it makes the next one, so an animation holds one atlas
entry per `<svg>`, not one per frame. The cost is one rasterisation per frame, made in
the paint that needs it whatever the size of the `<svg>` (a job would show every tick the
image of the tick before), so a loop on the shapes of a large `<svg>` is patched like one on a
small one. An `<svg>` clips to its box and is culled when nobody sees it, and a stroke loop on its
shapes is then carried on without a frame, as a CSS loop on a `div` is.

### Gestures and variants

Every `motion.*` (`motion.div`, `motion.span` and the SVG shapes) takes Framer's
gesture props, and answers to them natively, with no render per hover or press.

```tsx
<motion.div
  style={{ width: 100, height: 40, backgroundColor: '#ff0000' }}
  whileHover={{ width: 200, backgroundColor: '#0000ff' }}
  whileTap={{ scale: 0.95, transition: { type: 'spring' } }}
  transition={{ duration: 0.3 }}
  onHoverStart={(event, info) => console.log(info.point)}
/>
```

- **`whileHover`, `whileTap`, `whileFocus`, `whileInView`.** Each is a target (a
  style object with an optional `transition` for its own animation, or variant
  names) that the element animates to while the gesture is on it, and back from
  when it ends, to its `animate` value or, if that does not name the property, to
  its `style`. Hover is `:hover` (the pointer is over the element or what it
  holds), tap is a primary press that began on it, whatever is under the pointer
  when it is released, and focus is `:focus-visible`: a mouse press does not
  match, Tab does, and the element needs a `tabIndex` to take focus. When several
  apply to a property the order of priority is Framer's, lowest first: `animate`,
  `whileInView`, `whileFocus`, `whileHover`, `whileTap`. An element that is leaving
  `AnimatePresence` answers to none of them: what they moved goes back as the exit
  takes over (Framer lets the active gestures go on with the properties `exit` does
  not name).
- **`whileInView`** is on while any of the element is in the viewport. It watches
  the element with an `IntersectionObserver` and `viewport` takes Framer's options:
  `once`, `root` (a ref), `margin` (the `rootMargin`) and `amount` (`"some"`,
  `"all"` or a fraction). `onViewportEnter(entry)` and `onViewportLeave(entry)`
  are called as it enters and leaves (never leaves with `once`).
- **Callbacks.** `onHoverStart` and `onHoverEnd` (`pointerenter` and
  `pointerleave`), `onTapStart` (a primary press on the element), `onTap` (the
  press ends on the element or what it holds) and `onTapCancel` (it ends
  elsewhere, or is cancelled), each called with `(event, { point })`, `point`
  being the pointer's window position. They run beside the `onPointer*` handlers
  you write, not instead of them. Framer's keyboard tap (Enter on a focused
  element, which also adds `tabindex="0"` to an element with `whileTap`) is not
  built.
- **`variants`** name targets: `initial="hidden" animate="shown"`, a list of names
  (later ones win), a function of `custom` as a variant, and a `transition` inside
  a variant, which the animation to that variant plays with in place of the
  component's. A name that a component with `variants` does not define throws; a
  component with none only hands its names down.
- **Names go down.** A component whose `initial`, `animate`, `exit` or `while*` is
  a name controls variants, and hands those names to the `motion.*` components in
  it that have `variants` and do not control any themselves. They take the names
  they leave out: `initial` and `animate` as they change, `exit` while the
  component leaves, and a `while*` while the controlling component's gesture is
  on, whatever the pointer is over: hover the parent and the child with the same
  names moves. A name that a child's `variants` do not define is skipped. A
  child's own `while*` wins over the name it was handed, and answers to its own
  gesture. A component that writes a name of its own, or `inherit={false}`, breaks
  the chain; a name in an object (`animate={{ ... }}`) does not. Framer's
  `staggerChildren`, `delayChildren` and `when` are not built: every child animates
  at once ([deviations](./fork/deviations.md#motion)).
- **SVG shapes** take `variants` and the names handed down to them, so an icon
  moves when the button around it is hovered. A shape takes no pointer or focus
  event of its own (the `<svg>` is one image), so its own `whileHover`,
  `whileTap` and `whileFocus` never turn on; `whileInView` and the viewport
  callbacks need a box a shape does not report.

### Animate an inline span

`motion.span` animates what an inline `<span>` shows inside text, with the
`initial`, `animate`, `exit`, `transition` and `variants` of Framer's
`motion.span`, and answers to `whileHover`, `whileTap`, `whileFocus` and
`whileInView` (see [Gestures and variants](#gestures-and-variants)). It is available in `@ghia/react` and `@ghia/solid`, and the type
of its props is `MotionSpanProps`.

```tsx
<div style={{ color: '#e2e2e2' }}>
  Saved{' '}
  <motion.span
    initial={{ backgroundColor: '#ffe58a00', color: '#e2e2e2' }}
    animate={{ backgroundColor: '#ffe58a66', color: '#ffffff' }}
    whileHover={{ paddingLeft: 8, paddingRight: 8, borderRadius: 4 }}
    transition={{ duration: 0.4 }}
  >
    3 files
  </motion.span>
</div>
```

A span is text that its paragraph paints, not a box of its own, so it animates
what CSS lets an inline box show and Ghia's inline model draws: `opacity`, the
colours (`color`, `backgroundColor`, `textDecorationColor`, `outlineColor`,
`borderColor` and the four `border*Color` sides), the font of its text
(`fontSize`, `fontWeight`, `fontVariationSettings`, `lineHeight`, `verticalAlign`), its `padding`,
`margin` and `borderWidth` (with their sides), `borderRadius` (and its corners),
`outlineWidth` and `outlineOffset`, and `textUnderlineOffset` and
`textDecorationThickness`. They blend as on a `motion.div`, and run natively
without a render per frame, in the order CSS uses (the `style`, then CSS
transitions, then `motion` and motion values, then CSS animations). `initial` is
on the first frame, so nothing flashes the `animate` value first. A key of any
other property (`width`, `display`, `flexGrow`, ...) in `initial`, `animate`,
`exit`, a `while*` target or a variant **throws and names the property**, and
TypeScript rejects it. `opacity` fades the box as a group (see
[Painting an inline box](#painting-an-inline-box)).

The padding, margin, border widths and font of a span take space along the line,
so while one of them moves the paragraph is laid out again every frame: the text
after the span moves, a line that no longer fits wraps and the paragraph grows,
as in a browser. The colours, opacity, radii and outline do not change the layout.
(Letter and word spacing and `textShadow` are not drawn on an inline box, so there
is nothing to animate.)

- **Gestures and variants** are those of every `motion.*` (see
  [Gestures and variants](#gestures-and-variants)); a span's hover, tap and
  focus are the states of the `hover`, `active` and `focusVisible` entries of its
  `style`, with no entry needed, and focus needs a `tabIndex`.
- **`exit` inside `AnimatePresence`** works as on a `div`: the span stays
  mounted until its exit has finished, and is then removed. Without an `exit` it
  is removed at once.
- **Motion values in `style`.** A motion value in the `style` of a span (of a
  `motion.span` or a plain `<span>`) drives any of the properties above, from the
  same native sample as on an element. Binding one to any other property throws and
  names it.
- **Transforms, layout and drag have no effect.** A transform does not apply to a
  non-atomic inline box in CSS, so the transform keys (`x`, `y`, `scale`, `rotate`,
  `skew`, ... in `animate`, a target or `style`) are accepted and ignored, and so
  are `layout`, `layoutId`, `layoutDependency`, `onLayoutAnimation*`, `whileDrag` and
  Framer's `drag*` props: a layout animation and a drag move a box with a transform,
  which a span cannot show, so no layout animation runs and none of its callbacks is
  called ([deviations](./fork/deviations.md#motion)). (`draggable` and the DOM `onDrag*` events are the
  ordinary ones.) A `Reorder.Item` rendered `as` a span renders and does not reorder.
- A span that is a flex or grid item, or has `display: block`, is laid out as an
  element and paints its colours the same way, but still takes only the keys above.

### Animate a sidebar

Animate an **outer clipping container** and keep the inner sidebar at a fixed
width. This reveals or hides the content without reflowing its text on every
frame.

```tsx
import { motion } from '@ghia/react'
import type { ReactNode } from 'react'

function SidebarFrame({
  collapsed,
  children,
}: {
  collapsed: boolean
  children: ReactNode
}) {
  const sidebarWidth = 252
  const dividerWidth = 1

  return (
    <motion.div
      initial={false}
      animate={{ width: collapsed ? 0 : sidebarWidth + dividerWidth }}
      transition={{ duration: 0.2, ease: 'easeOut' }}
      style={{
        display: 'flex',
        flexDirection: 'row',
        height: '100%',
        flexShrink: 0,
        overflow: 'hidden',
      }}
    >
      <div style={{ width: sidebarWidth, height: '100%', flexShrink: 0 }}>
        {children}
      </div>
      <div style={{ width: dividerWidth, height: '100%', flexShrink: 0 }} />
    </motion.div>
  )
}
```

The **chat example** uses this pattern. The sidebar remains mounted while its
outer width moves between `253` and `0` pixels.

### Animate unmount

A `motion.div` with **`exit`** only leaves after that target finishes, and only
when it is a child of **`AnimatePresence`**. Without `AnimatePresence`, React
destroys the node on the same commit.

```tsx
import { AnimatePresence, motion } from '@ghia/react'

function Toast({ show }: { show: boolean }) {
  return (
    <AnimatePresence>
      {show ? (
        <motion.div
          key="toast"
          initial={{ opacity: 0 }}
          animate={{ opacity: 1 }}
          exit={{ opacity: 0 }}
          transition={{ duration: 0.2, ease: 'easeOut' }}
        >
          <div>Saved</div>
        </motion.div>
      ) : null}
    </AnimatePresence>
  )
}
```

Give every child a **unique `key`** when more than one child can leave. Set
**`initial={false}`** on `AnimatePresence` to skip enter on the first paint.
A child with no `exit` is removed without a tween. Exit still completes when
the target already matches, when the node is outside a virtual list's painted
window, or when invalid runtime data makes the native target unusable.

`AnimatePresence` also accepts **`onExitComplete`**, which runs after every
leaving child is gone. `useIsPresent()` reports whether a custom descendant is
leaving. `usePresence()` returns the same status plus `safeToRemove`, for a
custom exit that decides when the retained child can unmount. Any component
below a child of `AnimatePresence` can call them, at any depth: while the child
leaves, `isPresent` is false there, and a child whose descendants called
`usePresence()` stays until each of them has called `safeToRemove` (and until its
own `exit` animation, if it has one, is done). A caller that never calls
`safeToRemove` keeps the child for good; unmounting it counts as done. Outside an
`AnimatePresence` the status is always present.

In Solid both return an accessor (`usePresence()` is `[isPresent, safeToRemove]`
with `isPresent: () => boolean`). Solid disposes the effects of whatever a `Show`,
a `For` item or `{cond && <Item/>}` stops rendering, so inside an
`AnimatePresence` each component runs in a scope of its own that is kept until
the child it sits in is removed: effects and `onCleanup` of a leaving child's
descendants run on until then, and `useIsPresent()` can be read in an effect or
in JSX. A component that renders nothing is placed in the child by the element
written around it. Elements and effects written directly in a `Show` or `For`
callback (outside a component) are not kept: they stop updating when the child
leaves, as before.

```tsx
import { usePresence } from '@ghia/react'

function DeferredRemoval() {
  const [isPresent, safeToRemove] = usePresence()

  return (
    <div onClick={() => !isPresent && safeToRemove?.()}>
      <div>{isPresent ? 'Ready' : 'Click to remove'}</div>
    </div>
  )
}
```

#### `mode`, `custom` and `popLayout`

**`mode`** decides how entering and leaving children overlap.

| `mode` | Behaviour |
| --- | --- |
| `"sync"` (default) | Entering and leaving children animate together. |
| `"wait"` | A child that enters while another is leaving renders only after every exit is done, then `onExitComplete` runs. Children that stay keep rendering. |
| `"popLayout"` | A leaving child is taken out of flow at once, so its siblings reflow while it fades. |

```tsx
<div style={{ display: 'flex', flexDirection: 'column' }}>
  <AnimatePresence mode="popLayout">
    {items.map((item) => (
      <motion.div
        key={item.id}
        layout
        exit={{ opacity: 0 }}
        transition={{ duration: 0.2 }}
      >
        <div>{item.label}</div>
      </motion.div>
    ))}
  </AnimatePresence>
</div>
```

`popLayout` reads the box the child last painted, and its parent's, through
`getElementBounds`, then sets `position: 'absolute'` with `top`, `left`, `width`
and `height` relative to the parent. As in CSS, an absolute child is placed
against its nearest positioned ancestor, so give the parent `position:
'relative'`. The parent's border is not subtracted. The child must take `style` (a `motion.*` or a host
element) and, in React, a `ref`; a custom component that spreads neither is not
pinned. Add `layout` to the siblings, as above, to glide them into the gap
instead of jumping. Bring a leaving child back and it returns to flow.

A window has one root element, so put `AnimatePresence` inside a `div` when more
than one child can be present.

**`custom`** is handed to the `exit` of every child that leaves, which may be a
function. The `custom` of `AnimatePresence` is the one read when the child
leaves, so it can change in the same render that removes the child. A
`motion.*` can also take `custom` itself, which is used when `AnimatePresence`
has none. An `exit` function is only called inside an `AnimatePresence`.

```tsx
<AnimatePresence custom={direction}>
  {page ? (
    <motion.div
      key={page}
      initial={false}
      animate={{ opacity: 1 }}
      exit={(direction) => ({ opacity: direction === 'left' ? 0.2 : 0.8 })}
    />
  ) : null}
</AnimatePresence>
```

`exit` is a target, a variant name, or a function of `custom` that returns one. A target
carries its own `transition` (`exit={{ opacity: 0, transition: { duration: 0.1 } }}`), which
replaces the component's for the exit.

`motion.div` accepts **`onMotionComplete`**. It runs when the current native
target settles. If React changes the target before an older completion reaches
JavaScript, the stale completion is ignored.

### Motion values

A **motion value** holds a number, a colour string, a CSS length string, a
multi-value string, a CSS angle (`"0.25turn"`) or transform list for the transform keys, a list of numbers or box shadows that changes over time. Put one in `style` where a property
`motion` can animate takes a plain value, and the element follows it every
frame in Rust, with no render and no N-API call per frame. `motion.div` accepts
them too. A bound value is applied after `animate` and `transition`.

```tsx
import { animate, useMotionValue, useTransform } from '@ghia/react'

function Meter() {
  const x = useMotionValue(0)
  const width = useTransform(x, [0, 1], [40, 240])
  const opacity = useTransform(x, [0, 1], [0.3, 1])
  return (
    <div
      style={{ width, opacity, height: 12, backgroundColor: '#4ade80' }}
      onClick={() => animate(x, 1, { duration: 0.4, ease: 'ease-out' })}
    />
  )
}
```

```tsx
import { animate, createMotionValue, createTransform } from '@ghia/solid'

function Meter() {
  const x = createMotionValue(0)
  const width = createTransform(x, [0, 1], [40, 240])
  const opacity = createTransform(x, [0, 1], [0.3, 1])
  return (
    <div
      style={{ width, opacity, height: 12, backgroundColor: '#4ade80' }}
      onClick={() => animate(x, 1, { duration: 0.4, ease: 'ease-out' })}
    />
  )
}
```

| | React | Solid |
|---|---|---|
| A value you write | `useMotionValue(initial)` | `createMotionValue(initial)` |
| Mapped through ranges | `useTransform(value, inputRange, outputRange, options?)` | `createTransform(value, inputRange, outputRange, options?)` |
| Computed in JS | `useTransform(value, fn)`, `useTransform(values, fn)`, `useTransform(() => ...)` | `createTransform(value, fn)`, `createTransform(values, fn)`, `createTransform(() => ...)` |
| Spring that follows a value, or has its own target | `useSpring(valueOrNumber, config?)` | `createSpring(valueOrNumber, config?)` |
| Speed in units per second | `useVelocity(value)` | `createVelocity(value)` |
| Listen to a value | `useMotionValueEvent(value, event, callback)` | `createMotionValueEvent(value, event, callback)` |
| Outside a component | `motionValue(initial)`, `animate(value, target, transition?)`, `isMotionValue(value)` | the same |

A value made with a hook or primitive lives as long as the component (React) or
the owner (Solid). `motionValue(initial)` has no owner: it keeps its state in
JavaScript and gets a native node while an element, a listener or a derived value
needs it, then gives it back. A value drives one window at a time.

- **Reading and writing.** `get()` reads the value at the current frame, so it
  is right even in the frame an animation started. `set(v)` writes it and leaves
  a running animation alone, as in Motion; `stop()` ends the animation, and
  `jump(v)` writes the value and ends it. To take over mid-flight, call `stop()`
  and then `set(v)`: the next animation starts from where the value is.
  `isAnimating()` is whether the value has an animation, as in Motion: it stays
  true after the controls' `stop()` and `cancel()` and is false once the animation
  finishes, the value's own `stop()` or `jump()` runs, or another `animate()`
  replaces it. `getVelocity()` (numbers only) reads the current speed.
- **`animate(value, target, transition?)`** takes the same `transition` as
  `motion` (tweens and springs, in seconds) and a `target`. The target may be a
  list of keyframes (`animate(x, [null, 100, 0], { repeat: Infinity })`, see
  [Keyframes](#keyframes)). `animate(element, ...)` is not supported. It returns
  Motion's playback controls (typed `AnimationPlaybackControlsWithThen`), which
  work on the animation natively, so a paused one costs nothing:
  - `pause()` holds the value where it is and `play()` goes on from there. The
    animation stays in effect, `isAnimating()` is true and no frame is asked for
    until it plays. `play()` on a finished animation starts it again.
  - `time` (seconds from the start of the delay, which it counts, and not held at
    the end: a seek past it reads back as set) and `speed` (2 is twice as fast, a
    negative speed runs backwards and finishes at the first keyframe) read and
    assign. A `speed` of 0 holds the value until `play()`, also if the speed is set
    to another number meanwhile, and the state stays `"running"`. `duration` is one
    iteration, a spring's from the time it takes to settle (`Infinity` if it does
    not in 20 s), and `iterationDuration` adds the delay.
  - `startTime` is milliseconds on the window's clock since it began (`null`
    before the animation starts, after it finishes and after `stop()` or
    `cancel()`), set by `play()` and the `time` setter. Only differences are
    comparable with Motion's, which counts from `performance.now()`.
  - `attachTimeline(timeline)` hands the clock to a timeline, as Motion does for
    `scroll()`: the animation no longer follows frames, `timeline.observe(controls)`
    is called (before the value is bound, when the animation starts) and may pause
    the controls and set `time`, and the function returned stops them. `play()`
    gives the frames back. There is no `scroll()`, `useScroll` or `ScrollTimeline`
    here, so the timeline is one you write.
  - `state` is `"running"`, `"paused"`, `"finished"` or `"idle"`.
  - `stop()` keeps the value and ends the controls for good. `cancel()` takes the
    value back to the first keyframe, and a later `play()` runs it again from
    there. `complete()` jumps to the last keyframe (the first, backwards).
    `animate()` on the same value replaces the animation: the old controls go
    idle and cannot be played again.
  - `finished` and `then` resolve when the animation finishes by itself or
    `complete()` ends it, with a new promise when `play()` starts a finished one
    again. After `stop()`, `cancel()` or a replacement they stay pending, and they
    never reject.
  - Controls used before the value is bound to a window apply when the animation
    starts, and `duration` and `iterationDuration` are known at once.

  It differs from Motion in a few edges ([deviations](./fork/deviations.md#motion)). A paused
  animation holds its value's node, so stop it when its component goes
  (`useEffect(() => () => controls.stop(), [])`).
- **Lengths.** A motion value reads `"20px"`, `"50%"`, `"2em"`, `"calc(100% - 20px)"`
  and the other [length](#lengths) syntaxes as a px part and a percentage part, and
  animates between any two lengths as the mix of the parts: `"20px"` to `"50%"` is
  `"calc(10px + 25%)"` halfway. A binding to `width` follows its parent's size exactly.
  `get()` reads a length back as px, a percentage, a font-relative length or a `calc()`.
  The motion value is not tied to an element, so `em` and `rem` stay multiples of the
  font size and resolve where the value is applied, against each bound element: `em` is
  that element's computed `font-size` (the parent's, for `fontSize` itself) and `rem` the
  root's, so `"2em"` bound to `marginLeft` is `40px` on a `20px` element and `20px` on a
  `10px` one, and `get()` reads `"2em"`. `vw`, `vh`, `vmin` and `vmax` resolve against the
  window when the value is written.
- **Multi-value strings.** `"0.5em 0.75em"`, `"10px / 20px"` or `"red blue"` is held
  and blended component by component. Bound to a shorthand (`padding`, `margin`,
  `inset`, `gap`, `borderWidth`, `borderColor`, `borderRadius`), each side, axis or
  corner follows its own component. Two strings with different numbers of values that
  a shorthand can fill out alike animate instead of jumping: `"8px"` to `"8px 16px"`
  moves the left and right from 8 to 16 and leaves top and bottom at 8. Counts no
  shorthand could pair (`"1px 2px"` against five values) flip at the halfway point.
- **Transforms.** The output range holds numbers, colours or shadows, and the
  input range may descend or repeat a value, which makes a step. `clamp: false`
  extrapolates, and `ease` is one easing or one per segment. A bad range is an
  error when the value is first bound.
- **Springs.** `useSpring(source)` chases another value and carries its speed;
  given a number it has its own target, which `set` moves. The config is
  `stiffness`, `damping` and `mass`, or `duration` and `bounce`, as for a
  `motion` spring.
- **Events.** `change` arrives with the frame that sampled it, `animationStart`
  and `animationComplete` when an animation begins and ends. Only values with a
  listener report to JavaScript. React runs the callback in a batch; Solid runs
  it inside `batch`.

**Not native-linked.** A function-form transform (`useTransform(value, fn)`,
`createTransform(() => ...)`) and `useVelocity`/`createVelocity` are computed in
JavaScript: they listen to `change` events, so they trail their inputs by a
frame and only update while they are bound. A range-form transform and a spring
that follows a value are evaluated in Rust at the same instant as their input, so
two elements driven by transforms of one value never drift apart. A function-form
transform tracks the motion values it reads with `get()`, not React state or
Solid signals.

### MotionConfig and reduced motion

`MotionConfig` sets defaults for every `motion.*` component below it. A nested
`MotionConfig` overrides only the props it sets.

```tsx
import { MotionConfig, motion } from '@ghia/react'

<MotionConfig transition={{ type: 'spring', duration: 0.4 }} reducedMotion="user">
  <motion.div animate={{ width: open ? 240 : 40, opacity: open ? 1 : 0.5 }} />
</MotionConfig>
```

- **`transition`** is used by a `motion.*` component that has no `transition` of
  its own. A component's own `transition` replaces it whole, it is not merged.
- **`reducedMotion`** is `"never"` (the default, as in Motion for React),
  `"always"`, or `"user"`, which follows `prefers-reduced-motion` and changes
  with the OS setting (see [`matchMedia`](#matchmedia)).

Reduced, `width`, `height`, `top`, `right`, `bottom` and `left` jump to their
target instead of animating, and so do [layout animations](#layout-animations).
Nothing else changes: padding, margin, `gap`, min and max sizes, `flexBasis`,
opacity, colours, shadows, radii and borders still animate with their
transition. This is Motion for React's rule for width, height and the insets;
Motion's [transform keys](#move-scale-and-turn) (`x`, `scale`, `rotate`, ...) jump
too, as Motion's transform animations do, while CSS transforms are not reduced.
The jump still counts as the animation settling: `onMotionComplete`
fires, and `AnimatePresence` exits complete. Flipping the setting while an
animation runs finishes the jumping properties at once.

`animate()` on a motion value follows the same rule when the value is bound,
through `style` of a `motion.*` component under the config, to `width`,
`height`, `top`, `right`, `bottom` or `left`: the value jumps and `finished`
resolves. Motion for React does not reduce a bare `animate(value)`; Ghia does,
so a bound size follows the setting ([deviations](./fork/deviations.md#motion)). A value bound to padding or opacity, bound
to a plain `div`, or not bound to any element animates normally.

CSS `transition` is not affected, as in the DOM. `useReducedMotionConfig()`
(`createReducedMotionConfig()` in Solid, returning an accessor) reports whether
the nearest `MotionConfig` is reduced right now, for animation you drive
yourself.

### Layout animations

`layout` on a `motion.div` makes the box glide to its new position and size when
layout changes them, instead of jumping: a sibling pushed down by a growing
accordion, a list that reorders, a card that grows. `layoutId` shares a glide
between elements.

```tsx
import { LayoutGroup, motion } from '@ghia/react'

function Tabs({ tabs, active, onSelect }) {
  return (
    <LayoutGroup id="tabs">
      <div style={{ display: 'flex' }}>
        {tabs.map((tab) => (
          <div key={tab} onClick={() => onSelect(tab)} style={{ width: 100, height: 28 }}>
            {tab === active && (
              <motion.div
                layoutId="highlight"
                transition={{ type: 'spring', duration: 0.4 }}
                style={{ width: 100, height: 28, bg: '#3b82f6' }}
              />
            )}
          </div>
        ))}
      </div>
    </LayoutGroup>
  )
}

<div style={{ display: 'flex', flexDirection: 'column' }}>
  {order.map((item) => (
    <motion.div key={item} layout />   // glides when `order` changes
  ))}
</div>
```

`@ghia/solid` takes the same props.

- **`layout`** is `true`, `"position"`, `"size"` or `false`. `true` animates
  the position and the size, `"position"` only the corner (the size snaps) and
  `"size"` only the size (the corner snaps; a move alone glides nothing). Where
  the box would land, it starts from the box it was last drawn as, with the
  speed it had, and eases to the layout box. Hit testing and `getBoundingClientRect`
  follow what is drawn. A move glides when it is measured at a commit, that is,
  when the tree changed (a React render or a Solid update), as in Motion: a box
  that layout moves because an animation above it ticked, such as a region
  whose height springs, or because scroll anchoring adjusted, goes along with
  it and starts no glide. Scrolling is not read as a move either. The commit is
  measured at the first drawn frame after it, once its effects have run, and a
  glide starts where the box was seen on the screen: a `scrollTo` or
  `scrollTop` write in a layout effect, a passive effect or a Solid
  `createEffect` of the commit is in the measure (the start follows the box, not
  the content), and a `layoutId` handed from outside a scroller into it starts
  at the old box whatever the scroller's offset. A scroll written after that
  frame moves the glide with the content.
- **A size glide is a scale** of the box about its centre, as Motion's
  projection does it, so layout is not run again on a tick. The box's own
  `borderRadius` and `boxShadow` are corrected by the scale and keep the size
  asked for. A `layout` box inside it is shown at its own layout box and is not
  stretched; everything else inside it is stretched along with it, text included.
- **`layoutId`** hands the glide to the next element with the same id: an
  element that appears with an id some other element held starts from the box
  that one was last shown as, position and size. It implies `layout`;
  `layout={false}` turns both off. An element that unmounts is remembered for one frame, so the newcomer
  has to mount in the same commit or the next one.
- **`transition`** is `transition.layout` if set, else the `transition` of the
  component or of the nearest [`MotionConfig`](#motionconfig-and-reduced-motion),
  else a 0.45 s cubic-bezier tween. `transition.layout` does not affect
  `animate`, and the rest of `transition` does not need to apply to it:
  `transition={{ duration: 0.2, layout: { type: 'spring' } }}`. A layout
  transition cannot repeat.
- **`onLayoutAnimationStart`** and **`onLayoutAnimationComplete`** fire when a
  glide begins and when it reaches the layout position. A glide replaced by a
  newer one does not complete. Both are reported one frame after the glide
  starts or ends.
- **`LayoutGroup`** with an `id` prefixes the `layoutId` of every `motion.*`
  below it as `${id}-${layoutId}`, so two groups can reuse an id without
  sharing a glide. Nested groups join their ids with `-`: group `a` inside group
  `b` scopes `h` as `b-a-h`. A `LayoutGroup` without an `id` changes nothing.
- **`MotionConfig`** with `reducedMotion` that is reduced makes the box jump.

Differences from Motion for React:

- `"preserve-aspect"` is not supported, and a box that holds a `layoutId` does
  not crossfade with the one it replaces or mix their border radii: the newcomer
  is shown as the old box from the first frame, and the old one stays as it is
  ([deviations](./fork/deviations.md#motion)).
- A `boxShadow` of several shadows is corrected shadow by shadow, where Motion
  leaves a list uncorrected.
- The element that held a `layoutId` is not hidden when another takes the id.
  If both stay mounted the newcomer glides from the old one, and the old one
  stays where it is. Unmount it or set its `opacity` yourself, as in the tabs
  example above.
- Layout animations start automatically; `LayoutGroup` does not need to
  re-render siblings to notice a change.

### Reorder

`Reorder.Group` and `Reorder.Item` make a list the user reorders by dragging,
like Motion's `Reorder`. The group holds the order; the items follow the pointer
and glide into place with [`layout`](#layout-animations).

```tsx
import { useState } from 'react'
import { Reorder } from '@ghia/react'

function Tasks() {
  const [tasks, setTasks] = useState(['Write', 'Review', 'Ship'])
  return (
    <Reorder.Group axis="y" values={tasks} onReorder={setTasks}>
      {tasks.map((task) => (
        <Reorder.Item key={task} value={task} style={{ height: 32, bg: '#27272a' }}>
          <div>{task}</div>
        </Reorder.Item>
      ))}
    </Reorder.Group>
  )
}
```

`@ghia/solid` takes the same props; render the items with `<For>` inside the
group.

- **`Reorder.Group`** takes `values` (the current order), `onReorder(values)`
  and `axis` (`"y"` by default, or `"x"`). `as` sets the host element type
  (`"div"` by default). It lays its children out like any `div`, so give it
  `display: 'flex'` and a `flexDirection` that matches `axis`.
- **`Reorder.Item`** takes a `value` from the group's `values`, `as`, and the
  props of a `motion.div` (`transition`, `animate`, `style`, mouse handlers).
  Its `layout` is always on. Its own `onMouseDown`, `onMouseMove` and
  `onMouseUp` still run.
- While an item is held it follows the pointer along `axis`. When its centre
  passes a neighbour's centre, `onReorder` gets the new order. The group does
  not reorder by itself: pass the order back as `values`, and the other items
  glide to their slots. Skipping several neighbours at once proposes the final
  order once.
- On release the item glides from where it was to its slot with the item's
  layout transition (`transition.layout`, then `transition`, then the 0.45 s
  default). Under `reducedMotion` it jumps. The item is drawn above the others
  while it is held and until it arrives, whatever `zIndex` they have: it is
  drawn last, after the rest of the window.
- A drag follows the pointer after it leaves the item: the item calls
  [`setPointerCapture`](#pointer-capture) on `pointerdown`, and the drag ends on
  `pointerup`, `pointercancel` or `lostpointercapture`. On Windows and Linux,
  where `pointerdown` reaches JavaScript after native has moved on, a move that
  arrives before the handler runs is not captured. A release outside the window is not seen; the next
  move with no button down ends the drag.

Differences from Motion for React:

- Item slots are read from the layout when the press happens, so a drag that
  starts while the items are still gliding from an earlier reorder is judged
  from where they are drawn, not where they will settle. After the order
  changes during a drag, the slots are read again at a move once the boxes
  hold still, so a reorder or an item added or removed mid-drag does not end
  the drag. Removing the held item ends it without calling `onReorder`.
- `dragListener`, `dragControls` and `Reorder.Item`'s `drag` props are not
  supported.

### Capture exact frames

The [automation API](#automation) can freeze the native motion clock and render
specific timestamps. This avoids timer sleeps and gives CI the same frames on
every run.

```tsx
import { connectTest } from '@ghia/react/automation'
import { createTestRoot } from '@ghia/react/testing'
import { ChatApp } from './chat'

const { render, renderer } = createTestRoot()
render(<ChatApp />)
const app = await connectTest(renderer)

const startedAt = await app.clock.pause()
await app.getByTestId('sidebar-collapse').click()

await app.captureFrames('review/sidebar', [
  startedAt,
  startedAt + 50,
  startedAt + 100,
  startedAt + 150,
  startedAt + 200,
])

await app.clock.resume()
```

## Scrolling

A container with `overflow: "scroll"` or `"auto"` is natively scrollable. GPUI handles scroll physics, clipping, and offset persistence. The two values differ only when scrollbars take layout space (see [Scrollbars](#scrollbars)): `"scroll"` always reserves the bar and `"auto"` only once there is something to scroll. `"hidden"` clips and is a scroll container that only code scrolls: `scrollTop`, `scrollTo` and `scrollIntoView` move it, the wheel and the keys do not, as in a browser. `"clip"` only clips and is no scroll container, and `"visible"` (the default) does neither. `overflowX` and `overflowY` set one axis. As in CSS, `"visible"` beside `"hidden"`, `"scroll"` or `"auto"` computes to `"auto"`, so both axes clip; beside `"clip"` it stays visible, and only the clipping axis is cut (the clip is then not rounded by `borderRadius`).

Overflow follows CSS. It never changes `display` or wraps the children: a scroller lays out exactly as it would without `overflow`. A child wider than the scroller overflows it and can be scrolled to. A scroller can scroll as far as its descendants' boxes, and its own padding and border, reach, measured from where the padding box starts. This is CSS scrollable overflow: a descendant counts down to one that clips itself (`overflow` other than `visible`), whose box counts but whose own overflow does not. An absolute descendant counts only when the scroller is its containing block, so give the scroller a `position` for that. `position: fixed` boxes and anchored or deferred layers (popovers, tooltips) never count. Content that fits never scrolls, and neither does an empty scroller.

Plain scroll containers still build every child. Use `<virtual-list>` below when the collection can grow large.

### The wheel

The wheel goes to the innermost scroller under the pointer that can still scroll in the direction of the delta. One wheel event scrolls one scroller: the first one, innermost out, that can use any of it takes the whole event on both axes, and what it cannot use is dropped, not passed to the scroller around it in the same event. A scroller at its limit takes nothing, so the event goes to the next one up. That is how a list inside a page lets you carry on scrolling the page: the next gesture (a new trackpad gesture, a mouse wheel after half a second or a pointer move) finds the list at its end and scrolls the page. Nested scrollers work. `<virtual-list>` takes part like any scroller, along the vertical axis only: an event it can scroll vertically is its own, horizontal delta included, and a scroller inside one of its rows is served first.

`overscrollBehavior` (and `overscrollBehaviorX` / `Y`) decides what happens to the delta a scroller cannot use. `"auto"`, the default, lets the next gesture reach the scroller around it. `"contain"` and `"none"` keep it, so the page behind does not move.

A trackpad gesture stays on the scroller that took its first delta, momentum included, so a fling does not jump to the parent when the inner list runs out. A mouse wheel does the same until it pauses for half a second or the pointer moves. `onWheel` listeners on every element under the pointer still run, whichever scroller moved.

`wheel` is one DOM event per wheel input, aimed at the element under the pointer and run along its path: `onWheelCapture` from the outermost ancestor down, then `onWheel` from the target up, and `stopPropagation()` works. Pointer capture does not redirect it, as in a browser; a pointer lock does. It runs before any scroller takes the delta, so `scrollTop` read in a handler is the position before this input. Calling `preventDefault()` in either phase cancels the scroll that input would cause, in every scroller and text input. Two deviations from the DOM ([deviations](./fork/deviations.md#events-and-input), [other platforms](./fork/deviations.md#other-platforms)):

- It cancels that input only. A browser that sees the first wheel of a gesture cancelled cancels the whole gesture; here the next input scrolls unless its own handler cancels it, so a handler that wants a gesture cancelled calls `preventDefault()` on each input.
- It needs the handler to run before the scroll, which only holds on macOS and in the test renderer. On Windows and Linux the event reaches JavaScript through a queue after native scrolled, so `preventDefault()` has no effect there.

`scroll` does not follow the wheel's path: it stays on the scroller that moved and does not bubble, like the DOM's element `scroll`.

Hover under a pointer that does not move updates after the scroll ends, as in Chrome: `:hover`, the `hover` style and the boundary events (`pointerover`, `pointerenter`, `mouseover`, `mouseenter` and their leave and out twins) stay on the element the pointer last moved onto while a wheel runs, and follow to what is under it 500 ms after the last tick of a mouse wheel, 100 ms after a trackpad lift (momentum that follows runs the 500 ms again), at the next frame after code scrolls an element (`scrollTop = n`, `scrollTo`, `scrollBy`, `scrollIntoView`, `scrollToItem` of a virtual list, a key, a scrollbar; a smooth scroll when it ends), or after a change to the page (a commit, a restyle, a resize, or a layout animation: a transition or animation of a property that moves a box or a line of text, a `layout` glide) when no wheel is in flight (a change while a wheel runs is part of the scroll and follows at its end), whichever comes first. A transition of a color, an opacity, a shadow, a filter or a transform moves nothing under the pointer, so it does not make the hover follow. A pointer that moves follows at once. See [scroll.md](./fork/scroll.md#the-hover-under-a-still-pointer).

```tsx
<div style={{ height: 300, overflow: 'auto' }}>
  <div style={{ height: 120, overflow: 'auto', overscrollBehavior: 'contain' }}>
    {/* scrolls itself, and never scrolls the outer list from its ends */}
  </div>
  {items}
</div>
```

```tsx
function ScrollableList() {
  return (
    <div style={{ height: 300, overflow: 'auto' }}>
      {items.map((item, i) => (
        <div key={i} style={{ height: 60, padding: 12 }}>
          {item.name}
        </div>
      ))}
    </div>
  )
}
```

`overflow: "scroll"` scrolls both axes at once from a single diagonal gesture, like a browser. A flex column stretches its children to the cross axis, so a two-axis container needs its rows to state a width. Without one there is nothing to pan on **X**:

```tsx
<div style={{ width: 260, height: 220, overflow: 'scroll', display: 'flex', flexDirection: 'column' }}>
  {rows.map((row) => (
    <div key={row.id} style={{ display: 'flex', width: 810, flexShrink: 0 }}>
      {row.cells}
    </div>
  ))}
</div>
```

Flex items shrink as in CSS, so a row of items in a flex scroller needs `flexShrink: 0` or a definite width to overflow.

### Events

`onWheel` is the DOM `wheel`: every tick over the element or a descendant, before any scroller applies it, with `deltaX`, `deltaY`, `deltaMode`, `clientX`, `clientY`, `offsetX`, `offsetY`, `buttons` and `modifiers`. `deltaY` is positive for down, and `deltaMode` is always `0`: a mouse wheel's lines are converted to pixels at 20 px a line. `touchPhase` and `precise` say how the tick arrived.

`onScroll` is the DOM `scroll` (so is `element.addEventListener('scroll', ...)`, see [Listeners and DOM members](#listeners-and-dom-members-on-an-element)): it fires whenever the scroll offset changes, whatever moved it: the wheel, a scrollbar drag, the keyboard, `scrollTo`, `scrollIntoView`, a smooth animation, or content that shrank under the offset. The payload is `{ scrollTop, scrollLeft }` of the target, and it does not bubble. The position at the first paint is not reported, only movement after it. The event runs before the frame that paints the new offset, and what its handler changes (a signal, state, a mutation) is in that frame, so a list that renders the rows of the offset it is scrolled to has them in the first frame that shows the offset, as in a browser, where `scroll` runs in the rendering steps before the frame. A write (`scrollTo`, `scrollTop = n`) is reported by the next frame; an offset that layout moved (anchoring, a clamp) by the frame after the one that painted it. It does not fire for `<virtual-list>`; use `onVisibleRange`. A capture-phase listener hears the `scroll` of every scroller below it, as in the DOM: `window.addEventListener('scroll', f, true)`, `document.addEventListener('scroll', f, true)` or an ancestor's `onScrollCapture` is called with the scroller as `target` (`eventPhase` 1), though `scroll` does not bubble. A scroller reports its offset when it has a `scroll` listener, or an ancestor has a capture-phase one, or `window` or `document` has a capture listener (then every scroller of the window does), and not otherwise: a capture listener on one element makes only the scrollers below it report, and a bubble listener (`onScroll`) of an ancestor makes none. The first paint after a listener is added is a baseline, as for a listener of the scroller itself. A scroller that is removed, or that nothing hears any more, before its event is sent in the frame is not reported; one moved in that frame is heard by its new ancestors.

### Keyboard

Scrolling keys are a default action, like Tab: they run after every `onKeyDown` handler and do nothing if one called `event.preventDefault()`. The arrow keys scroll 40 px, PageUp, PageDown and Space (Shift+Space goes back) 90% of the client size, and Home and End go to the ends. They scroll the innermost scrollable ancestor of the focused element that can move that way, then the one around it. With nothing focused they scroll the scroller under the pointer. Ctrl, Alt and Cmd turn them off.

A focused `<input>` or `<textarea>` keeps its keys, and Space on a focused element with `onClick` activates it instead of scrolling. A handler that wants an arrow key for itself, like a listbox moving a highlight, must call `preventDefault()`, as in the DOM.

### Document scrolling

The document scrolls through `<html>`, as in a browser, so a page needs no scroller of its own. `<html>` and `<body>` are as big as the window, so an app that sizes its top element to them (`height: 100%`, `h-screen`) never scrolls, and content taller than the window overflows `<body>` and scrolls the viewport, with a bar, the wheel, the keys and `scrollIntoView`. `position: fixed` boxes stay where they are. `document.scrollingElement` is `<html>`. A wheel tick over a page like that is as cheap as one over a `div` scroller: the page is drawn by moving what it recorded and building only what comes into view (a page with a gradient or image on `<html>` or `<body>` is the exception and is drawn whole, and so is one with a `position: fixed` box). The box of `<html>` is the window and does not move with the scroll (see [deviations](fork/deviations.md#events-and-input)). 

`window.scrollTo`, `scroll` and `scrollBy` move `<html>`, with `(x, y)` or `{ left, top, behavior }`, as `element.scrollTo` and `scrollBy` do, and `window.scrollX`, `scrollY`, `pageXOffset` and `pageYOffset` read `document.scrollingElement`'s `scrollLeft` and `scrollTop`, after a wheel, a key, a bar or code scrolled it (like `scrollTop`, a read lays out what is pending). Each window's own `window` object does the same for its own document. A viewport scroll fires one `scroll` at `document` (`target` is the document, `bubbles` is true), which its window hears next, and `window.onscroll` and `document.onscroll` are handlers of that (a function sets one, anything else, `null` included, removes it; `this` is the object the property is on); a listener on `<html>` itself does not hear the viewport's scroll, as in Chrome. Native reports `<html>`'s offset only while `window` or `document` has a `scroll` listener, and every scroller's while one of them has a capture listener (see Events under Scrolling). `document.body.onscroll` is `window.onscroll`, as in HTML: the same holds for the other window handler properties on `<body>` (and `<frameset>`), which get and set the window's (`this` is the window) and read `null` while there is none; they are no property of any other element, and the body of a parsed document (`DOMParser`) has no window to reflect. There is no `scrollend`.

A traversal restores the scroll of the document, as in Chrome ([`history.scrollRestoration`](#location-history-and-storage)): each session history entry keeps where `<html>` was scrolled to when the document left it by `pushState`, a traversal or a fragment navigation, and `back()`, `forward()` and `go()` put it back when the entry is `auto`, in the first frame after `popstate` (and `hashchange`) was heard, so the content the handlers of `popstate` render is there to scroll, and a position the content no longer reaches is clamped as `scrollTo` clamps it. `replaceState` keeps the entry's position. Saving a position reads `<html>`'s offset once and draws nothing, so `pushState` does not cost a layout.

`overflow` of `<html>` and `<body>` is propagated as CSS says: the viewport takes the overflow of `<html>`, or the one of `<body>` when `<html>`'s is `visible`, with `visible` becoming `auto` and `clip` becoming `hidden`, and the element it came from is then `visible`. So `body { overflow: hidden }` stops the user scrolling the page (no wheel, no keys, no bar) and `scrollTo` still moves it, and `html { overflow: hidden }` does the same and leaves the body's own overflow to the body. `getComputedStyle` answers with what was declared.

The `background` of `<html>` is the canvas behind the whole window. When it paints nothing (as it is, a transition of it that has not ended included), the canvas is `<body>`'s background (colour, gradient and image, with its `:hover`) and `<body>` paints none; when it paints something, the two paint their own. A colour fills the window wherever the page is scrolled to, and a gradient or an image is positioned against the window as it is at the top of the page and scrolls with the page, repeating as `background-repeat` says. `background-attachment` is not supported, so nothing stays fixed.

### Reading and moving a scroller

A host ref has the DOM's scroll members. Reads come from the last layout.

```tsx
function ProgrammaticScroll() {
  const list = useRef<PublicInstance>(null)
  const lastItem = useRef<PublicInstance>(null)

  return (
    <>
      <div ref={list} style={{ height: 200, overflow: 'auto' }}>
        {items.map((item, i) => (
          <div key={i} ref={i === items.length - 1 ? lastItem : undefined}>
            {item}
          </div>
        ))}
      </div>
      <div onClick={() => lastItem.current?.scrollIntoView({ block: 'end', behavior: 'smooth' })}>
        Jump to last
      </div>
      <div onClick={() => list.current?.scrollTo({ top: 0 })}>Back to top</div>
    </>
  )
}
```

| Member | |
|---|---|
| `scrollTop`, `scrollLeft` | Read, or set for an instant `scrollTo`. A position is a whole device pixel, as in Chrome: a write is rounded half up to one before it is clamped, and a read is the one the scroller sits at, so `scrollTop = 10.5` reads 11 at scale 1, `10.3` reads 10.5 at scale 2, and a wheel or trackpad offset between two reads rounded the same way. `scrollBy` adds to the position as it reads, so `scrollBy(0, 0.5)` three times is 1, 2, 3 at scale 1. Clamped to the scrollable range, which ends where Chrome's does: the extent (with the padding after the content) and the client size, each rounded half up to a device pixel, apart from where the box sits. At scale 1 the farthest offset is `scrollHeight - clientHeight`; at scale 2 it can be half a pixel more, and `scrollTo(0, scrollHeight - clientHeight)` stops short of it, as in Chrome. A write lays nothing out when the layout is current, and after a style or content change in the same task a write to the start, or to where the scroller is, lays nothing out either (a `<virtual-list>` never does): the layout that comes next, the frame's or a read's, clamps it to the new extent. The first write of a scroller to another position lays out the change once, as a browser does, because scroll anchoring has to compensate before the write. After a content change, `scrollTop = 1e6` then a read of `scrollTop` is the new largest offset. A read (`scrollTop`, `scrollHeight`, ...) lays out only what is pending, and nothing when the window is clean. What is pending is nothing after a style change of only `opacity`, `boxShadow`, `color`, `backgroundColor`, the border, outline, text decoration, scrollbar or selection colours (no box moves, as in Chrome, so a bounds read lays out nothing either), and a write that leaves the scroller where it is does nothing more: no frame, no `onScroll`, and it ends a smooth scroll in flight, as in Chrome. |
| `scrollWidth`, `scrollHeight` | The content's extent, never less than the client size. A whole number: the extent as layout measured it, rounded half up, as Chrome does. |
| `clientWidth`, `clientHeight` | The padding box less the scrollbar. Overlay scrollbars take nothing from it; classic ones (see [Scrollbars](#scrollbars)) take 15 px, or 11 with `scrollbarWidth: "thin"`. A whole number: the size as layout measured it, rounded half up, as Chrome does, so a box 33.328125 px wide has a `clientWidth` of 33. A table with `border-collapse: collapse` is the exception, as in Chrome: its borders are the outer halves of its cells' borders, which `clientLeft` and `clientTop` report (rounded half up) but which `clientWidth` and `clientHeight` do not take off, so they are the whole border box. Its cells' client size leaves their own halves. |
| `scrollTo({ top, left, behavior })`, `scrollTo(x, y)` | An axis you leave out stays where it is. A value that is not a finite number is 0, as in Chrome: `NaN`, `Infinity` and `-Infinity` (and `undefined` or a non-numeric string to a `scrollTop` or `scrollLeft` write) scroll that axis to the start. |
| `scrollBy({ top, left, behavior })`, `scrollBy(dx, dy)` | Relative to the current position. A non-finite amount moves 0. |
| `scrollIntoView({ block, inline, behavior })` | `block` defaults to `"start"` and `inline` to `"nearest"`; each takes `"start"`, `"center"`, `"end"` or `"nearest"`. `scrollIntoView(false)` aligns the end. |

`scrollIntoView` works for a descendant at any depth and scrolls every scrollable ancestor, outermost last, as the DOM does. It aligns by the element's laid-out box, not by its index among its siblings. Inside a `<virtual-list>` it scrolls to the row that holds the element and aligns that row.

`behavior` is `"instant"`, `"smooth"` or `"auto"`. With `"auto"`, or nothing, a scroller follows its `scrollBehavior` style. `scrollBehavior: "smooth"` makes `scrollTo` and `scrollIntoView` animate over about 300 to 450 ms (longer for longer distances), firing `onScroll` each frame. A wheel tick, another `scrollTo` or a drag ends the animation. An explicit `behavior` always wins. An element under `display: none` has no box to scroll, so `scrollTo` does nothing on it, whatever the behavior, and its `scrollTop` reads 0, as in the DOM.

The same calls exist on the renderer for code that holds an id. They speak the DOM's scroll positions, the same numbers as `element.scrollLeft` and `scrollTop` and the `onScroll` event (zero or more, a larger `top` is further down), on the test renderer, the live renderer and the automation protocol alike:

```tsx
renderer.scrollTo(elementId, left, top, behavior?)         // scroll to a position; an axis passed as undefined stays
renderer.scrollToItem(elementId, index)                    // a virtual list's row
renderer.scrollIntoView(elementId, block?, inline?, behavior?)
renderer.getScrollOffset(elementId)                        // [scrollLeft, scrollTop], or null
renderer.getScrollMetrics(elementId)                       // [scrollLeft, scrollTop, scrollWidth, scrollHeight, clientWidth, clientHeight]
```

### Keeping the view in place: `overflowAnchor`

A scroller that is scrolled away from its start keeps what it shows where it is when the layout moves it, as in Chrome (CSS scroll anchoring). Insert a row above the first one in view, grow or shrink one, or remove one, and the offset moves by the same distance, so the rows on screen do not jump. A list that loads older pages above the reader needs nothing else.

The scroller picks an **anchor**: the first box of its content, in layout order, that is fully in view, or the first partly in view. When a layout moves the anchor, the offset moves by the same whole pixels, clamped to the range, and a `scroll` event follows in the next frame, like a clamp. Reading `scrollTop` or a bounds right after the change sees the new offset. Nothing is anchored at offset 0, so a row prepended to a list at its start shows.

`overflowAnchor: 'none'` keeps a box and everything in it from being the anchor (the next box in view takes over), and on the scroller turns its anchoring off. It is not inherited, so set it on each box that opts out. Fixed boxes, sticky boxes with an inset, and absolute boxes placed by something outside the scroller are never the anchor either.

A change the page makes to the anchor itself is its own move and is not compensated: the `top`, `margin`, `padding`, `width`, `height`, `min-`/`max-` size, `position` or `containIntrinsicSize` of the anchor or of any box between it and the scroller, whenever the anchor ends up somewhere else because of it. An explicit scroll (a wheel, a scrollbar, `scrollTop`, `scrollTo`) drops the anchor, and the next one is picked from the layout as it was before the frame's changes, so content that arrives in the frame of a scroll is still compensated. The same goes for an anchor that is removed, hidden, or turned `overflowAnchor: 'none'`: the box after it takes over.

Where Ghia differs from Chrome (a nested scroller is anchored as one box, there are no priority candidates, and the events and a relative anchor's `top` differ in corner cases): [deviations](./fork/deviations.md#scroll). `<virtual-list>` has its own row-based anchoring (below). `fixtures/scroll-anchoring-oracle.*` pins the rest against headless Chrome.

### Sticky positioning

`position: "sticky"` with `top`, `right`, `bottom` and `left` works as in CSS. The element lays out like a relative one and its insets do not move its siblings. Then it is moved to stay inside the scrollport of its nearest scroll container less that container's padding on every side (the window, if none scrolls around it), that far from the edges its insets name, and never out of its parent's content box. A header sticks at the top of the scroller while its section is in view, and the next section's header pushes it out as the section ends. A sticky element also sticks sideways with `left` or `right`.

```tsx
<div style={{ height: 300, overflow: 'auto' }}>
  {sections.map((section) => (
    <div key={section.id}>
      <div style={{ position: 'sticky', top: 0, height: 28, backgroundColor: '#222' }}>
        {section.title}
      </div>
      {section.rows}
    </div>
  ))}
</div>
```

Its insets are pixels, or percentages of that scrollport less its padding. `hidden` and `scroll` containers hold sticky elements the same way, and the geometry (`getElementBounds`, hit testing, `onLayout`) is the stuck position. A wheel over a scroller whose sticky headers are its children is a translate too: the header the content leaves at the top of the scroller is built where it is stuck, and the ones clear of it move with the content (`getPatchCounters().scrollPatch.runsRebuilt`).

### Panes that must move together

A native scroll container cannot drive a **frozen header**. GPUI moves the
container on the wheel frame, and the JavaScript callback that would move the
header arrives a frame later, so the header tears away during a fast pan.

When two panes must stay locked to the pixel, own the offset in React: put one
`onWheel` listener on a non-scrolling parent, keep `scrollX` and `scrollY` in
state, and translate each pane's content with an absolutely positioned wrapper.
Zed does the same; the editor owns its scroll position and paints the gutter and
the text from it.

```tsx
function Pane({ offsetX, children }: { offsetX: number; children: React.ReactNode }) {
  return (
    <div style={{ flexGrow: 1, minWidth: 0, overflow: 'hidden', position: 'relative' }}>
      {/* An empty positioned box still takes hits, so opt it out. */}
      <div style={{ position: 'absolute', left: -offsetX, top: 0, pointerEvents: 'none' }}>
        {children}
      </div>
    </div>
  )
}
```

Keep the moving subtree in a `memo` component whose props do not change during a
pan. The wheel then costs a handful of style mutations, not one per row. The
[timeline example](../examples/timeline.tsx) does this for a ruler, a track
column, and a clip grid.

## Virtual lists

Use `<virtual-list>` for **long, variable-height collections** such as message lists. React and Rust retain every row, but GPUI only builds, lays out, and paints rows near the viewport.

```tsx
function MessageList({ messages }: { messages: Message[] }) {
  return (
    <virtual-list
      alignment="bottom"
      followTail
      estimatedItemHeight={180}
      style={{ flexGrow: 1, minHeight: 0 }}
    >
      {messages.map((message) => (
        <Message key={message.id} message={message} />
      ))}
    </virtual-list>
  )
}
```

The list needs a **bounded height** or bounded flex space. Its direct children are rows and can contain any Ghia host or custom element.

The list paints its own box style like a `<div>`: `backgroundColor`, borders, `borderRadius`, `boxShadow`, `opacity`, `filter`, `mask` and `clipPath` apply to it and its rows, and a `borderRadius` or `clipPath` cuts what the pointer can hit.

| Prop | Default | Purpose |
|---|---:|---|
| `alignment` | `"top"` | Use `"bottom"` for chat-style initial positioning |
| `followTail` | `false` | Follow appended rows until the user scrolls away |
| `overdraw` | `512` | Extra pixels built outside the viewport |
| `estimatedItemHeight` | none | Height hint for unmeasured rows. **Required** with `itemCount` |

### How virtualization works

**React reconciliation stays normal.** The complete keyed child list crosses the mutation protocol and remains in Rust's retained tree. Ghia defers only the expensive GPUI element construction, layout, and paint work.

```text
React Fiber + Rust RetainedTree    all row IDs, props, text, and events
                 │
                 ▼
          GPUI ListState          row count and measured height cache
                 │
                 ▼ visible indexes plus overdraw
          cx.processor            re-enters GpuixView after root render
                 │
                 ▼
          fresh BuildCtx          builds only the requested React subtree
                 │
                 ▼
       GPUI layout and paint      visible rows only
```

### Row heights

**Rows do not need equal heights, and you do not need to know them.** GPUI measures a row when it enters the viewport. `estimatedItemHeight` is a **hint for rows nothing has measured yet**, not a size contract.

```text
index:     0        1        2        3        4        5        6        7
       ┌────────┬────────┬────────┬────────┬────────┬────────┬────────┬────────┐
       │  hint  │  hint  │measured│measured│measured│  hint  │  hint  │  hint  │
       │  220px │  220px │  184px │  512px │   96px │  220px │  220px │  220px │
       └────────┴────────┴────────┴────────┴────────┴────────┴────────┴────────┘
           ▲                          ▲                          ▲
           │                          │                          │
     estimate only         real, variable heights          estimate only
                          (viewport plus overdraw)
```

The sum of that height cache is the scroll length, so a rough estimate only affects **scrollbar accuracy** before a row is visited. The measured height replaces the estimate automatically, and the scrollbar converges as you scroll.

When a retained descendant changes, Ghia marks its direct row for remeasurement, so a streaming row grows correctly. Appending, removing, or reordering keyed rows keeps measurements for rows whose IDs did not change.

With `itemCount`, lowering the count keeps every measurement and the scroll position and costs as much as the rows it drops, however long the list is. Raising it makes a new height cache: rows measured so far are measured again as they come into view, and the scroll position stays. (Changing `alignment`, `followTail`, `overdraw` or `estimatedItemHeight` does the same.)

`estimatedItemHeight` is optional in children mode, where every row exists and can be measured. It is **required** with `itemCount`, because React never mounts the rows outside the window and native has no element to measure. Those indexes render as an empty box of the estimated height until React mounts the real row.

### Row boundaries

Each **direct host child** is one virtual row. Give every row a stable React key and one host root:

```tsx
<virtual-list style={{ height: 500 }}>
  {messages.map((message) => (
    <div key={message.id} style={{ paddingBottom: 24 }}>
      <Message message={message} />
    </div>
  ))}
</virtual-list>
```

A row can contain nested `<div>`, `<span>`, strings, `<markdown>`, `<code-block>`, `<diff>`, `<input>`, and `<textarea>` elements. Focusable rows stay active when they move offscreen, so keyboard input and native editor state are preserved. A scroller inside a row takes the wheel first. When it is at its limit the list takes the event, and when the list is at its limit the scrollers around it do (see [Scrolling](#scrolling)).

A row can be `display: "contents"`. It has no box, so its `height`, `padding`, `margin`, `border` and `backgroundColor` do nothing, and the list measures it as its children stacked as a block: children 30 and 25 px tall make a 55 px row, and a row with no children (or only `display: "none"` ones) is 0 px. A browser has no such list, so this is the list's own definition. Its text style, `inert`, `pointerEvents` and `visibility` pass down to the children, and its own listeners hear them (see [Layout like CSS](#layout-like-css)). It can be keyed, reordered and switched to or from a block like any row, and Tab walks its children, never the row.

### Chat tail behavior

Combine `alignment="bottom"` and `followTail` for a chat thread:

```tsx
<virtual-list
  alignment="bottom"
  followTail
  estimatedItemHeight={220}
  style={{ flexGrow: 1, minHeight: 0 }}
>
  {turns.map((turn) => (
    <ChatTurn key={turn.id} turn={turn} />
  ))}
</virtual-list>
```

The list follows new rows while the user is at the bottom. Scrolling upward pauses tail following. Returning to the bottom enables it again. A streaming final row is remeasured as its content grows.

### Scroll anchoring

The list is anchored on a **row index**, not on a pixel offset. In children mode React reconciles by key, so that index still lands on the same row after a prepend: the rows already on screen stay exactly where they are. A browser does the same, and calls it scroll anchoring.

One exception, also copied from the browser: a top-aligned list that is scrolled to the **very top** stays at the top, so a prepended row is visible.

```text
scrolled down                          pinned to the top
┌──────────────────┐                   ┌──────────────────┐
│ new row  (above) │  ◄── inserted     │ new row          │  ◄── inserted, visible
├──────────────────┤                   ├──────────────────┤
│ ░░ viewport ░░░░ │  stays put        │ ░░ viewport ░░░░ │  follows the insert
│ ░░░░░░░░░░░░░░░░ │                   │ ░░░░░░░░░░░░░░░░ │
└──────────────────┘                   └──────────────────┘
```

That is what a todo list or a feed wants: `setItems((current) => [fresh, ...current])` puts the new row on screen. A history pane that loads older pages while the user reads should use `alignment="bottom"` instead, so a page load never moves the text.

**With `itemCount`, the app owns the correction.** There is no key to reconcile against, so the index is all there is. Prepending shifts every row down one slot, and the anchor keeps pointing at the old number, so the content slides by exactly the number of rows you inserted. Move `windowStart` by the same amount:

```tsx
const prepend = (fresh: Row) => {
  setRows((current) => [fresh, ...current])
  // The anchor is an index. One new row above the window means every existing
  // row moved down one, so the window has to move with it.
  setWindowStart((start) => (start === 0 ? 0 : start + 1))
}
```

Leave `windowStart` at `0` alone; the list is pinned to the top there and the new row should be visible.

### Programmatic scrolling

Use a ref to call the same renderer scroll methods as a plain scroll container:

```tsx
function Results({ rows }: { rows: Result[] }) {
  const renderer = useGpuixRequired()
  const listRef = useRef<{ nativeId: number } | null>(null)

  const reveal = (index: number) => {
    if (listRef.current) {
      renderer.scrollToItem?.(listRef.current.nativeId, index)
    }
  }

  return (
    <>
      <virtual-list ref={listRef} style={{ height: 400 }}>
        {rows.map((row) => (
          <ResultRow key={row.id} row={row} />
        ))}
      </virtual-list>
      <div onClick={() => reveal(rows.length - 1)}>Reveal latest</div>
    </>
  )
}
```

`scrollTo`, `scrollToItem`, and `getScrollOffset` all support virtual lists. A list's
`scrollTop` is its pixel offset into the content, from estimated row heights while
rows are unmeasured; `getListScrollTop` below is exact. A write to it is scroll-only, as on a
`div`: the list clamps it from its last layout and the next frame builds the rows at the new offset. Its largest
offset is the rule of a `div`'s, and `scrollHeight` and `clientHeight` are the rows with their padding and the
list as laid out. Rows are measured in 1/64 of a device pixel and stacked from the list's own position, as the
divs of a scroller are (a row of `20.3px` is `20.296875` tall and the next starts there), and the list scrolls to a
device pixel as Chrome does. The list records its box like any element, so `getBoundingClientRect`, `onLayout`,
`ResizeObserver` and `IntersectionObserver` (as a target, as a root, and clipping its rows) read it. A list's client
box is its padding box, as a div's is: its rows start inside the `border` and the `padding`, are clipped and hit inside
the border, and `clientWidth`, `clientHeight`, `scrollHeight` and the largest `scrollTop` are those of the padding box.
A row that shows only in the top padding of a scrolled list is built and counted by `visibleRange`.
`onVisibleRange` fires when the visible range (`startIndex` to an exclusive `endIndex`) differs from the one the list last reported, not on every scroll event: a scroll that stays within the same rows reports nothing. The first scroll reports its range. It fires for a write to the scroll position as it does for a wheel, with the range a wheel to the same position reports: `scrollTo`, `scrollTop = n` and `scrollBy`, so a window of rows moved from it follows an app's key handler that writes the position. A user dragging the list's scrollbar thumb or clicking its track reports the same way, as the DOM fires `scroll` for it. A write or a drag that leaves the list where it is reports nothing. A bottom-aligned list resting at its end reports the last rows. `scrollToItem` reports the rows the list shows after it: it is applied on the next render and reported by the paint of that frame, when the layout has held the position to what the list can scroll to, so `scrollToItem(last)` (or any row in the last viewport, or a row past the end) reports the last viewport's worth of rows and a row that shows at the top reports the rows below it. That is the range a wheel to the position it ended at reports, and the rows painted, for estimated rows too. As every event does, it reaches the handler after the call that scrolled.
`fixtures/virtual-list-oracle.*` pins the rest against headless Chrome.

On a virtual list, `scrollToItem` takes an optional **pixel offset** and the
list reports its logical anchor:

```tsx
renderer.scrollToItem(listId, index, offsetInItem)  // offset in px, may be negative
renderer.getListScrollTop(listId)  // [itemIndex, offsetInItemPx, viewportHeightPx] or null
```

A **negative offset anchors the viewport top above the row**, and the next
layout resolves it against real measured heights. That is the tool for
infinite-scroll history: while the reader waits in a loading row, read
`getListScrollTop`, commit the fetched page, then re-anchor on the message
that was under the loading row with a negative offset. The message stays at
the same pixel while the new rows are measured above it —
`examples/infinite-chat.tsx` is the worked example.

An `itemIndex` equal to the item count is gpui's **at-end sentinel**: a
bottom-aligned list resting at its very end. A reader waiting at a trailing
loading row usually sits there, and the viewport height in the same tuple is
what converts that into a position relative to the trailing rows
(`EDGE_HEIGHT - viewportHeight` in the example).

Virtual-list `scrollToItem` calls are applied on the **next render, after
that frame's child splice**, so an index computed against a just-committed
child list is never shifted twice.

### Performance model

| Work | Plain scroll container | `<virtual-list>` children | `<virtual-list>` + `itemCount` |
|---|---|---|---|
| React Fiber nodes | All rows | All rows | Visible window |
| Rust retained nodes | All rows | All rows | Visible window |
| GPUI row construction | All rows | Visible rows plus overdraw | Visible rows plus overdraw |
| Layout and paint | All rows | Visible rows plus overdraw | Visible rows plus overdraw |
| Height metadata | None | One lightweight entry per row | One lightweight entry per logical row |

The children form still creates every React child, so a 10,000-row `turns.map` is slow to mount. Pass `itemCount` and `windowStart` and render only that slice to mount a window too. Collections with millions of rows still need application-level paging or a data-owning native element.

React releases temporary child-placement lists after a subtree mounts. A
5,000-turn chat retained 45.6 MiB of JS heap instead of 47.7 MiB; windowed
lists avoid those host nodes altogether.

Native host elements keep their event and custom-prop maps only when needed.
On a 75,000-element chat, the retained Rust tree used 33.6 MB instead of
44.5 MB. This changes memory use, not the event or prop API.

### Keep scroll fast

A wheel event notifies the window view. GPUI then rebuilds the **visible**
rows and Taffy lays them out again. Draw time is the cost of those rows, not
the length of the list.

Put a long list on `<virtual-list>`. Keep `overdraw` near one extra
viewport. Put fat content in one native node (`<markdown>`, `<code-block>`, `<diff>`),
not a tree of React spans.

The host `<virtual-list>` still retains every React child. Pass `itemCount`,
`estimatedItemHeight` and `windowStart`, then render only that window, so mount
does not create every row. Native ignores `itemCount` when the estimate is
missing, so a jump cannot collapse unmounted rows to height 0.

There is **no `VirtualList` wrapper component**. The window is app state:
only the app knows when it must widen, for example when a filter grows
`itemCount` without any scroll. Keep `start` in `useState`, move it from
`onVisibleRange` (it fires when the visible range changes), and slice around it.

```tsx
const WINDOW = 40

const Transcript = memo(function Transcript({ turns }: { turns: Turn[] }) {
  const [start, setStart] = useState(0)
  const end = Math.min(turns.length, start + WINDOW)
  return (
    <virtual-list
      itemCount={turns.length}
      windowStart={start}
      estimatedItemHeight={220}
      style={{ flexGrow: 1, minHeight: 0 }}
      onVisibleRange={(event) =>
        setStart(Math.max(0, Math.floor(event.startIndex ?? 0) - WINDOW / 4))
      }
    >
      {turns.slice(start, end).map((turn) => (
        <ChatTurn key={turn.id} turn={turn} />
      ))}
    </virtual-list>
  )
})

function ChatApp() {
  const [collapsed, setCollapsed] = useState(false)
  const [turns, setTurns] = useState(initialTurns)
  return (
    <div style={{ display: 'flex', flexDirection: 'row', height: '100%' }}>
      <Sidebar collapsed={collapsed} onCollapse={() => setCollapsed(true)} />
      <Transcript turns={turns} />
      <Composer onSend={(text) => setTurns((current) => [...current, { text }])} />
    </div>
  )
}
```

`turns` is a new array only when a message arrives. Sidebar and draft updates
leave that reference alone, so `memo` skips the map. The chat example uses
this pattern.

Turn on `debugFrameOverlay: 'full'` while you scroll. The overlay is **draw
time**. `8.3 MS` is about 120 Hz.

### Pannable surfaces must cull

`<virtual-list>` is the only thing that virtualizes. A surface where **you** own
the offset — a timeline, a node graph, a map — places its children absolutely,
so GPUI builds and lays out **every** retained child on every frame. Nothing
skips that for you. GPUI does skip the prepaint and paint of in-flow content
outside an `overflow` clip, as a browser does, but a clipped box is still built
and laid out, because script can read its box, and costs about two thirds of a
visible one. Content placed with `position: absolute` is never skipped. For a list of
boxes in flow, [`contentVisibility`](#skipping-content-with-contentvisibility) skips the
build and layout of the ones far from the window.

`memo` and culling fix different halves, and only one of them is the draw:

```
memo(Layer)  ►  cuts React work and the applyBatch mutations
cull in JS   ►  cuts GPUI build, Taffy layout, and paint
```

You already know the offset, so the visible window is a `useMemo` away:

```tsx
const visible = useMemo(() => {
  const from = scrollX / pxPerSecond
  const to = (scrollX + viewportWidth) / pxPerSecond
  return clips.filter((clip) => clip.start <= to && clip.start + clip.duration >= from)
}, [clips, scrollX, pxPerSecond, viewportWidth])
```

The timeline example measures both, on 3,259 clips across 26 tracks:

| Wheel pan, one full frame | p50 |
|---|---|
| Culled | **7.7 ms** |
| `memo` only, no culling | **92 ms** |

> [!IMPORTANT]
> A perf sample must include `renderer.flush()`. Without it you time the React
> update and none of the GPUI build, layout, and paint that follows. The
> `memo`-only number above looks like **0.6 ms** if you forget.

### Skipping content with `contentVisibility`

For a long list that you do not virtualize, `contentVisibility` is CSS
`content-visibility`: `"auto"` skips the content of an element while it is not near the
window and does not hold the focus, `"hidden"` always skips it, and `"visible"` (the
default) never does. A skipped element is built and painted itself (background, border,
hit area) and builds, lays out, shapes and paints nothing inside it. Unlike `display:
none` nothing is forgotten: the subtree's state, styles, transitions and animations stay,
and it is built whole when it shows again. Only a `div`, `label`, `form` and a
block `span` skip; any other element has the containment below and nothing more.

```tsx
<div style={{ contentVisibility: 'auto', containIntrinsicSize: 'auto 40px' }}>
  <Entry />
</div>
```

A skipped element has the size `containIntrinsicSize` gives: `none` (0), a length or
`auto <length>` per axis, written as one value for both axes or width then height (a
number is px), with the longhands `containIntrinsicWidth`, `containIntrinsicHeight`,
`containIntrinsicInlineSize` and `containIntrinsicBlockSize`. With `auto`, the size the
element had when it was last built is used, and the length until then. Give an `auto`
entry a size close to its real one: the page scrolls by what the skipped entries claim,
and the extent changes as they are built.

<details>
<summary>What `auto` and `hidden` do to the element, and what is near</summary>

- An element with `auto` or `hidden` is contained, skipped or not: `overflow: clip` on
  each axis you left `visible`, a stacking context, an independent formatting context (no
  margin of its first or last child collapses through it), and the containing block of its
  `position: absolute` and `position: fixed` descendants. A percentage `height` of a
  child of a skipped block or flex container with an `auto` height is `auto`, whatever
  `containIntrinsicSize` makes the box; in a grid it resolves against the grid area, as
  in Chrome.
- Near is the border box outset by 150% of the window (its width at the sides, its
  height above and below), cut by every ancestor that clips it. The very edge is not near.
  The first answer comes in the frame that builds the element, which draws again to
  build what is near; a later change takes effect in the next frame, with no hysteresis.
- `focus()` on an element inside a skipped one builds what holds it in the same frame.
- The [`highlight` search](#text-highlighting-and-search) finds the text of skipped `auto`
  content, as Ctrl+F does, and counts it; it does not find the text below a `hidden`
  element. The `auto` element around the active match (`activeIndex`) is built, and its
  match paints as the active one, for as long as it is active.
- Skipped `auto` content is in the accessibility tree, as in Chrome (a screen reader can
  find its headings and buttons, and `aria-labelledby` into it names a control): the
  skipped element holds a node for each element below it that has a role (`role`, or
  the default one of a `<label>`, `<form>`, `<img>`, `<input>` and `<textarea>`, and of
  an element whose content is one paragraph of text, see [Text](#text-in-the-accessibility-tree)),
  with no bounds and no actions. A skipped element with no role of its own
  is a `Group` to hold them. `hidden` content is not in the tree, and neither is what
  is `aria-hidden`, `display: none` or `visibility: hidden` below an `auto` one.
- Tab and Shift+Tab reach a focusable element inside skipped `auto` content, in tab
  order. The element takes the focus, the frame after builds what holds it, and the
  scrollers around it scroll it to the nearest edge (see Tab below). Tab skips
  `hidden` content.
- `onContentVisibilityAutoStateChange` (and `…Capture`) fires on an `auto` element
  after the frame that skipped it or showed it, once for the first answer and then when
  it changes. `skipped` is in the payload. It bubbles and is cancelable, and
  `preventDefault()` does nothing. The elements that are there in the first frame the
  window draws with something in it are told as Chrome tells a page at load: every one
  `skipped: true`, in document order, and then `skipped: false` to the near ones (Chrome
  sends the first before its first animation frame callback and the second after it;
  there is no `requestAnimationFrame` here, so both come after the frame). An element
  that comes after that frame is told once.
- A geometry read of an element inside a skipped subtree (`getBoundingClientRect`,
  `getElementBounds`, `getScrollMetrics`) lays the subtree out for real and returns true
  boxes; the subtree stays skipped. The read costs one layout pass, also when it comes
  straight after a change inside the subtree (a write, or a style that turned an ancestor
  `hidden`); reads that follow share it while nothing that can move the subtree's boxes
  happens to the window (a style write, a scroll write, a resize, a frame that moves the
  box of the skipped element or one above it, or a write to a transform on the path of the
  read ends the share; a change of colour or opacity, a painted frame that moves no box and
  a layout animation elsewhere on the page do not). A read after a write to a `transform`,
  inside the subtree or out of it, answers with the transform written, and costs one pass.
  The animations and motions of the subtree show in the boxes a read answers at the
  instant of the read, as they do in Chrome, and stay asleep: a read paints no frame and
  fires no event. Reads in one task beside a running animation share one pass; a frame
  between two reads makes the second another pass. The layout the read built is kept while the
  frames skip the subtree again, so the next read after a frame lays out the elements
  that changed and not the whole subtree. A scroller inside the subtree reports its true
  `scrollHeight`.
- An animation below a skipped element is not built or drawn, costs the window no frame
  and fires no event while the element skips, and goes on from the clock when it shows. What
  it owes is told then, as Chrome tells it: one `animationiteration` for the iteration the
  clock has reached (not one per boundary passed), the `animationstart` and `animationend` of
  a run that began and ended meanwhile, the `animationend` and `transitionend` of a run that
  ended; they come in the first frame after the element shows (Chrome takes two or three),
  none before, and the value in that frame is the one of the instant. An animation, a
  class or a style change made while the content skips starts, or starts its transition,
  when it shows, from the start, and so does the animation of content that was skipped
  from its first frame. `getAnimations()` of an animation that was running when the
  content began to skip reads the live time (`currentTime` follows the clock) and dispatches
  nothing. A read of an element in content that was never built (skipped from load, or
  given an animation while skipped) styles it, as in Chrome: `getAnimations()` of the
  element, its geometry or its style creates the CSS animations and transitions of the
  skipped hosts around it. They wait for the next frame, run with the clock while skipped,
  are the same objects for every later read and after the reveal, and the DOM hears of
  their starts, iterations and ends after the reveal. A transition a read makes tells
  `transitionrun` and `transitionstart` at the read and `transitionend` at the reveal.
  `getAnimations({ subtree: true })` and `document.getAnimations()` do not style anything and
  list only what a read made. The `motion` and motion values of skipped content show the instant they are
  shown at.

</details>

## Inline text

A string is a DOM text node, and it goes in any element: `<div>Saved</div>` and
`<span>Saved</span>` need nothing between the element and its text. Text lays out like
the DOM's inline formatting. Strings, `<span>` and the inline [HTML tags](#html-tags) (`<strong>`, `<em>`, `<a>`, `<br>` and the rest) are inline. A run of consecutive
inline children is one paragraph: one string that wraps across its runs, selects
and copies as one line, and is searched by `highlight` as one piece of text.

```tsx
<div style={{ color: '#e2e2e2' }}>
  Saved <span style={{ color: '#7ee787', fontWeight: 700 }}>3 files</span> in{' '}
  <span style={{ backgroundColor: '#ffe58a55' }}>2.1s</span>
</div>
```

An inline box can set `color`, `fontWeight`, `fontStyle`, `fontFamily`,
`fontSize`, `lineHeight`, `textDecoration` (see below), `fontVariantNumeric`,
`fontFeatureSettings` and `fontVariationSettings`; its `backgroundColor` (a `<mark>`-style wash), border and
`borderRadius`, painted round each line of its text (see [Painting an inline box](#painting-an-inline-box)); and
an `outline` (see [Focus on an inline box](#focus-on-an-inline-box)). A box inherits from the box
around it, as in CSS. A `display: contents` span inside a span adds no box: its
children join the paragraph and inherit from it.

`textDecoration` is the CSS shorthand (`"underline line-through"`,
`"underline wavy red 2px"`), and `textDecorationLine`, `textDecorationStyle`,
`textDecorationColor` and `textDecorationThickness` are its longhands, and one
written after it wins over it. A line is drawn over the whole box in the colour its own box had, so a
descendant that changes `color` does not recolour it, and a descendant cannot
take it off, `none` included. Lines accumulate, as in CSS: a nested box, inline or
block, that declares a line the box around it already draws gets its own beside
the outer one, each with its own style, colour and thickness, so `underline wavy
red` inside `underline` draws both. Each is drawn where its kind sits, so two
lines of one kind with the same thickness and style overlap exactly.

Where a line is, follows Chrome. An underline is drawn at the baseline of the box that
declared it, level under text that a nested box raises or lowers. A line-through is
centred two thirds of the ascent of the declaring box's font below the top of the text
it crosses, and an overline sits on the top of that text with its bottom edge there and
the thickness growing upward, so each goes up and down with the text it is drawn over
(a raised or bigger nested box has its own piece at its own height), and takes its
thickness from the declaring box. Underlines and overlines are painted under the glyphs
and a line-through over them. Where a nested box declares a line again, the outer box's
is under the inner one's.

A declaration gives every line it names one style, one colour and one
thickness, as in CSS. The styles are `solid`, `double` (two lines a thickness
apart), `dotted` (round dots), `dashed` and `wavy`, on `underline`, `line-through`
and `overline` alike. `textDecorationThickness` (also the last component of the
shorthand) is `auto`, which is a tenth of the font size as in Chrome, `from-font`,
which is the font's own underline thickness and `auto` for a font without one, or a length: `px`, the
absolute units, `em`, `rem`, the viewport units, `calc()`, or a percentage, which is
a percentage of `1em` of the element's font size (`"10%"` is `"0.1em"`). It is
resolved at the element that declares it, with that element's own font size, and
an inline box declaring it with its own `fontSize` uses that size. The lines a
descendant inherits keep the thickness resolved there; a descendant with a bigger
font does not thicken them. A negative length is valid and paints one device pixel, as
Chrome does for it and for zero; a bare non-zero number is invalid and ignored, like in
every other length in a style string. Dots and dashes
are laid out as Chrome does, in device pixels: a dash is three thicknesses long
with a gap of two (two long with a gap of one from a thickness of 3px), the gaps
stretch or shrink so that the last dash ends where the line does, and a line
shorter than two dashes is solid. A dotted line under four device pixels thick is
square marks one thickness long and two apart, which are not fitted; a thicker one
is round dots with the first and the last centred half a thickness in from the ends,
and the gaps fitted between them. A pattern starts over with every **text
fragment**, which is a text node in one inline box on one row: an outer dashed
underline starts again after a nested box and between two text nodes, and on every
wrapped row, and the spaces that hang past the end of a row are not drawn under.
(A paragraph in which no `<span>` restyles anything is one fragment: see [text.md](./fork/text.md#text-decoration).) `auto` and `from-font` stay fractional; a
solid or double line floors them to a device pixel (at least one) when it paints,
and a dotted or dashed one rounds them. A length is rounded to the nearest device
pixel, a half up, and is at least one, `0px` included, as in Chrome: `1.5px` is two
rows on a display of scale 1 and three on one of scale 2, and `0.3px` is one.

`textUnderlineOffset` is inherited and sets how far below the alphabetic baseline
the top edge of an underline sits. `auto` (the default) leaves a gap of half the
thickness, rounded up, and at least a pixel, as Chrome does. A length (a number is
px; `"0.25em"`, `calc()`) replaces that gap, so `0` puts the line on the baseline and
a negative one above it. A percentage is of `1em`. The box that declares the
underline decides: its own value or the one it inherits, and a descendant's offset
does not move the line of an ancestor. `em` resolves where the value is set and
descendants inherit the pixels; a percentage is of the font size of the box that
draws the line. It applies to underlines only, it animates (see
[Targets and timing](#targets-and-timing)), and a `focusVisible` style that declares an
underline takes the inherited offset.

An underline is drawn at the baseline of the box that declared it, and the offset is
measured from there: text inside it that is raised or lowered with `verticalAlign`
(`sub`, `super`, a length, `text-top`, ...) or set in another size stays on the one
line, as in Chrome, and a box that is raised itself carries its underline up with
it. The underline of the paragraph's own container is on the baseline of the row.
Chrome interrupts an underline where it crosses the ink of a glyph
(`text-decoration-skip-ink: auto`); Ghia draws it whole.

- A `<div>` is a block, and a block child ends a paragraph, as in CSS. A `<span>`
  stays inline whatever its `tabIndex`, see [Focus on an inline box](#focus-on-an-inline-box).
- In a `display: flex` or `grid` container each run of consecutive strings is one
  anonymous item and every `<span>` is an item of its own, with its content as
  a paragraph.
- A paragraph that is only collapsible white space (space, tab, newline, CR,
  form feed; not a no-break space) makes no box, and neither does a child with
  `display: none`.
- White space is processed as in CSS, see [White space](#white-space).

A box's `fontSize` is relative to the box around it (`em`, `%`; `rem` is the
root's) and its text is shaped at that size; a box without one inherits. Its
`lineHeight` follows CSS: a number is a multiple of the box's own font size, so a
bigger span in a `lineHeight: 1.5` paragraph has a taller line, and a length is
resolved in the box that declares it and inherited as px. A row is as tall as the
CSS line box: the container's line height around its font, and each run with
its own size or line height adds its line height around the same baseline. A
wrapped row breaks where the sized text actually ends.

A `<span>` with a style that needs a box of its own (`position: absolute`,
`display: block`, `flex` or `grid`) is laid out as a block instead. `display:
inline-block`, `inline-flex` and `inline-grid` keep it on its line, as a box of its own,
see [Inline-block, inline-flex, inline-grid and inline-table](#inline-block-inline-flex-inline-grid-and-inline-table).

### Line height

A line is as tall as Chrome on macOS makes it. The ascent, descent and line gap of a
font are each rounded to a whole device pixel at the size it is used on the window's
display, so a font's lines do not scale with its size, and Times, Helvetica and Courier get a
taller ascent, as in Chrome. `lineHeight: 'normal'`, which is also what an element that sets
none has, is the three together (Helvetica at 16px is 18px, Menlo 19px at scale 1; Menlo 20px is
24px at scale 1 and 23px at scale 2, where the metrics are 37 and 9 device pixels). A number or a
length is laid out in sixty-fourths of a device pixel, so `lineHeight: 1.2` at 12px is 14.390625px and not
14 or 15 on a 1x display and 14.3984375px on a 2x one. A number is cut to that unit and a length or a
percentage is rounded to it, as in Chrome (`lineHeight: 1.15` at 13px is 14.9375px at 1x, `14.95px` and `115%`
are 14.953125px). A text is as wide as its advance ceiled to the same unit, which is 1/64 px at 1x and
1/128 px at 2x, each text node on its own (`Hello {name}` is two) and a min-content word as the difference of the ceils of its edges counted
from the start of its node, as Chrome measures them. What a line has over the font's ascent and descent is shared around them, the half above
rounded down to a whole device pixel: a 24px line around a 19px content area of Menlo 16px has a
baseline at 17px on a 1x display and at 17.5px on a 2x one, as in Chrome. A window that moves to a
display of another scale shapes its text again. Boxes are snapped to the pixel grid when they are painted, so a stack of such lines is as
tall as the sum of its lines; `getBoundingClientRect()` reports the layout and not the snapped box, so one box
reports its height in sixty-fourths of a pixel.

The strut of a line is the element's own font and line height. A run in another weight,
family or size is a box of its own on the line, and the line is as tall as the strut and
every box together need, so a bold span in a regular paragraph can make its line a pixel
taller. `normal` on a span is the height of the span's font.

Under `lineHeight: 'normal'` a line is also as tall as the font of every glyph on it, as in Chrome: a line of
Han, kana, Hangul or emoji in Helvetica Neue 13px is the height of the fallback font's line box where the
font asked for is shorter (a number or a length is not affected). Text in a fallback font has Chrome's
advances, is set in the font Chrome picks for its script, and fullwidth CJK punctuation is trimmed where two
marks meet, as `text-spacing-trim: normal` does (there is no property for it).

### Space around an inline box

`marginLeft`, `marginRight`, `paddingLeft`, `paddingRight`, `borderLeftWidth` and
`borderRightWidth` on a `<span>` take space along the line, as
on a CSS inline box: the text after the box moves right by their sum, the line
and the container that wraps around it grow by it, and wrapping counts it, so a
word followed by the closing padding of its span moves to the next line when the
padding does not fit. The shorthands `margin`, `padding`, `borderWidth`, `border`,
`borderLeft` and `borderRight` set the same sides, and of a shorthand and a longhand
it covers the one written later wins. `hover`, `active` and the other state styles change the space too.

```tsx
<div>
  Press <span style={{ paddingLeft: 6, paddingRight: 6, marginRight: 4 }}>Enter</span> to go on
</div>
```

- Only the inline axis takes space. A vertical margin does nothing, and a vertical
  padding or border moves no line: it reaches above and below the text, over the
  lines around it, as in CSS (see [Painting an inline box](#painting-an-inline-box)).
- A span that wraps has its leading space (margin, border and padding) on its first
  line and its trailing space on its last, as `box-decoration-break: slice` does.
  The first line of the box can be the start of a wrapped line; the leading space
  goes with it. The lines in between have none.
- Boxes nested in each other add up: an inner box that starts where its parent
  does has the parent's leading space first, then its own.
- A span with nothing in it still takes its space. `A<span style={{ paddingLeft: 5, paddingRight: 5 }} />B`
  has the 10px between the letters, the box has the height of its font's content area, paints its
  `backgroundColor` and border, is hit and reports bounds, and the line it is on is as tall as the
  strut (the container's font and line height, and the box's own) even when it is alone in its container.
  A line breaks around it where it would without it. An empty span with a vertical padding only, or with
  none, makes no line and has no box.
- A box is its border box: `getBoundingClientRect()`, the `onLayout` and observer
  reports, the `outline` ring, `offsetX` and `offsetY`, and what the pointer is on
  (events, hover, `cursor`, a press that focuses) start after its margin and end
  before it. A pointer in the margin is on the boxes around the span, or on the
  container; in the border and the padding it is on the span.
- A text selection or a search match that starts or ends on the first or last
  glyph of a span leaves the space off the end of its wash. A selection that runs
  across a span washes the space inside it, so it has no holes.
- The lengths are CSS [lengths](#lengths). `em` is the span's own font size (its
  `fontSize` if it or a box around it sets one, else the container's), and a
  percentage margin or padding is of the width the paragraph is laid out in, which is the containing block's width when the
  paragraph fills its container. While the paragraph is measured for its content
  (`width: "min-content"`, a flex item without a width) a percentage counts as 0, as
  CSS treats it in intrinsic sizes.
- Deviations: an `auto` margin and a negative padding or border width count as 0, and a span with no
  painted glyph that is not empty, or cut by `text-overflow` or `lineClamp` at its end, loses its inline space
  ([deviations](./fork/deviations.md#text)).

### Painting an inline box

A `<span>` paints its `backgroundColor`, its border (`border`,
`borderWidth`, `borderColor` and the per-side forms) and its `borderRadius` (and
the four corner longhands) around each line of its text, as a CSS inline box does
by default (`box-decoration-break: slice`). They are painted behind the glyphs, by
the same code that paints an element's, so a `hover` or `focusVisible` style can
change them, a nested box paints over the box around it, and a selection or a
search match lies over them.

```tsx
<div style={{ lineHeight: 28 }}>
  Press{' '}
  <span style={{ paddingLeft: 6, paddingRight: 6, paddingTop: 2, paddingBottom: 2,
    backgroundColor: '#2a2a35', border: '1px solid #44445a', borderRadius: 4 }}>
    Enter
  </span>{' '}
  to go on
</div>
```

- **A box is as tall as the content area of its font, not the line.** Its border
  box is the font's ascent and descent, centred in the line as the glyphs are, plus
  the `paddingTop` / `paddingBottom` and the `borderTopWidth` / `borderBottomWidth`
  of the span. A `lineHeight` taller than the font leaves the background short of
  the line box, and a `lineHeight` shorter than the font lets the background reach
  out of it. `getBoundingClientRect().height` is that height. A vertical padding or
  border moves no line, so it overlaps the lines above and below, and the
  container's height does not change.
- **A box that wraps is cut at the break.** Each line of the span is painted as a
  fragment: the left border and the rounded left corners are on the first fragment
  only, the right border and the rounded right corners on the last only, and the
  top and bottom border run along every fragment. The side where a fragment is cut
  is open, with no border and a square corner. The lines in between have neither
  side. The padding follows the same rule, because it is only on the first and
  last lines (see [Space around an inline box](#space-around-an-inline-box)).
  `box-decoration-break: clone` is not available.
- The border is read like a `div`'s: a side needs a [line style](#borders) to have
  any width (`borderWidth` and `borderColor` alone draw nothing), a missing
  `borderColor` is `currentColor` for a shorthand and clear for `borderWidth` alone,
  and every line style is drawn, on each side as it is declared. A radius is the one a `div` has, elliptical and in any length, and a
  corner is the corner longhand, else `borderRadius`.
- The `outline` ring follows the corners of the fragment. The pointer, the cursor
  and the rect that `ResizeObserver` and `IntersectionObserver` report use the same
  border box, so a point in the padding above the text of a span is on the span and
  a point in the line box above the padding is not.
- Only `backgroundColor` paints on an inline box: `backgroundImage` and gradients,
  `boxShadow` and `filter` are not read there. The metrics are the
  line's, so a span in a font whose ascent and descent differ from the rest of the
  line has the line's content area, not its own.
- **`opacity` is a compositing group.** A box with an `opacity` below one paints its
  background, border, outline, glyphs and text decorations, and what the boxes inside it
  paint, opaque into a layer that is faded as a whole, as CSS does: the glyphs over the
  box's own background do not show it through twice, and a box inside another is faded
  by both. Like a stacking context it paints after the text around it, so it lies over
  what that text overlaps, and the group follows the box across the lines it wraps over.
  `display: contents` has no box, so its `opacity` does nothing. Selection and find
  washes on its text are painted under the group. An atomic inline inside the box is an
  element of its own: `opacity` on the box does not fade it.
- **What a box shows transitions and animates.** `color`, `backgroundColor`,
  `textDecorationColor`, `outlineColor`, `outlineWidth`, `outlineOffset`, the border
  colours and widths, the radii, `opacity`, the padding and margins, `fontSize`,
  `fontWeight`, `fontVariationSettings`, `lineHeight`, `verticalAlign`, `textUnderlineOffset` and
  `textDecorationThickness` take part in [CSS transitions](#css-transitions) and
  [CSS animations](#css-animations) as an element's do, natively and without a
  render per frame, with the same timing, delay, `transition-behavior` and
  interpolation (Oklab, or sRGB for legacy colours). A
  `<mark style={{ backgroundColor, transition: 'background-color 200ms' }}>` fades
  when its colour changes, and a keyframe animation on a span can pulse it. The
  padding, margin, border widths and font take space along the line: while one of them
  moves the paragraph is laid out again every frame, and the text after the span moves
  with it. A property a span does not have (`width`, `display`, ...) changes at once and
  starts no event. `onTransitionRun` and the other transition and
  animation events fire with the span as `target`. A property written only inside the
  `border`, `borderTop` or `textDecoration` shorthand is not a target, as for an
  element: write the longhand. `motion` runs on a span
  as [`motion.span`](#animate-an-inline-span).

### Events on inline boxes

A `<span>` takes the pointer events of an element
(`onClick`, `onPointerDown`, `onMouseEnter`, `onContextMenu`, `onDragStart`, ...)
and stay inline. An inline box has no box of its own, so the pointer is on it when
it is on one of its glyphs, and the span is then the event's `target`. The path
runs from the span through the spans around it to the paragraph's container and
its ancestors, so the container's `onClick` hears a click on the span as it
bubbles up, and `stopPropagation()` on the span keeps it from there.

```tsx
<div onClick={() => console.log('line')}>
  Read the <span onClick={(event) => open(event.target)} style={{ color: '#7ee787' }}>docs</span> first
</div>
```

- Every span under the pointer is the target, listening or not: a click on a
  span with no handler reaches the text's `onClick` with the span as `target`.
- A span that wraps is on both lines. The blank area is not on it: after the end
  of a line, below the last line, and the padding of the container belong to the
  container.
- Moving between two spans of a paragraph sends `mouseleave` and `mouseenter` (and
  `mouseout` and `mouseover`) to those spans only. The container is still hovered,
  so it hears nothing.
- `hover`, `active`, `groupHover` and `groupActive` on a span change the run it
  paints: `color`, `backgroundColor`, `fontWeight`, `fontFamily`, `textDecoration`
  and the other properties an inline box can set, and they can ring it with an
  `outline` (see [Focus on an inline box](#focus-on-an-inline-box)). A
  `groupHover` follows the `group` of the container or of an element above it.
- `pointerEvents: "none"` and `inert` on a span, or above it, keep the pointer
  off it, as on an element.
- `cursor` on a span shows over its border box, as in a browser: it inherits, so the
  innermost box around the glyph that sets one wins, and a glyph in no box that
  sets one keeps the container's cursor (`hover` and `active` can carry it too).
  A `display: contents` span has no box but its descendants inherit its cursor.
  The value may be a `var()` (`cursor: 'var(--cursor)'`), read from the custom properties around the span, as may
  `pointerEvents` and `appRegion`.
  A span that wraps shows it on every line it covers, and, like events, not on the
  blank area of the lines. A paragraph whose container has `pointerEvents: "none"`
  or is `inert` shows none.
- A press on a span still starts a text selection, unless a `mousedown` handler
  calls `preventDefault()`.
- `offsetX` and `offsetY` are measured from the padding edge of the span's first line,
  as for an element: after its margin and its left border (see
  [Space around an inline box](#space-around-an-inline-box)).
- `click()` on a span's ref, or `renderer.clickElement(id)`, clicks it by id, with the same path.

### Measure and observe an inline box

A span has no box of its own, so its `getBoundingClientRect()` is the union of the
rects of its lines, in window coordinates: the smallest rect that holds every line
it covers. Each is a line of its border box, so the margin of the span is outside
it and its padding and border are in (see
[Space around an inline box](#space-around-an-inline-box)). A span on one line is
as wide as its glyphs and as tall as the content area of its font plus its
vertical padding and border, which is not the line height (see
[Painting an inline box](#painting-an-inline-box)). A span that wraps is as tall as the lines
it covers, from the top of the first line's content area to the bottom of the last one's,
and it spans from the leftmost
start to the rightmost end of its lines, so it also covers the part of those lines
that is not the span's. There is no `getClientRects()`. A space that hangs at a
wrap belongs to the line it ends. A span with no text left (only collapsible white
space), `display: none` or `visibility: hidden` has no box and returns a zero
rect, as in the DOM, and `renderer.getElementBounds(id)` returns `null`.

`ResizeObserver` and `IntersectionObserver` take a span. A `ResizeObserver` reports
the union's size, and the span's content box is its border box: the padding and
border of the span are not taken off it. An `IntersectionObserver` intersects the
union with the clips of the paragraph's container and its ancestors, so a span that wraps counts the gap in
its rect as visible. A span that stops painting is reported as 0 by 0 and not
intersecting.

### Focus on an inline box

A `<span>` with a `tabIndex` is focusable like any element, and stays inline:

```tsx
<div>
  Read the <span tabIndex={0} onKeyDown={(event) => event.key === 'Enter' && open()}>docs</span> first
</div>
```

- It is in the tab order at its place in the document, between the focusables
  before and after the paragraph and in tree order among the spans of the
  paragraph, a span around another before it. `tabIndex={n}` with `n > 0` and
  `-1` mean what they mean on a `div`.
- `focus()`, `blur()`, `document.activeElement` and `matches(':focus')`,
  `':focus-visible'` and `':focus-within'` (of the container and its ancestors)
  work on its ref. `focus`, `blur`, `focusin` and `focusout` have the span as
  `target`, the element on the other side of the move as `relatedTarget`, and
  `focusVisible` as for an element. Tab and Shift+Tab move focus into and out of
  it, and scroll it into view by the rect of its lines.
- A press on its glyphs, padding or border focuses it, the innermost focusable span
  if they are nested, even when the paragraph is inside a focusable element. A
  focusable `<span>` with `tabIndex={-1}` is focused by a press or `focus()`, and
  Tab skips it. A press beside the glyphs (the blank area of a line, the padding of
  the container, the margin of the span) is a press on the container. A
  `mousedown` handler that calls `preventDefault()` keeps the focus where it was.
- `inert` and removing `tabIndex` work as on an element: the span leaves the tab
  order and gives up focus.
- `role` and `aria-*` on the span are exposed with it. The accessibility node
  has no size, so a screen reader finds it at the top-left of the paragraph, not
  over its glyphs.
- A span with no text left, or with `display: none`, has no box and no tab stop.
  Like a `display: none` element, it does not take `focus()` (see [Imperative focus](#imperative-focus)).

**Focus styles on a span.** `focus` (while the span is the focused one),
`focusVisible` (while the span matches `:focus-visible`) and `focusWithin` (while
it or a span inside it has focus) are style variants of a span like of any element,
and `focusVisible` wins over `focusWithin`, which wins over `focus`, which wins over
`hover` and `active`. The properties an inline box
can set change its run, and `outline` (or `outlineWidth`, `outlineStyle`,
`outlineColor` and `outlineOffset`) draws a focus ring. The base style, `hover` and
`active` can declare an outline too:

```tsx
<span tabIndex={0} style={{ focusVisible: { outline: '2px solid #89b4fa', outlineOffset: 2 } }}>
  docs
</span>
```

- The ring is drawn around each line fragment of the span's text, so a span that
  wraps has one ring on each line, not one box round both. `outlineOffset` moves
  it out from the fragment (a negative one draws it inside), it takes no layout
  space, and it is painted over the text of the span, as an outline is. It is cut
  by the clip of the paragraph (an `overflow` above it) and nothing else.
- The ring of a nested span is its own: focusing the span inside another one
  rings the inner span only, unless the outer one declares `focusWithin`.
- An outline needs a style, as on an element: `outlineWidth` and `outlineColor`
  alone draw nothing (see [Outline](#outline)). The ring follows the span's
  `borderRadius`.
- **Deviation: a span is never dimmed.** While a control has keyboard focus the
  other focusables dim ([Focus styles](#focus-styles)). A focused span starts that
  dim for the elements, like any control, but a span is not dimmed when another
  control has focus, and `keyboardFocusDim` is not read on one: a dim is an
  opacity, and a span has no element to set it on ([deviations](./fork/deviations.md#text)).

### White space

`whiteSpace` (`normal`, `nowrap`, `pre`, `pre-wrap`, `pre-line`, `break-spaces`) is inherited, so
it can be set on a container or on a `<span>`. It decides what is
left of the spaces, tabs and newlines of a string before it is painted, and
`getPaintedText()`, search, selection and copy all see that text.

| | Spaces and tabs | Newline | Wraps |
|---|---|---|---|
| `normal` (default) | collapse | a space | yes |
| `nowrap` | collapse | a space | no |
| `pre-line` | collapse | line break | yes |
| `pre-wrap` | kept | line break | yes |
| `break-spaces` | kept | line break | yes, after every space |
| `pre` | kept | line break | no |

- A run of collapsible spaces becomes one space, and the collapsing crosses text
  nodes and span edges: `a{" "}<span>{" "}b</span>` paints `a b`, with the space
  in the first run.
- A collapsible space at the start of a paragraph, at the end of one, before a
  block child and next to a line break is removed.
- A newline in `pre`, `pre-wrap`, `break-spaces` and `pre-line` is a forced break. One final
  newline ends the last line and does not start another, as in a browser.
- The no-break space (U+00A0) is content and never collapses.
- Text with nothing but collapsible white space makes no box in a `normal`,
  `nowrap` or `pre-line` block, and none in a flex or grid container whatever
  its `whiteSpace`.
- `getByText` and `findByText` compare text with its white space collapsed and
  trimmed, as Testing Library does, but they read the string nodes, so a match
  never crosses a span.

```tsx
<div style={{ whiteSpace: 'pre', fontFamily: 'Menlo' }}>{source}</div>
```

#### Tab stops

A tab that `pre`, `pre-wrap` and `break-spaces` keep stays a tab character in the painted text,
so search, selection and copy see `\t`, and it advances to the next tab stop.
`tabSize` sets how far apart the stops are. It is inherited and is 8 by default.

```tsx
<div style={{ whiteSpace: 'pre', tabSize: 4 }}>{"name\tvalue"}</div>
<div style={{ whiteSpace: 'pre', tabSize: '40px' }}>{"name\tvalue"}</div>
```

- A number is that many spaces, each as wide as a space in the font of the run
  that holds the tab. A string is a CSS [length](#lengths) without a percentage:
  `px`, the absolute units, `em`, `rem`, `vw`, `vh`, `vmin`, `vmax` and `calc()` of
  them (`em` is the container's font size). `ch`, a percentage and a negative value
  are not valid, so the `tabSize` declaration is dropped ([Invalid values](#invalid-values)).
- The stops are measured from the start of the line of text the tab is on, not
  from the box: a newline starts a new count, and so does a soft wrap. Where a
  line breaks therefore decides where its tabs end, and a tab that pushes a word
  past the edge sends the word to the next line.
- A tab to a stop it already sits on goes to the next one, so a tab always has
  width (except with `tabSize: 0`, which makes it empty).
- Only a container sets it. A `tabSize` on a `<span>` inside a
  paragraph does nothing, because a paragraph is one string with one tab size.
  A `<div>` sets it for its own text.
- The text of `<code-block>` and `<diff>` inherits it too, so a tab there gets a stop
  where it used to get the font's own tab.

#### Hanging spaces

In `normal`, `pre-line` and `pre-wrap` the spaces and tabs at the end of a line
hang, as in CSS: they are not measured, so they neither wrap a line nor take part
in aligning it.

- A space that does not fit stays at the end of its line instead of wrapping. A
  run of spaces at the edge makes no line of its own, and the next line starts
  at the first character after it.
- `textAlign: 'center'` and `'right'` ignore them. That holds for a space where
  the line wraps and, in `pre-wrap`, for the spaces at the end of the text or
  before a line break.
- A hanging space is still there: it is selected, copied and found by search, and
  a selection or highlight over it reaches past the edge of the box.
- The size of a box that shrinks to its text still contains the spaces at the end
  of its last line.
- `pre` and `nowrap` do not hang anything: in `pre` the spaces are content and
  count in the alignment. Nor does `break-spaces`, see below.

#### Break spaces

`break-spaces` is `pre-wrap` where the spaces and tabs always take up room: a line
may break after every one of them, and none hangs.

```tsx
<div style={{ whiteSpace: 'break-spaces', width: 120 }}>{"a      b"}</div>
```

- A space that does not fit moves to the next line and starts it, so a run of
  spaces breaks between any two of them, and a line of nothing but spaces wraps.
- The spaces at the end of a line are measured: they count when the line is fitted
  and `textAlign: 'center'` and `'right'` include them, as do the spaces at the end
  of the text or before a line break.
- A word that does not fit still overflows or breaks inside as `overflowWrap` says.
  With the default, `normal`, the space after it stays at the end of its line.

#### Breaking words

`wordBreak` and `overflowWrap` are inherited and decide where a line may break
inside a word, and what happens to a word that is longer than its line. They need
a value of `whiteSpace` that wraps, and only a container sets them: a `<span>`
inside a paragraph uses the paragraph's, because it is one string.

| `overflowWrap` | A word that does not fit |
|---|---|
| `normal` (default) | overflows its line, and the line breaks at the next place there is one |
| `break-word` | is cut where it overflows, if no earlier place on its line will do |
| `anywhere` | as `break-word` |

| `wordBreak` | Breaks |
|---|---|
| `normal` (default) | where Chrome breaks: after spaces and hyphens, between CJK characters, and wherever the Unicode line breaking rules allow (see below) |
| `break-all` | also between letters and numbers (and before a hyphen or an opening bracket), so a line is filled to its edge even when a space comes earlier |
| `keep-all` | not between two letters or numbers, CJK characters included, which behave like the letters of a word |
| `break-word` | as `normal` with `overflowWrap: 'anywhere'`, whatever `overflowWrap` says |

```tsx
<div style={{ width: 120, overflowWrap: 'break-word' }}>{"https://example.com/a-very-long-address"}</div>
<div style={{ width: 120, wordBreak: 'break-all' }}>{"aaaa bbbb cccc"}</div>
```

- Without `overflowWrap` a long word, a URL or an identifier is not broken: it
  stretches past the edge of its box, as it does in a browser.
- The places a line may break are Chrome's: Blink's table for ASCII and Latin-1 pairs, then the
  Unicode line breaking algorithm (UAX #14, ICU's `line-break: auto`) for the rest. A line
  breaks after a space, a hyphen (U+002D, U+2010, U+2013) or a `?`, and before `(`, `<`, `[` and
  `{` only after punctuation, so `art(x)` and `a/b` do not break and `a/b?c` breaks after the `?`.
  A hyphen breaks in front of a letter, a quote, `(` or a symbol such as `%`, and not in front
  of `.`, `,`, `)`, `!`, `?`, `/`, `:`, `;`, `]`, `}` or `$`; a `?` is the same, and does not
  break in front of a quote either. In front of a digit a hyphen breaks after a letter or a digit
  (`ABCD-1234`, `2026-10-19`) and not in a minus sign (`-5`, `a -5`). U+2011 (the non-breaking
  hyphen) and the no-break space are glue. Thai, Lao, Khmer and Burmese are split into words
  with a dictionary. `width: 'min-content'` of a text is its longest piece.
- A line fits as Chrome's line breaker has it: the pieces of the line (one per text node), each ceiled
  to 1/64 of a device pixel from where it starts on the line, add up to at most the width of the box
  cut to 1/64 of a device pixel and one 1/64 more. So a text within a hair of the width of its box
  breaks where Chrome's does, at both scales. The pieces are added as Blink adds them, each glyph's
  advance cut to a 65536th of a device pixel and a kern a whole number of them. Where a line breaks
  between two letters that kern (`wordBreak: 'break-all'`, a word cut by `overflowWrap`, kana the font
  kerns) Chrome shapes the end of the line again without the kern, and so does Ghia: the line is as
  wide as its end shaped alone, and has to fit that. A `-` that starts a line does not break from a
  digit after it (`-20`) unless `break-all`.
- `break-all` adds the places of Blink's table for it (`kBreakAllLineBreakClassTable`) to the ones
  above: between two letters or numbers (of any script that has them), before a hyphen and an opening
  bracket (`a(b` breaks before the bracket), and after closing punctuation. It does not break before
  closing punctuation (`)`, `!`, `,`...), after opening punctuation or next to a no-break space, nor
  between a number and its `%` or between a currency sign and the number after it, and a space still
  hangs at the edge as it does without it.
- `keep-all` keeps letters and numbers together, CJK characters among them, but not the Thai
  family of scripts; a space, a hyphen and punctuation are still places to break. Without
  one a run of them overflows, unless `overflowWrap` cuts it.
- `<input>` and `<textarea>` ignore both and break a long word at the edge, as a browser's
  `textarea` does.
- A value CSS does not have drops the declaration ([Invalid values](#invalid-values)).
- Text laid out by GPUI itself, as Zed does, keeps breaking such a word at the
  edge: its `TextStyle::overflow_wrap` defaults to `BreakWord`, and `Normal` is
  what Ghia sets for all of its text.

A soft hyphen (U+00AD) breaks where Chrome's does, and the row that breaks there ends with a hyphen (U+2010 if the font has it, a
hyphen-minus if not) that counts in the row's width and alignment and in the box of the element holding it, but is no part of the text
(copy, search, the caret and hit testing don't see it).

A hanging space at a soft wrap stays in the text, ICU4X breaks a few rare sequences differently from Chrome's ICU, and `hyphens` and `line-break` are not styles: [deviations](./fork/deviations.md#text).

#### Balanced and pretty lines

`textWrap` is the inherited shorthand of `textWrapMode` (`wrap`, `nowrap`) and
`textWrapStyle` (`auto`, `balance`, `pretty`, `stable`): a mode, a style, or both in
either order (`"balance"`, `"nowrap"`, `"nowrap pretty"`). What it leaves out is the
longhand's initial value, so `"balance"` also turns wrapping on. Of the shorthand and a
longhand on the same element the one written later wins, and in a state style the
shorthand resets the base's `textWrapMode` and `textWrapStyle`. A value CSS does not have drops the declaration.
The mode is inherited by the text of a `<span>` and can be set on one; the style is read from the
container of the paragraph alone, as Chrome does, so a `textWrapStyle` on a `<span>` does nothing (it is
inherited by a block inside it).

```tsx
<div style={{ width: 320, textWrap: 'balance' }}>{title}</div>
<div style={{ width: 320, textWrap: 'pretty' }}>{paragraph}</div>
```

- **`balance`** evens out the lines of a paragraph of at most 6 lines (each stretch
  of text between forced line breaks counts as one paragraph), without making more
  lines than `auto` does.
- **`pretty`** keeps the last line from being a single short word (under a third of
  the line), by breaking the last four lines at most differently. A paragraph whose
  last line is longer is left as `auto` has it.
- The text is as wide as it is with `auto`: only the breaks move, so a box that
  shrinks to its text keeps its width and `textAlign` aligns within it. `stable` is
  `auto`.
- Neither applies to text with a tab, `whiteSpace: 'break-spaces'` or `lineClamp`,
  or where a word is wider than its line, as in Chromium. The breaker approximates
  Chromium's, so the lines can differ from a browser's.
- **`textWrapMode: 'nowrap'`** keeps the text on one line and wins over the wrapping
  part of `whiteSpace` when both are declared on the same element. It leaves what
  `whiteSpace` does to spaces and newlines alone, so `whiteSpace: 'pre'` with
  `textWrapMode: 'wrap'` is `pre-wrap`.
- **On a `<span>`** the mode (or the wrapping part of its `whiteSpace`, which `textWrapMode` and
  `textWrap` on the same span win over) decides where a line may break in its text, and a nested
  span inherits it. A line does not break inside a `nowrap` span, so a span that does not fit moves to the
  next line whole, and a long word in it overflows; a `wrap` span in a `nowrap` block breaks
  normally, and the block wraps for it. Where a line may break at the edge of a span follows
  Chrome: a space belongs to the box it is in, and the word before it lets the line break after it
  too, unless a `nowrap` box starts at the space; between two letters (`wordBreak: 'break-all'`,
  CJK) the box around both lets it, or either side.

#### Truncating text

`textOverflow: 'ellipsis'` cuts the text with `…` after the last glyph that fits.
It cuts the text as it is laid out, so the lines it keeps are the lines the text
wraps to without the cut:

- With `lineClamp: n` the text keeps its first `n` lines, each of them as the
  paragraph wraps it, and the `n`th ends in `…`. A newline is a line.
- Without `lineClamp` a line that wraps is cut to its first line, and with
  `whiteSpace: 'nowrap'` or `'pre'` each line of the text is cut at the edge of
  the box on its own.
- Tab stops, the spaces that hang at a soft wrap, `break-spaces`, `wordBreak` and
  `overflowWrap` take part as they do in the layout. A word that `overflowWrap:
  'normal'` leaves to overflow its line does so, unless it is on the last line
  that is kept, where it is cut at a glyph.
- The spaces and ASCII punctuation just before the `…` are dropped (`Hello,`
  becomes `Hello…`), where a browser keeps them.

`textOverflow: 'ellipsis-start'` still decides where to cut by the width of each
character along one line, so a tab counts as the font's own width of one, not as a
tab stop, and `lineClamp` is a line of `n` times the width.

### Trimming text boxes

A heading in a padded box has more space above its capitals and below its baseline
than the padding says, because a line is as tall as the font's ascent, descent and
line height. `textBoxTrim` cuts that space off a block container, so the padding is
the space that shows.

```tsx
<div style={{ padding: 8, backgroundColor: '#313244', textBox: 'trim-both cap alphabetic' }}>
  <div>Title</div>
</div>
```

- **`textBoxTrim`** (`none`, `trim-start`, `trim-end`, `trim-both`; not inherited).
  `trim-start` cuts the space above the first line of text down to the over edge,
  `trim-end` the space below the last line down to the under edge. The container
  gets shorter by what was cut and what follows moves up. Its padding and border stay:
  the trim is inside them. Ink the edge leaves out (a tall letter above `cap`) overflows.
- **`textBoxEdge`** (inherited, `auto` is `text`) is the metric it cuts to,
  `<over> <under>`. Over is `text` (the font's ascent: only the half-leading above is cut), `cap`
  (cap height) or `ex` (x-height). Under is `text` (the descent) or `alphabetic` (the
  baseline). One value is both where it can be, otherwise the under edge is `text`:
  `"cap"` is `"cap text"` and `"ex"` is `"ex text"`. Chrome rejects a lone `cap` or `ex`
  today; the spec allows it.
- **`textBox`** is the shorthand: `normal`, or a trim and an edge in either order. A
  trim left out is `trim-both`, not `none`, and an edge left out is `auto`. A longhand
  written after it wins over it. An invalid value is ignored.
- **Which lines.** Only the first and last line of text are trimmed. The trim goes
  down through block children to their first or last line, and stops at one with
  padding or a border on that side, or with no line of text to start with. An absolutely
  positioned child is not a first or last child. A flex or grid container trims
  nothing and passes nothing down. `none` on a descendant does not take off a trim
  from above.
- The metrics are those of the font of the block that holds the line. The cap height and
  x-height are those of the font's OS/2 table (version 2 or later) of its default instance, as
  Chrome takes them from Skia, and not CoreText's, which differ for some fonts and follow a
  variable font's `wght` and `opsz`. A trimmed
  box is as tall as the metric to the nearest 1/64 of a pixel, as in Chrome, and its edges
  are painted on device pixels.
- **Baselines.** The baseline of a trimmed text is counted from the top of its trimmed
  box, as in Chrome, so a cap-trimmed label in an `inline-block`, `inline-flex` or
  `inline-grid` sits on the baseline of the line around it, and a trimmed flex or grid item
  with `alignItems: 'baseline'` is on the baseline its row shares.

### Inline-block, inline-flex, inline-grid and inline-table

`display: 'inline-block'`, `'inline-flex'`, `'inline-grid'` and `'inline-table'` make an element an
atomic inline: a box that sits on a line of text as one unit, wraps with the text
around it, and is an ordinary element inside (a block, a flex container, a grid
container or a [table](#tables)). It is a `<div>`, `<span>` or any other element; the
paragraph it is in lays it out, and everything else about it is the element's own.

```tsx
<div>
  Status{' '}
  <div style={{ display: 'inline-flex', gap: 4, padding: 2, backgroundColor: '#1f6feb' }}>
    <svg source={dot} style={{ width: 8, height: 8 }} />
    <span>online</span>
  </div>{' '}
  since <span style={{ verticalAlign: 'super', fontSize: 12 }}>3</span> days
</div>
```

- **Where it is atomic.** In a block container (and inside the spans of a
  paragraph) each `inline-*` child is one unit of the paragraph, with a margin box
  that takes the line the way a word does: `margin` is around it, the line is as
  tall as it needs, and the text around it wraps before and after it. An `inline-*`
  child with no text around it still sits on a line, with the strut of the
  container's font: a lone 30px box is 30px plus the descender gap tall, as in a
  browser. Where the parent lays out items (a `flex` or `grid` container, `inline-flex` and
  `inline-grid` included) or the child is `position: absolute` or `fixed`, `display` is
  blockified as CSS Display 3 says: `inline-block` is `block`, `inline-flex` is `flex`,
  `inline-grid` is `grid`, `inline-table` is `table`. A table or an `inline-table` that is a child of a table, row
  group or row is not a part of it: it is content of a cell, which an anonymous cell wraps.
- **Width.** `width: auto` is shrink-to-fit: the content's width, but at most the
  width the paragraph is laid out in and at least its min-content width. A `width`
  in `%` (or a `calc()` with one) is of the paragraph's width, and a percentage on a
  child of an `auto` box is of the width the box came to. A `minWidth` or `maxWidth` in `%`
  is of the paragraph's width too, and `width: 'fit-content'` under a `maxWidth: '50%'` hugs
  its content up to half of it. `margin` in `%` is of the paragraph's
  width as well, and an `auto` margin is 0.
- **Relative position.** `position: relative` moves the box by `left` or `right` and `top` or `bottom`, and
  nothing else on the line moves with it. A percentage `left` or `right` is of the width of the block
  that holds the line, and a `top` or `bottom` of its height when that is definite (a `height`, a
  percentage of one that is, a flex item the container sizes) and `auto` otherwise, as in a browser.
- **Baseline.** An `inline-block` sits on the baseline of the last line box of its
  in-flow content, or on its bottom margin edge when it has none or its `overflow` is
  `hidden`, `scroll` or `auto` (`clip` keeps the baseline); a block child with such an `overflow` that ends its
  content gives the bottom of its margin box, not the line in it. An `inline-flex` or `inline-grid` sits on the first
  baseline of its container: the first item's (in `order`), the first line of its text
  or, for an item with no text, the bottom of its border box; with no items, the bottom margin edge. A box that
  scrolls (`overflow` other than `visible` and `clip`) gives the baseline of its content kept between the top and the
  bottom of its border box, to a table cell, a flex or grid row, a block or an `inline-flex` around it, so a 10px box
  with a 20px line in it has the baseline 10. An `inline-table`
  sits on the first baseline of its table: that of its first row (below the captions above it, the border, the padding and the
  spacing), or, when none of its cells is on the baseline, as far above the bottom of that row as the least padding and
  border below the content of its cells (the top of a row without cells). Absolutely positioned
  content has no baseline, and a box inside another atomic inline is its own.
- **It is an element.** `getBoundingClientRect()`, `onLayout`, `ResizeObserver` and
  `IntersectionObserver` report its border box (with the fraction of its place in the line, as Chrome keeps
  it; it is painted at the device pixel that place rounds half up to), pointer events, `hover` and `active`
  styles and hit testing see it where it is painted (the span around it is its parent for events and
  `:hover`), it takes `tabIndex`, focus and `focusVisible`, `scrollIntoView` scrolls
  to it, its text is selected, copied and found by `highlight`, `transition`, `animate` and
  `motion` run on it, and `display: 'none'` removes it. Order, `key`s and reordering are the
  tree's.
- **Text decoration and colour.** A `textDecoration` of the container or of a span around the box
  is not drawn under it or into it, as in CSS. It inherits the text style of the boxes around it (`color`, `fontSize`,
  `fontFamily`, `lineHeight`...) like any child.

#### Vertical alignment

`verticalAlign` places an inline box on its line, on a `<span>` or on an atomic
inline: `baseline` (the default), `sub` and `super` (lowered by a fifth of the
font size of the box around it plus 1px, raised by a third plus 1px, as Chrome does),
`text-top` and `text-bottom` (the top and bottom of the content area of the font of the
box around it), `middle` (half the x-height of that font above its baseline), `top` and `bottom` (the top and bottom
of the line box, which grows to hold the box), a length (raises the box by it, a negative one lowers it) and a percentage
(of the box's own `lineHeight`, which an `inline-block` inherits from the boxes around it
like any text style). A nested box is aligned to the box around it, and the shifts add up. A line is as tall as
CSS 10.8 makes it: the container's strut and every box on the baseline around the shared
baseline, then the `top` and `bottom` ones. A span has its strut (its font's ascent and descent with the
half-leading of its `lineHeight`) in every line it has something on, whatever it holds: a span with a
`lineHeight` of its own around nothing but a box makes the line as tall as that strut. The bounds, the background, the border and the
outline of a span that is raised or lowered move with its text. `verticalAlign` on a table cell is
the alignment of the cell in its row (`baseline`, `top`, `middle`, `bottom`, see [Tables](#tables)), and an
`inline-table` is aligned on its line by its own `verticalAlign` like any other atomic inline.

#### Fractions of a pixel

- A text is as wide as its advance up to 1/64 of a device pixel (1/128 px at 2x), as in Chrome, and boxes are laid out in
  fractions of a pixel: a length you write keeps its fraction, cut toward zero to 1/64 of a device pixel as
  Chrome's `LayoutUnit` cuts it (`100.4px` is `100.390625`, `-10.01px` is `-10` at 1x and `-10.0078125` at 2x, and the
  result of a `calc()` is cut, not its terms). The edges of a box snap, half up, to the device pixel it is painted on, and a box with a size is
  never snapped to none, so `33.3px`, `33.3px` and `33.4px` side by side paint 33, 34 and 33 pixels with no gap, and a
  border width is snapped as a border width (floored to whole device pixels, a width under one is one pixel). Painted
  positions are snapped but `getBoundingClientRect` is not, it reports the layout in 1/64 of a device pixel as Chrome
  does. A percentage is cut the same way wherever layout resolves it, tables included (`25%` of 101.296875 is
  25.3125), a flex item's share of the free space is rounded to that unit the way Chrome rounds it, and so is the
  height of a table shared out over its rows and row groups (each share cut, the last row taking what the cuts
  leave). A percentage `top` or `bottom` of a relatively positioned box is of the height of its container, and `auto`
  when that height is not known before the content is laid out (an auto height, a `min-height`: a child's percentage
  `height` is `auto` there too). The width of `fr` tracks is cut to 1/64 with the fraction carried to the next
  track (`250.3px minmax(10%, 1fr) 1fr`, three `1fr` of a width that does not divide), free space is halved and
  divided in 1/64 cut toward zero (`justify-content`, `align-items`, `align-content`, a table cell's `verticalAlign`,
  auto margins, a centred absolute child), and a flex container gives the remainder of `space-between`, `space-around`,
  `space-evenly` and a stretched `align-content` to its lines and items one 64th at a time, as Chrome does, where a grid
  drops it.

#### Atomic inlines: selection, queries and deviations

Where atomic inlines differ from Chrome (an absolute descendant is positioned against the box, a percentage `height` inside it is `auto`, `textOverflow` and `lineClamp` ignore a paragraph with one in it, a span holding only atomics reports its line box, a match cannot cross the box): [deviations](./fork/deviations.md#text).

- The text in an atomic inline is a text of its own for [selection](#text-selection) and [search](#text-highlighting-and-search),
  and it falls where the box sits in the paragraph, as in a browser: a drag across the box selects the text
  before it, the box's text and the text after it, in that order; the copied text reads `a b c` for
  `a <box>b</box> c` (the placeholder is left out, and the text of a block in the box starts a line of its own,
  as the DOM does); and the matches of a `highlight` are numbered in the same order.
- An `inline-block`, `inline-flex` or `inline-grid` box is a [query container](#container-queries) like any other box (`containerType` on it works, and an
  `inline-size` one without a `width` is as wide as its padding and border), and the boxes inside it or inside a
  container around its paragraph read `@container` blocks and `cq` units in the frame that lays them out. Hovering
  or pressing something in it restyles the `hasHover` and `hasActive` of its ancestors, the paragraph's element
  and its own `has*` styles included.

## Text input

`<input>` and `<textarea>` use GPUI's platform input handler. They support a
native caret, text selection, IME composition, clipboard actions, undo/redo,
grapheme-safe deletion and mouse positioning.

```tsx
<textarea
  value={draft}
  placeholder="Ask anything"
  minRows={1}
  maxRows={8}
  onChange={(event) => setDraft(event.value ?? '')}
/>

<textarea
  value={draft}
  onChange={(event) => setDraft(event.value ?? '')}
  onKeyDown={(event) => {
    if (event.key !== 'Enter' || event.modifiers?.shift) return
    event.preventDefault() // no newline
    send(draft)
  }}
/>
```

`Enter` inserts a newline in a `<textarea>`; to send on Enter instead, handle it
in `onKeyDown` and call `preventDefault()`, as above. Enter in an `<input>`
submits its [form](#forms), if it has one and no other `<input>` shares it. There is no `onSubmit` on `<input>`
or `<textarea>`. The editor updates natively first, then
reports the complete value through `input` (React's `onChange`, Solid's `onInput`); `change` is the commit, on blur
and on Enter in an `<input>` (see [The input and change events](#the-input-and-change-events)).
`value` changes can replace the native content, but keeping the same prop value
does not reject an edit like a browser-controlled input.

The focused caret stays solid during edits and then blinks every 500ms while
idle. The window blinks it, with no frame of the page. On macOS the caret is a layer
that the system's compositor animates (a blink costs no GPU work and no JS wake)
unless the window has a native view (`<webview>`, `<nativeview>`), the caret is in an
effect group (an opacity below 1 always makes one), a text clip or under a transform
beyond a translation (a translate keeps it on the layer), a rounded
corner of its clip cuts it, or something drawn after it overlaps it. Whatever is
drawn after it counts by its reach: a box, a native view, and an effect group (an
`opacity` below 1 or a `filter` that makes one) by its clip grown by what its
filters spread, so an unrelated group elsewhere on the page keeps it on the layer and
one whose blur reaches it does not. A box with no background (a bordered input draws
its border after its text, over its whole box) is taken by its border alone, not by its box:
the border takes the caret off the layer only where the caret crosses its inner edge or reaches into
the square a rounded inner corner leaves; a caret that rests against the inner edge stays on it. Off the layer, the window draws a caret under a
transform beyond a translation or something that overlaps it lit or dark with a present of its
own that draws nothing else. Only a caret in an effect group, a text clip or a window
with a native view is repainted by the page at each phase (a tick that repaints only
the input, and only when the caret changes phase, so a tick of an animation
elsewhere leaves the caret as it was painted, as Chrome does). A caret the window
blinked and then stopped blinking (a native view mounts, or an ancestor gains an
opacity) is handed to the page with one frame, after which it blinks that way. A blur, an inactive window and a
caret that cannot be seen (scrolled out of its scroller, or outside the window or a clip)
show no caret and ask for no frame; the field still takes text there. Override its colour through the
shared native theme:

```tsx
<input theme={{ caret: '#22c55e' }} />
```

When the clipboard has no text, `Cmd+V` or `Ctrl+V` continues to `onKeyDown`
instead of disappearing inside the editor. Applications can then handle an
image-only or file-only clipboard themselves. Copied files also propagate even
when the operating system includes their paths as fallback text. Mixed text and
image clipboard content still pastes its text.

**`fontSize` and `lineHeight`** in `style` size each row. Without `lineHeight`,
the row is `normal`, the height of the font (see [Line height](#line-height)), so a
larger `fontSize` grows the box.
Pass `lineHeight` to set the row (`1.4` times the font size, or a length like
`"20px"`). `minRows` and `maxRows` multiply
that height. An explicit `height` still overrides both.

```tsx
<textarea
  value={draft}
  minRows={1}
  maxRows={8}
  style={{ fontSize: 14, lineHeight: "20px" }}
  onChange={(event) => setDraft(event.value ?? '')}
/>
```

### Selection, `disabled`, `type` and `maxLength`

A ref to an `<input>` or `<textarea>` has the DOM selection API. Offsets are
UTF-16 code units, and the getters are synchronous.

```tsx
const ref = useRef<TextControlInstance>(null) // Solid: a HostElement

<input ref={ref} value={value} onFocus={() => ref.current?.select()} />

ref.current.setSelectionRange(1, 4, 'backward') // direction: 'forward' | 'backward' | 'none'
ref.current.selectionStart // 1
ref.current.selectionEnd // 4
ref.current.selectionDirection // 'backward'
```

On an element that is not mounted (one made by `document.createElement`, a ref before it is inserted, or one that no window holds), `select()`, `setSelectionRange()` and the three getters do not throw: they answer from a selection kept on the element and measured against its text, with no native read. A caret nobody placed is at the end of a text assigned to `value` and at the start otherwise. That selection is dropped when the element mounts, since native holds it from then, and is not brought back when the element is released again. A React element made by `document.createElement` has these members from the start, as a Solid one does; one JSX makes has them once its ref is handed out. The rest of the members of an element in no window are in [An element in no window](#an-element-in-no-window).

`selectionStart`, `selectionEnd` and `selectionDirection` are writable, as in the DOM, on a mounted control and on one in no window: each is one `setSelectionRange()` that keeps the other two (`selectionStart = n` is `setSelectionRange(n, max(n, selectionEnd), selectionDirection)`, `selectionEnd = n` is `setSelectionRange(min(selectionStart, n), n, selectionDirection)`), and writing one on an `<input>` of a type with no selection throws `InvalidStateError`.

`select()` selects all the text and `setSelectionRange(start, end)` clamps both
ends to the text; an `end` at or before `start` collapses the selection to
`end`. Neither moves focus. A selection made from code reports
`selectionDirection` `'none'` until the user changes it, and so does Select All
(`Cmd+A`, triple click). A call right after a
controlled `value` update sees the new value, even before the next frame.
Select-on-focus works with `onFocus`, for keyboard focus and for a click.

An `<input>` whose type the selection API does not apply to (anything but `text`, `search`, `url`, `tel` and `password`, so `email` and `number` too) has no
selection, as in the DOM (the `type` is read trimmed and lowercased, and an unknown keyword is `text`): `selectionStart`, `selectionEnd` and `selectionDirection` are
`null` and `setSelectionRange()` throws `InvalidStateError`. `select()` is a separate
question, as in the DOM: it selects all the text of every type but `hidden`, `checkbox`, `radio`, `range` and the buttons
(`button`, `submit`, `reset`, `image`), so `<input type="number" onFocus={(e) => e.currentTarget.select()}>` works
although it has no `selectionStart`. A
library that asks whether an element is a native text input by `selectionStart != null`
(Base UI's composite lists do, on every item that takes focus) gets `false` for a radio.

`disabled` works like the DOM. The control is not focusable and not a tab stop,
a click does not focus it, and focus leaves it when it becomes disabled. It
shows no caret, takes no editing, and gets no `click` or `keydown` events. Its
text is painted in the theme's muted colour (`theme.textMuted`), and it is
reported as disabled to assistive technology. The `disabled` and `enabled`
[state styles](#form-control-state-disabled-enabled) follow it.

`type` on an `<input>` is `'text'` (the default), `'password'`, `'number'`,
`'email'`, `'search'`, `'tel'`, `'url'`, `'checkbox'`, `'radio'`, `'hidden'` or `'range'`
(see [Checkbox, radio and hidden inputs](#checkbox-radio-and-hidden-inputs) and
[Range inputs](#range-inputs)); an
unknown value is `'text'`. `type` on a `<textarea>` is ignored.

- `'password'` paints one bullet per character. `input` and `value` carry
  the real text. Copy and cut do nothing, double click selects all, and the
  value is not exposed to assistive technology (the role is `PasswordInput`).
- `'number'` makes `ArrowUp` and `ArrowDown` step the value by `step` (default
  1), clamped to `min` and `max`, and report it through `input` and then `change`
  (a step commits itself, as in Chrome). Text that is not a number steps from 0.
  Typing is not restricted and `input` reports the raw text, so `'1e'` stays `'1e'`. There is no spinner. `min`,
  `max` and `step` are ignored for other types. It is exposed to assistive
  technology as a spin button with its numeric value, `min`, `max` and `step`.
- `'search'` is exposed to assistive technology as a search field.
- `'email'`, `'tel'` and `'url'` behave as `'text'`.

`defaultValue` (and the `value` attribute, `setAttribute('value', text)`) is the text of a text control that was never given a `value` and has not been edited by the user: it
follows the default while the control is clean and stops at the first user edit or `value` write, as the DOM's dirty value flag does. A write to `value`, `checked` or `indeterminate` (or `textarea.value`) before the element is mounted, as a library does on an element it made with `document.createElement` and configures before inserting it, is the control's own state, as a write after the mount is: reading it back before the mount gives it, and it changes no attribute and not `defaultValue` or `defaultChecked`, so `getAttribute`, `[checked]` and `[value]` selectors and a `MutationObserver` see nothing of it, and a later `setAttribute('value', …)` changes the default under it (the write set the dirty flag). It is written to the control as the same assignment when the element mounts, so a range sanitizes it then. A checkbox, radio, hidden, submit, button, reset or image `value` is its attribute, so a write to that is the attribute's. `stepUp()` and `stepDown()` still need a mounted element. A number is its JavaScript text, as in React DOM: `defaultValue={5}` and `value={5}` are `"5"`. `input.defaultValue` and `textarea.defaultValue` read and write that default: for an `<input>` it is the `value` attribute (`""` without one) and an assignment is `setAttribute('value', text)`, so `getAttribute`, a `[value]` selector and a `MutationObserver` see it; for a `<textarea>` it is its default text. Another element has no `defaultValue`. `input.placeholder` and `textarea.placeholder` reflect the `placeholder` attribute (`""` without one, and an assignment writes it, so `getAttribute` sees it); another element has no `placeholder` member.

`maxLength` cuts what the user types or pastes so the text stays within that
many UTF-16 code units. A `value` set from code is kept whole even when it is
longer; the user can then only delete. An edit with no room for what it inserts
is rejected whole, so typing over a selection in a value that is already too
long leaves the text and the selection as they were.

### Checkbox, radio and hidden inputs

`<input type="checkbox">`, `<input type="radio">` and `<input type="hidden">` work as in HTML, so
`@base-ui/react`'s Checkbox, Switch and Radio, which render a `<span role="checkbox">` beside a visually
hidden `<input>` and click it, run unchanged. A change of `type` builds the other control and keeps the props.

- **A checkbox and a radio are a box with nothing painted in it:** `display: inline-block`, 13 by 13 px, with
  the margin Chrome gives them (`3px 3px 3px 4px`, a radio `3px 3px 0 5px`). Style it, or hide it and draw
  your own, as Base UI does. See [deviations](./fork/deviations.md#checkbox-radio-and-hidden-inputs).
- **State.** `checked` sets the checkedness each time its value is written (as React DOM sets the property),
  and makes it dirty. `defaultChecked` sets it only while it is not dirty: a write to `checked` or a user's
  toggle makes it dirty. `defaultChecked` is the `checked` attribute, and assigning it is `setAttribute('checked', '')`
  (`removeAttribute('checked')` for a falsy value): `getAttribute('checked')`, a `[checked]` selector and a
  `MutationObserver` see it, and it works on an element that is not mounted. `indeterminate` is a property only (no attribute); a user's toggle clears it.
  `value` is the form value and defaults to `"on"`. A ref to the element has them as properties:

  ```tsx
  ref.current.checked           // live: a click, a prop or an assignment changed it
  ref.current.defaultChecked
  ref.current.indeterminate = true
  ref.current.value             // "on"; for a text input, its text
  ```

  Reading `checked` and writing any of them send the pending changes to native first, so they are never stale.
  Another element has none of these properties, and an assignment makes an own property, as in the DOM.
- **Activation.** A click, Space on the focused control (on key up, like a button), `element.click()` and a
  `click` an app dispatches at the element (`new PointerEvent('click', …)`) activate it, and a click on its
  `<label>` does once. A disabled or `inert` control does nothing. Before the click's listeners run the control
  is toggled (a radio becomes checked and unchecks its group), so a click handler reads the new `checked`.
  If a listener cancels the click, the control is put back. Otherwise `input` and then `change` fire,
  bubbling and not cancelable, after the click. A radio that was checked fires nothing. A radio's group is the radios
  with the same non-empty `name` in the same form, or in the same tree when they have no form.
  Arrow keys do not move between the radios of a group.
- **Events.** `onInput` (or `addEventListener('input')`) and `onChange` (`'change'`) each fire once per toggle, `input`
  first. In React `onChange` of a checkbox or radio is its `change`, as in React DOM, where a text control's is its
  `input`: see [The input and change events](#the-input-and-change-events).
- **Controlled.** In React a control with a `checked` prop goes back to that prop after the `change` handlers have
  run and their update was flushed, as React DOM restores a controlled input (`restoreControlledState`), so a handler
  that does not take the new value leaves the control as it was, and so does one that is not there. **In Solid it
  does not**: a `checked` prop is written when the signal changes and never again, so the user's click stays, as it
  does in Solid on the web. A write from code (`ref.current.checked = true`) is the control's own state and no prop,
  so it is not what a controlled control goes back to, and a click toggles it from there.
- **Forms.** A checkbox or radio is in `formData` under its `name` and `value` only while it is checked; a
  `required` checkbox must be checked, and a `required` radio needs one of its group checked. A hidden input
  submits its `value`, which is how Base UI submits the unchecked value of a checkbox. Neither blocks implicit
  submission. `formData` is in document order.
- **Hidden** builds no box (`display: none`) and takes no focus, and it has no accessibility node.
- **Accessibility, focus and selectors.** The role is `checkbox` or `radio`, with the toggled state (`mixed` for an
  indeterminate checkbox; an explicit `aria-checked` wins). Both are tab stops unless disabled, and a click
  focuses them without `:focus-visible`. `:checked` and `:indeterminate` read the live state.

### Range inputs

`<input type="range">` is a slider control with the DOM's value rules and keys, so `@base-ui/react`'s Slider, whose
thumb renders one, runs unchanged. It is a focusable box (`display: inline-block`, 129 by 16 px, `2px` margin, as in
Chrome) with the `slider` role and **nothing painted in it, and no pointer dragging**: a Slider draws its own track
and thumb and moves its value from the pointer events it hears itself. See
[deviations](./fork/deviations.md#range-inputs).

- **Value.** `min`, `max` and `step` default to 0, 100 and 1; `step="any"` does not snap. A `max` below `min` is
  `min`. The value is clamped to `[min, max]` and snapped to the nearest step counted from `min` (not past `max`),
  and when there is none, or it is not a number, it is the midpoint. It is sanitized when read, so a new limit
  sanitizes it again. `value` (a number or a numeric string) sets it each time the prop is written, `defaultValue`
  is what it is while `value` was never written.
- **Properties.** An `<input>` ref has `value` (the sanitized text, `"50"`), `valueAsNumber` (for `number` as well; `NaN`
  for another type), `min`, `max` and `step` (the props as text, `""` when absent), and `stepUp(count = 1)` and
  `stepDown(count = 1)`, which clamp and snap and throw an `InvalidStateError` for `step="any"`. Writing any of them
  fires no event.

  ```tsx
  ref.current.value = "70"        // sanitized; no event
  ref.current.valueAsNumber       // 70
  ref.current.stepUp(2)           // 72 for step 1
  ```
- **Keys.** While it has focus and a `keydown` was not canceled, `ArrowRight` and `ArrowUp` add a `step`,
  `ArrowLeft` and `ArrowDown` take one, `PageUp` and `PageDown` move by the larger of a step and a tenth of
  the range, `Home` goes to `min` and `End` to `max`. With `step="any"` a step is a hundredth of the range. Each
  key that moves the value fires `input` and then `change` (bubbling, not cancelable, `value` set), as Chrome does for the keyboard; a key
  that leaves the value where it was fires nothing. With Ctrl, Alt or Cmd held, or when disabled, the key does nothing. The keys do not scroll
  a scroller around the control.
- **Events.** In React `onChange` is the `input` event, once per step, as it is for a text control, and
  `event.currentTarget.valueAsNumber` reads the new value. In Solid `onInput` is `input` and `onChange` is `change`.
- **Controlled.** In React a control with a `value` prop goes back to that prop after the `input` handlers have run and
  their update was flushed, as React DOM restores a controlled input. In Solid it does not, as on the web. A write from
  code (`value`, `valueAsNumber`, `stepUp()`, `stepDown()`) is the control's own value and no prop, so the keys move it
  on from there and a restore does not go back to it.
- **Forms.** A range is in `formData` under its `name` and its sanitized value (not when disabled or nameless), and does
  not block implicit submission.
- **Accessibility and focus.** The role is `slider`, with the value, `min`, `max` and `step` as the numeric value, minimum,
  maximum and step (an explicit `aria-valuenow`, `aria-valuemin` or `aria-valuemax` wins). It is a tab stop unless disabled.
  `:in-range` and `:out-of-range` are not supported.

### Scrollbars

Every container with scrollable `overflow` (`"scroll"` or `"auto"`), and every `<virtual-list>`,
gets a macOS-style scrollbar, in whichever style the system's "Show scroll bars" setting asks
for. macOS also switches to the second style while a mouse is attached, as a browser's bars do.

**Automatically or When scrolling** (overlay bars). The bar is hidden at rest and appears when the
scroll offset changes for any reason (the wheel, `scrollTo`, a key, a drag). It fades out after
about a second without movement, over 200 ms. While the pointer is over the bar it stays, a faint
track shows behind it, and the thumb thickens from 7 to 11 px over 150 ms. The bar is an overlay:
it takes no layout space and never changes what the container can scroll.

**Always** (classic bars). The bar is always there, a solid track and a thumb that neither fades nor
thickens, in a 15 px gutter (11 with `scrollbarWidth: "thin"`) that the container reserves out of its
own box, as in a browser. `clientWidth` and `clientHeight`, the content box that percentages and
`flex` lay children out in, and the range that `scrollIntoView` and the scrolling keys work against
all shrink by the gutter, while `getBoundingClientRect` still reports the border box. The vertical
bar takes width and the horizontal bar takes height, and the corner is filled when both show.
`overflow: "scroll"` always reserves its gutter and shows an empty track when nothing scrolls;
`overflow: "auto"` reserves it once the content scrolls, in the frame the content starts to scroll
(the frame is built again with the gutter before it is shown, as a browser lays out again when a bar appears).
`scrollbarWidth: "none"` takes no room. A `<virtual-list>` cannot give up room: its classic bar is
always visible but sits over its rows. The setting is read when the window is built and again when
it changes. Under test the window starts with overlay bars regardless of the machine, and
`TestRenderer.setScrollbarStyle("classic")` switches it (`"overlay"` switches back).

On both styles the thumb drags, and that scrolls the container and fires `onScroll`. Pressing the
track pages toward the pointer, by 90% of the viewport. The bar's hitbox exists only where a bar is
visible, so an overlay bar at rest blocks nothing under the edge. The bar sits on the right edge,
and the bottom for sideways scrolling.

Two CSS properties style it:

```tsx
<div style={{ height: 300, overflow: 'auto', scrollbarWidth: 'thin', scrollbarColor: '#8888 #0001' }}>
  {rows}
</div>
```

| Property | |
|---|---|
| `scrollbarWidth` | `"auto"` (default; overlay: 7 px, 11 under the pointer; classic: a 15 px gutter), `"thin"` (overlay: 4 px, 7 under the pointer; classic: an 11 px gutter), or `"none"`, which draws no bar, takes no room and leaves the container scrollable. |
| `scrollbarColor` | `"auto"` (default), or `"<thumb> <track>"`: two CSS colours, the thumb and the track (faint under the pointer on an overlay bar, solid on a classic one). A value that is not two colours is ignored, as in CSS. |

By default the thumb is 50% black on a light window and 50% white on a dark one, following the
system appearance, and a classic track is a solid light or dark grey. A list's bar comes from the heights the list has measured (and
`estimatedItemHeight` for rows it has not reached), the same totals it scrolls by, so its length
settles as rows are measured. `padding` on a `<virtual-list>` insets its rows on all four sides,
and the bar stays at the list's own edge.

`scrollbarWidth` used to be a number of pixels and `scrollbarColor` a single thumb colour that
turned the bar on. Both are replaced by the CSS forms above, and the bar is on by default.

### Give memory back when idle

A JavaScript engine collects on allocation pressure, so after a burst of work
(the first mount, opening a large screen) the heap stays at its peak until the
next burst. `collectGarbageWhenIdle()` runs one full collection once the app has
stopped committing for a while, then waits for the next burst.

```tsx
import { collectGarbageWhenIdle } from '@ghia/react'

const stop = collectGarbageWhenIdle() // checks every 5s, collects after two quiet checks
```

It uses `Bun.gc(true)`, or `gc()` where Node runs with `--expose-gc`, and does
nothing in a runtime that has neither. Quiet means no mutation batch reached a
renderer and the process is under half a core. The batch count decides, not CPU
alone, because a focused text field in a window that cannot blink its caret by itself
redraws it twice a second. Pass `activity`, `collect`, `checkMs`, `quietChecks` or
`busyCpu` to change what it watches or how often.

### Input in a search pill

`<input>` has **no default inner padding** and paints text at the top of its
box. A single-line input vertically centers its text when given extra height.
Set `padding` on the input style or on a parent wrapper. When the input has
`borderRadius`, text clips to the rounded shape automatically.

```tsx
<div style={{
  display: 'flex',
  flexDirection: 'row',
  alignItems: 'center',
  height: 32,
  paddingLeft: 10,
  paddingRight: 4,
  borderRadius: 16,
  backgroundColor: '#1a1a22',
  borderWidth: 1,
  borderStyle: 'solid',
  borderColor: '#ffffff14',
}}>
  <input
    value={query}
    onChange={(e) => setQuery(e.value ?? '')}
    style={{ flexGrow: 1, minWidth: 0, fontSize: 13, color: '#e8e8ed' }}
  />
</div>
```

## Accessibility

GPUI talks to the **macOS AX tree**, Windows UIA, and Linux AT-SPI through
AccessKit. Ghia maps React props onto that API. A node is in the tree only
when it has **both** a GPUI id (always set) and a **role**.

Prop names match React DOM. Role **values** are ARIA tokens, not AccessKit
PascalCase. `"none"` and `"presentation"` produce no node.

```tsx
<div
  id="notes.delete"
  role="button"
  aria-label="Delete note"
  aria-description="Removes this note"
  onClick={remove}
>
  Delete
</div>
```

`id` is the DOM `id`. It becomes the node's author id (`AXIdentifier` / UIA
AutomationId), and it is what `htmlFor` and the id-reference props below
resolve against. It replaces the old gpuix-only `aria-id`, which is gone.

Any `aria-*` prop is accepted. Booleans may be written as `true` or `"true"`;
a value the attribute does not allow is ignored. These map to AccessKit:

| Prop | AccessKit |
| ---- | --------- |
| `aria-label`, `aria-description`, `aria-placeholder` | label, description, placeholder |
| `aria-valuetext` | string value |
| `aria-valuenow`, `aria-valuemin`, `aria-valuemax` | numeric value, min, max |
| `aria-checked`, `aria-pressed` | toggled (`true`, `false`, `"mixed"`) |
| `aria-expanded`, `aria-selected` | expanded, selected |
| `aria-disabled`, `aria-required`, `aria-readonly`, `aria-multiselectable`, `aria-busy`, `aria-atomic`, `aria-modal` | the matching flag |
| `aria-hidden` | hidden: the element and its subtree leave the tree; `inert` does the same |
| `aria-invalid`, `aria-live`, `aria-current`, `aria-haspopup`, `aria-orientation`, `aria-sort`, `aria-autocomplete` | the matching enum |
| `aria-multiline` | `role="textbox"` becomes a multiline text input |
| `aria-level`, `aria-posinset`, `aria-setsize` | level, position in set, size of set |
| `aria-rowindex`, `aria-colindex`, `aria-rowcount`, `aria-colcount`, `aria-rowspan`, `aria-colspan` | the matching table property, passed through unchanged |
| `aria-rowindextext`, `aria-colindextext`, `aria-roledescription`, `aria-keyshortcuts`, `aria-braillelabel`, `aria-brailleroledescription` | the matching string |
| `aria-labelledby`, `aria-describedby`, `aria-controls`, `aria-owns`, `aria-details`, `aria-flowto`, `aria-errormessage`, `aria-activedescendant` | relations, see below |

`aria-relevant`, `aria-grabbed` and `aria-dropeffect` are accepted and ignored:
AccessKit has no equivalent.

The relation props hold element `id`s, space-separated (`aria-errormessage` and
`aria-activedescendant` take one). They resolve against the DOM `id` of nodes
in the accessibility tree, after the whole frame is built, so the target may
come later in the tree. An `id` that matches no element is dropped. A role-less
element that one of these props names gets a `group` node so it can be the
target, named by its text content, as the DOM names an element from content.
`aria-activedescendant` on a focused container also reports the target as the
focused node. `aria-hidden` on an element with no role still works: the element
gets a hidden `group` node to carry it.

### Text in the accessibility tree

A paragraph is not an element, so the element that holds it reads it. A host
element whose content is one paragraph (strings and `<span>`s, nothing else) has
that text, and is a `Label` when it has no role of its own: the text is its value
(`aria-valuetext` overrides it), and so it is for any role ARIA does not name from
content (`list`, `region`, `group`, `form`). With a role it does name from content
(button, link, heading, checkbox, radio, switch, menu item, tab, option, tree item,
cell, row, tooltip) the text is its name, as the DOM names a button, link or heading
from its content, unless the author named it with `aria-label`, `aria-labelledby` or
a `<label>`. `<div>Saved</div>` is read as "Saved"; a `role="button"` div with the
same content is a button named "Saved"; `<div role="list">Items</div>` is a list
whose value is "Items"; `<div aria-label="silent">Hello</div>` is a `Label` named
"silent" whose value is "Hello".

```tsx
<div>Saved <span style={{ fontWeight: 700 }}>3 files</span></div> // Label "Saved 3 files"
```

While a screen reader is running, a container with a paragraph beside block
children gives each paragraph a `Label` node of its own, in document order, so the
text between two blocks is read too. With no screen reader the tree does not hold
them and a frame costs nothing for it. Inside a
[`contentVisibility`](#skipping-content-with-contentvisibility) subtree that is
skipped they are there too, as Chrome has them.

### `<label>`

`<label htmlFor="email">` names the `<input>` or `<textarea>` whose `id` is
`"email"`. `<label for="email">` (the attribute's own name, which Solid's JSX writes, and
which React DOM sets in a browser for a label written with it) names the same control: both
adapters set it as `htmlFor`, and `for` is a prop of `<label>` in Solid's JSX types only, not
React's (React's types reject it; an untyped spread or a library's JSX can still write it). Without `htmlFor`, the
label names the first `<input>` or `<textarea>` inside it. The control's accessible name comes from the label
(AccessKit `labelled_by`), unless the control has its own `aria-label` or
`aria-labelledby`. A control can have several labels. Clicking a label focuses
its control and dispatches a `click` on it (same position and `detail`, bubbling
along the control's own path), like the DOM. The nearest label on the click's
path is the one that activates, so a click inside a nested label reaches only
the inner label's control. Nothing happens when the click lands on the control
itself or inside it, on other interactive content inside the label (`input`,
`textarea`, `select`, `button`), when a handler cancelled the label's `click` with
`preventDefault()`, when the press began elsewhere than where the release
landed (the click then targets a common ancestor, which has no label in its
path), or when the control is `disabled` or `inert`. `label.click()` on a ref and
the VoiceOver Press on a label activate its control the same way. `preventDefault()` is known
on macOS and in the test renderer; on Windows and Linux the event is queued, so
a label always activates its control there.

```tsx
<label htmlFor="email">Email</label>
<input id="email" value={email} onChange={onChange} />
```

Native defaults, so common elements are not silent:

| Element       | Default role            | Name / value                         |
| ------------- | ----------------------- | ------------------------------------ |
| content of one paragraph | `Label` | the text as `aria-valuetext` |
| `<input>`     | `TextInput`             | `value` and `placeholder`            |
| `<textarea>`  | `MultilineTextInput`    | `value` and `placeholder`            |
| `<img>`       | `Image`                 | `alt` as `aria-label`                |
| `<label>`     | `Label`                 | its text as `aria-valuetext`         |
| `<form>`      | `Form`                  |                                      |

The [HTML tags](#html-tags) have their implicit roles too: `<button>` is a `button`, `<a href>` a `link`, `<h1>` to `<h6>` a `heading` with `aria-level`, and so on down that table.
An explicit `role` wins over those defaults. A clickable `div` is **not** a
button until you set `role="button"` (a `<button>` is one). `onClick` registers AccessKit `Click`,
so VoiceOver Press fires the same JS `click` handler, as a DOM click no pointer
made: see [Click without a pointer](#click-without-a-pointer).

The browser / wasm renderer has no AccessKit adapter. These props are
no-ops there.

## Forms

`<form>` groups `<input>` and `<textarea>` controls and `<button>`s and submits them together.
A control belongs to its nearest `form` ancestor, wherever it sits below it.
`name` is the key a control is submitted under, and `required` stops the
submission while the control is empty.

```tsx
<form
  onSubmit={(event) => {
    // A real FormData: [["email", "a@b.c"], ["notes", "hi"]]
    save(Object.fromEntries(event.formData))
  }}
>
  <input name="email" required />
  <textarea name="notes" />
  <button type="submit">Save</button>
</form>
```

- **`<button type>`.** A click on a `<button>` in a form submits it when its
  `type` is `"submit"`, missing, or a value HTML does not know; `"button"` does
  nothing, and so does `"reset"`, because Ghia does not reset controls. The
  click is the default action of a `click` no handler cancelled
  (`preventDefault()` on it stops the submission), whether it came from the
  pointer, Enter or Space on the focused button, `click()`, the VoiceOver Press
  or a [`<label>`](#label) of the button. A disabled button does not submit. The
  submit button is the nearest `<button>` on the path of the click, so a click on
  an element inside it counts. Only `<button>` is a submitter: `<input
  type="submit">` does not exist.
- **Implicit submission.** Enter in an `<input>` follows HTML's rule. A form with
  a submit button has a default button, the first one in document order, and
  Enter gives it a `click`: the form is submitted with that button as the
  `submitter`, and nothing happens at all if the button is disabled. This holds
  however many `<input>`s the form has. A form with no submit button submits on
  Enter only when it has at most one `<input>` (a `type="button"` or `"reset"`
  button is not a submit button): a form with two or more does not, whether they
  are disabled, read-only or of any `type`, and a nested form's inputs do not
  count. Call `requestSubmit()` for those. A `keydown` handler that calls
  `preventDefault()` stops it. A `<textarea>` does not count, and Enter in it
  always inserts a newline.
- **Validation.** Each `required` control with an empty value gets a
  non-bubbling, cancelable `invalid` event (`onInvalid`), and so does every
  radio of a group in which any radio is `required` while none is checked. The
  first one whose handlers did not call `preventDefault()` takes focus, and the form
  is not submitted. A `disabled` or `readOnly` control is not validated.
- **Constraint validation API.** An `<input>` and a `<textarea>` have `required`, `name`
  and `form` (the `<form>` named by its `form` attribute, if there is one with that `id`,
  else the `<form>` it is in, or `null`), `willValidate` (`false` while disabled,
  read-only or of a type that holds no value: `hidden`, `button`, `submit`, `reset`,
  `image`), `validity`, `validationMessage`, `setCustomValidity(message)`, `checkValidity()`
  and `reportValidity()`. `validity.valueMissing` is the condition the form check above
  uses (a text control with no text, a checkbox that is not checked, and every radio of a
  group with a `required` radio while none is checked; a radio group is the radios with
  one `name` in one form, or in no form, of one tree (a window, or a detached tree: a
  detached `required` radio is missing too), and a `form` attribute puts a radio in the form it
  names; a radio with no `name` is its own group), `validity.customError` is a non-empty `setCustomValidity()` message, and
  `valid` is neither. `checkValidity()` and `reportValidity()` return `valid`, firing the
  cancelable, non-bubbling `invalid` event first when it is `false`. `reportValidity()`
  then focuses the control (and scrolls it into view) unless a listener canceled the
  event, as Chrome does; neither shows a message bubble. The `ValidityState` attributes
  are enumerable, so `for (key in input.validity)` lists them.
  `validationMessage` is the custom message, or an English text for `valueMissing`
  (`"Please fill out this field."`). The other conditions (`typeMismatch`,
  `patternMismatch`, `tooLong`, `tooShort`, `rangeUnderflow`, `rangeOverflow`,
  `stepMismatch`, `badInput`) are always `false`, because nothing evaluates them: see
  [deviations](./fork/deviations.md#html-tags). A custom message does not stop a form's
  submission, as `required` does. Base UI's `Field` and `Form` read these members.
- **`submit`.** Cancelable and bubbling, aimed at the form. `event.formData`
  holds the `name` and `value` of every named, enabled control in document
  order. `event.submitter` is the `<button>` that submitted it (its element, as
  `event.target` is one), and `null` for `requestSubmit()` without an argument
  and for Enter in a form with no submit button. Nothing navigates, so
  `preventDefault()` has no default to stop.
- **`requestSubmit(submitter?)`** on the form ref (a React ref or the Solid
  element) validates, then submits, and delivers the events before it returns.
  `submitter` becomes `event.submitter`. As in the DOM it throws a `TypeError`
  when it is not a submit `<button>` and a `NotFoundError` `DOMException` when it
  belongs to another form; a disabled submit button is accepted.
- **Checkbox, radio and hidden inputs.** A checked checkbox or radio is submitted
  under its `value` (`"on"` by default), an unchecked one is not, and a hidden
  input always is: see [Checkbox, radio and hidden inputs](#checkbox-radio-and-hidden-inputs).
- **What is not there.** A `<button>` is not submitted with a `name` and `value`
  (`formData` holds `<input>` and `<textarea>` controls), and there is no form
  reset. See [deviations](./fork/deviations.md#html-tags).

Both events are sent synchronously on macOS, so a handler can call back into the
renderer. On Windows and Linux they are queued like other events.

## Focus and keyboard navigation

Focus is a **native GPUI concept**. Ghia connects stable React element IDs to
persistent `gpui::FocusHandle` values, so focus survives React rerenders:

```text
React <div tabIndex={0}>
            │
            ▼
Retained element ID ► persistent gpui::FocusHandle ► keyboard/action dispatch
            ▲
            │
      React rerenders
```

### What is focusable

Like the DOM: an enabled `<input>`, `<textarea>` or `<button>`, an `<a>` with an `href`, or any element with a
`tabIndex`, a `<span>` in a paragraph included (see
[Focus on an inline box](#focus-on-an-inline-box)). **A key or focus listener does not make an element focusable.**
`onKeyDown` on a parent still hears the keys of a focused descendant, by
bubbling, but a `div` that only declares `onKeyDown` never takes focus. Give it a
`tabIndex` (`-1` is enough when it should not be a tab stop).

```tsx
<div

```tsx
<div
  tabIndex={0}
  onFocus={() => setActive(true)}
  onBlur={() => setActive(false)}
  onKeyDown={(event) => {
    if (event.key === 'Enter') submit()
  }}
>
  Submit
</div>
```

| Prop | Behavior |
|---|---|
| `tabIndex={0}` | Joins the tab order, in document order: a flex or grid `order` moves what is painted, not where Tab goes |
| `tabIndex={n}`, `n > 0` | Tabbed first, in ascending order of `n` (document order among equal values), then the `0`s |
| `tabIndex={-1}` | Focusable by click, `focus()` or `focusElement`, but never a Tab stop |
| `autoFocus` | Takes focus once, when it mounts: in the commit that attaches it, as in React DOM. Windows and Linux focus it on the next frame |
| `disabled` (`<input>`, `<textarea>`, `<button>`) | Not focusable, whatever its `tabIndex`. Focus leaves it when it becomes disabled |
| `inert` | Nothing in the subtree is focusable; focus leaves it when an ancestor becomes inert. See below |
| `display: none` on the element or an ancestor, from its `style`, a stylesheet rule or the `hidden` attribute; `visibility: hidden` or `collapse` on the element (a `visible` descendant of a hidden one is focusable); an `inert` ancestor | `focus()` does nothing, as in a browser: no focus change and no event, and the element is not scrolled to. See [Imperative focus](#imperative-focus) |

In Solid the HTML attribute names work too, as on the web: `autofocus`, `tabindex`, `readonly`, `maxlength`, `colspan`,
`rowspan` and `for` are the props `autoFocus`, `tabIndex`, `readOnly`, `maxLength`, `colSpan`, `rowSpan` and `htmlFor`.
A boolean attribute given a text is on, as a template has it (`autofocus=""` and `readonly="false"` are on, `autofocus={false}`
is off), and `tabindex="0"` is `0`. Solid's `autofocus` focuses the element every time it mounts, where Chrome honours the
first one of a document ([deviations](./fork/deviations.md#solid-adapter)).

In React only the camelCase props work: `tabindex`, `autofocus`, `readonly`, `maxlength`, `colspan` and `rowspan` are kept
as the props of that name, which native does not read, so the element is not focusable and does not take focus when it
mounts (`getAttribute` reads them back). The one exception is `for` on a `<label>`, which is `htmlFor`. React DOM differs: it
writes an unknown name as an attribute when its value is a string or a number, so `<div tabindex={0}>` is focusable in Chrome
(with a development warning), and drops only a boolean (`autofocus`, `readonly`)
([deviations](./fork/deviations.md#dom-attributes)).

### `inert`

`<div inert>` takes its whole subtree out of interaction, like the DOM attribute:

- nothing inside is focusable (no Tab stop, `focus()` does nothing), and focus
  leaves a descendant when an ancestor becomes inert;
- the subtree has no accessibility nodes and its text cannot be selected;
- it takes no pointer input: no click, hover, mouse or wheel listener fires, and
  clicks reach whatever is behind it;
- `<input>` and `<textarea>` inside behave as `disabled`.

A descendant cannot opt back in with `tabIndex`, `pointerEvents: "auto"` or
`userSelect: "text"`. An `overflow: "scroll"` container inside still scrolls
under the wheel.

### Focus events

A focus change dispatches in DOM order: `blur` then `focusout` on the element
losing focus, then `focus` then `focusin` on the element gaining it. `focus` and
`blur` do not bubble. `focusin` and `focusout` bubble to ancestors that listen.
Every event carries `focusVisible`, whether the element matches
`:focus-visible` (see [Focus styles](#focus-styles)), and `relatedTarget`: the
element gaining focus on `blur` and `focusout`, the one losing it on `focus` and
`focusin`, `null` when focus came from or went to nothing. Both `target` and
`relatedTarget` are elements, the objects a `ref` gives, so
`event.relatedTarget === menuRef.current` works. Removing a focused element
from the tree fires nothing, like the DOM.

The props follow each framework's web behaviour:

| | `focus` | `blur` | `focusin` | `focusout` |
|---|---|---|---|---|
| Solid | `onFocus` | `onBlur` | `onFocusIn` | `onFocusOut` |
| React | none | none | `onFocus` | `onBlur` |

React DOM listens to `focusin` and `focusout` for `onFocus` and `onBlur`, so in
`@ghia/react` those props bubble and there is no `onFocusIn` or `onFocusOut`.
`@ghia/solid` is plain DOM. Each prop has a capture-phase twin (`onFocusCapture`,
`onBlurCapture`, and in Solid `onFocusInCapture` and `onFocusOutCapture`) that runs from
the root down before the target's handler, and in React `onFocusCapture` and
`onBlurCapture` are the capture phase of `focusin` and `focusout`.

### Keyboard events

Each keystroke is **one** `keydown`, and one `keyup` on release, like the DOM.
It targets the focused element, runs capture, target and bubble through its
ancestors, then reaches `document` and `window`. With nothing focused it
targets `document.body` and runs `window` capture, `document` capture, `html`
capture, `body`, `html`, `document`, `window`, so `event.target === document.body` and
`event.target.closest(...)` work, and `preventDefault()` on it cancels the
default action (Tab's focus move, scrolling keys) as for any element.

Handlers run synchronously, before the editor acts on the key, so
`preventDefault()` has its DOM meaning:

```tsx
<input
  onKeyDown={(event) => {
    console.log(event.key, event.code, event.shiftKey, event.repeat)
    if (event.key === 'Enter') event.preventDefault() // no submit
  }}
/>
```

Key events are DOM-shaped. `event.key` holds `KeyboardEvent.key` values:
`"Enter"`, `"Escape"`, `"Tab"`, `"Backspace"`, `"Delete"`, `"ArrowUp"`...,
`"Home"`, `"End"`, `"PageUp"`, `"PageDown"`, `" "` for space, `"F1"`...`"F35"`,
`"Shift"`/`"Control"`/`"Alt"`/`"Meta"`, and the character produced for
printable keys, with shift case (`"A"`, `"!"`). Anything else is
`"Unidentified"`. `event.code` is the physical key (`"KeyA"`, `"Digit1"`,
`"ArrowLeft"`, `"NumpadEnter"`). On macOS both come from the keyboard as in
Chrome: `code` from the key's position, whatever the layout, and `key` from the
character the active layout types there with shift and option applied (control
and command are ignored). On a Cyrillic layout Ctrl+C reports `key` `"с"` and
`code` `"KeyC"`, on AZERTY the key that types `a` reports `"KeyQ"`, and
Option+s reports `"ß"`. Elsewhere `code` is derived from GPUI's key name with
a US QWERTY layout, so on other layouts a printable key's `code` follows the US
position of the character GPUI reports, and it is `""` when nothing maps.
`repeat` is true for
auto-repeat, `isComposing` is true while an input method composition is open
(see [Input method composition](#input-method-composition)), and `shiftKey`,
`ctrlKey`, `altKey` and `metaKey` mirror `modifiers`. The `simulateKeystrokes`
and `press()` test helpers take these same names (`"Enter"`,
`"Shift+Tab"`), see [Simulating keys](#simulating-keys).

The legacy `event.keyCode` and `event.which` are on `keydown` and `keyup`, equal
to each other, with the numbers Chrome on macOS reports: `65`-`90` for letters
(`"a"` and `"A"` are both `65`), `48`-`57` for the digit row, `13` for Enter and
NumpadEnter, `8` Backspace, `9` Tab, `27` Escape, `32` Space, `37`-`40` the
arrows, `33`/`34` PageUp/PageDown, `35`/`36` End/Home, `45` Insert, `46`
Delete, `112`-`123` F1-F12 (`124`+ for F13 and up), `16` Shift, `17` Control,
`18` Alt, `91` left Command and `93` right Command, `20` CapsLock, `96`-`105`
Numpad0-9, `106` `107` `109` `110` `111` for the keypad's `*` `+` `-` `.` `/`,
and for punctuation `186` `;`, `187` `=`, `188` `,`, `189` `-`, `190` `.`,
`191` `/`, `192` `` ` ``, `219` `[`, `220` `\`, `221` `]`, `222` `'`. A letter or
punctuation key takes its number from the character the layout types on it
(Dvorak's `o` in the S position is `79`), and the digit row and keypad from the
physical key; a layout with no Latin letters (Cyrillic) falls back to the
US-layout number of the physical key. A key an input method took (`key`
`"Process"`) is `229`, and a key Chrome gives no number (Fn) is `0`. They are
legacy: prefer `key` and `code`. There is no `keypress` event, so there is no
`charCode`.

The `simulateKeystrokes` and `press()` test helpers take these same names
(`"Enter"`, `"Shift+Tab"`), see [Simulating keys](#simulating-keys).

An element still needs a `tabIndex` to be focused, so a bare `div` with
`onKeyDown` only hears keys that bubble up from a focused descendant.

| Call | Effect |
|---|---|
| `event.preventDefault()` | Cancels the key's default: the editor action (caret move, delete, Enter), the text it would insert, Tab's focus move, Escape closing a layer |
| `event.stopPropagation()` | Skips the rest of the path, `document` and `window`. The default still runs |
| `event.stopImmediatePropagation()` | Also skips the remaining handlers on the current target |
| `event.defaultPrevented` | True after any earlier handler of this keystroke prevented it |

How far `preventDefault()` reaches depends on the platform:

| | Cancels editor actions and typed text |
|---|---|
| macOS, test renderer | Yes. Handlers run inside the native key dispatch |
| Windows, Linux | No. Events reach JavaScript through a queue after native acted on the key. `preventDefault()` still cancels the Tab and Escape defaults |

On macOS, a key sent to an active input method reaches it before GPUI, so
`preventDefault()` cannot cancel composed text.

### The input and change events

Text controls fire the DOM's two events, at the DOM's times.

`input` fires once per edit of the text of an `<input>` or `<textarea>`: a typed character, a paste, a cut, a deletion,
an input method's commit, an undo or redo and a number input's arrow step. It is an `InputEvent`, bubbles and cannot be
canceled, and is delivered after the edit (a text control has no `beforeinput`: see [Input events](#input-events)). Besides `value` it carries the fields of a DOM
`InputEvent`, filled as Chrome fills them:

| Edit | `inputType` | `data` |
|---|---|---|
| A typed character, or text from an input method that is not composing | `insertText` | the text |
| Paste | `insertFromPaste` | the pasted text |
| Enter in a `<textarea>` (an `<input>` fires no `input`) | `insertLineBreak` | `null` |
| Each change of a composition, and its commit | `insertCompositionText` | the composition's text |
| A composition cancelled | `deleteCompositionText` | `null` |
| Backspace, Delete | `deleteContentBackward`, `deleteContentForward` | `null` |
| Alt+Backspace, Alt+Delete | `deleteWordBackward`, `deleteWordForward` | `null` |
| Cmd+Backspace, Cmd+Delete | `deleteSoftLineBackward`, `deleteSoftLineForward` | `null` |
| Cut | `deleteByCut` | `null` |
| Undo, redo | `historyUndo`, `historyRedo` | `null` |
| The number stepper (ArrowUp, ArrowDown) | `""` | `null` |

Typing over a selection is `insertText` and deleting a selection is the delete type
of its key. `data` is the text that fit under `maxLength`. `isComposing` is true for
every edit of a composition, the commit included: it comes before `compositionend`.
`data` is `null` rather than absent when the edit inserted no text. The handler's event is typed `HostInputEvent`.
A checkbox or radio fires `input` too, once per toggle, before its `change`, and a range once per key that moved it ([Range inputs](#range-inputs)).

`change` fires when the user commits a value the control did not have at the last commit: on blur (before `blur`
and `focusout`, also when focus moves to another control or the window loses it) when the value differs from the value
the control had at focus, and on Enter in a single-line `<input>` (before the form is submitted by the same Enter). Its
event is a plain `Event` that bubbles and cannot be canceled, with `value` set to the committed text; the number
stepper commits each step as `input` then `change`, as Chrome does. A `<textarea>` commits on blur only, since Enter
there inserts a newline. Nothing fires `change` for an edit that was undone, a blur with no edit, or a write to
`value` from code, which also drops an edit that was not yet committed.

Setting `value` from code fires neither event.

| | `input` per edit | `change` on commit |
|---|---|---|
| React | `onInput`, and `onChange` of a text control (React DOM's) | `addEventListener('change')`; `onChange` of a checkbox or radio |
| Solid | `onInput` | `onChange` |

React's `onChange` is React DOM's: on an `<input>` or `<textarea>` (not a checkbox or radio) it is the `input` event, so
an app written for React DOM sees one call per edit, `onInput` runs before it when an element has both, and an
`onChange` on a `<form>` or a `<div>` hears the edits of the text controls under it and the toggles of the checkboxes
and radios under it, once each. Solid's `onChange` is the DOM's: it fires on commit only, and the text of `onInput` is
`event.value`.

### Listeners and DOM members on an element

A host element (a React ref, a Solid `HostElement`) has the members a library written for the DOM reaches for:

| Member | |
|---|---|
| `addEventListener(type, listener, options?)`, `removeEventListener(type, listener, options?)` | For any event type, with the DOM's arguments: `listener` is a function or an object with `handleEvent`, `options` is `{ capture, once, passive, signal }` or the `capture` boolean. The same function in the same phase is added once. `once` removes it before it runs, `passive` makes `event.preventDefault()` do nothing while it runs, and a `signal` removes it when it aborts (an aborted one adds nothing). A listener is called with the element as `this`. A type native never emits (`touchstart`, `touchend`, `touchcancel`) is accepted and never fires. |
| `dispatchEvent(event)` | Dispatches an event the app built (`new Event`, `new CustomEvent`, one of the [event classes](#event-classes)) at the element and returns `false` when a listener called `preventDefault()` on a cancelable event. The event walks the path the element has in the tree: `window` and `document` capture, the ancestors' capture handlers from the top down, the target, then the bubble phase if `bubbles` is true (an event that does not bubble reaches the capturers and the target only), then `document` and `window`. `onClick`-style props, Solid handlers and `addEventListener` listeners hear it in the order a delivered event gives, with `target`, `currentTarget`, `eventPhase`, `composedPath()` and `isTrusted` (`false`) set, and `stopPropagation()`, `stopImmediatePropagation()` and `cancelBubble = true` end it. It keys handlers by `event.type` as native does, so a dispatched `focusin` reaches React's `onFocus` and a dispatched `focus` Solid's. A dispatched `focus` or `blur` does not move focus. It throws a `TypeError` for something that is not an event and an `InvalidStateError` `DOMException` for an event that is being dispatched (a listener passing it on), before anything else happens, so a rejected `click` toggles no checkbox; once the dispatch ends the event can be dispatched again, and `currentTarget` is `null`, `eventPhase` 0 and `target` stays. A listener that throws is reported to `onError` and the rest run. An element that is not connected is heard by its own path alone, not by `document` and `window`. An uncanceled `click` that is a `MouseEvent` then runs the element's activation behaviour, see below. |
| `ownerDocument` | The `document` of the window the element is in; before it is mounted, the document whose `createElement` made it, else the global `document`. For an element of the first window that is the `document` the adapters export, whose `defaultView` is the global `window` (`globalThis`), which has `setTimeout`, `requestAnimationFrame` and `ResizeObserver`, so `element.ownerDocument.defaultView` works as the window of a library that asks for it. For an element of another window it is that window's own document, whose `defaultView` is that window's target ([A document per window](#a-document-per-window)). |
| `isConnected` | True while the element is in the tree of a mounted root. |
| `type` | On an `<input>`, `<button>` and `<textarea>`, as in the DOM: an input's `type` attribute lower-cased (`"text"` for a missing or unknown keyword), a button's `submit`, `reset` or `button` (`"submit"` by default and for any other text), `"textarea"` on a `<textarea>` (read-only; assigning throws a `TypeError`). Assigning writes the `type` attribute. `undefined` on any other element: the element's tag is its `localName`, and `elementType` on an adapter's host node (it was `type` before, which hid this member). |
| `getAttribute(name)` | The prop whose attribute name is `name` as a string (a prop is an attribute under the name the DOM gives it: lowercase on an HTML element, so `tabIndex={0}` is `tabindex` and `getAttribute("tabIndex")` finds it, `className` is `class` and `htmlFor` is `for`; an SVG element keeps the case of its props, `viewBox`, and matches names exactly), or `null` when the element was not given it or its value is a function or an object (`onClick`). `getAttribute("style")` is the text of the element's live style, `width: 10px; --dnd-top: 4px;` as Chrome writes `cssText` and as a `[style]` selector reads it (a `null` or empty value is no declaration, a number on a property that is not unitless and not zero has `px`), `""` once code has written the style and left nothing in it (`cssText = ""`, `setAttribute('style', '')`, removing the last property), and `null` while it has no declaration and after `removeAttribute('style')` ([Style from code](#style-and-id-from-code)). `data-index={5}` reads `"5"`; `false`, `null` and `undefined` read `null` and `true` reads `""`, except for `data-*` and `aria-*`, where `false` reads `"false"` and `true` `"true"`. |
| `offsetWidth`, `offsetHeight` | The border box's layout size, rounded half up, before any `transform` (a `scale(2)` element has the offset size it had without it; `getBoundingClientRect()` is the transformed box). The read lays out first, as `getBoundingClientRect` does. `0` for an element that is not mounted or has no box. `renderer.getElementBounds(id)` carries the unrounded size as `layoutWidth` and `layoutHeight`. |
| `offsetParent` | The nearest ancestor that is positioned (`position` is not `static`), or a `table`, `td` or `th` for an element that is `static` itself, ending at `body`: what `offsetLeft` and `offsetTop` are measured from. `null` for an element with no box (not mounted, or `display: none` itself or above), for `html` and `body`, and for a `position: fixed` element. A transform on an ancestor does not make it the offset parent (see [deviations](./fork/deviations.md#dom-box-members)). The read lays out first, as `getBoundingClientRect` does. |
| `offsetLeft`, `offsetTop` | The distance from the padding edge of `offsetParent` to the element's border edge, rounded half up, as laid out: the scroll offsets of the ancestors up to the offset parent are not in it, and a transform on the element or an ancestor is (they read the boxes, which are transformed: see [deviations](./fork/deviations.md#dom-box-members)). With no offset parent it is the distance from the window's origin. 0 for an element with no box. A library that adds them up through `offsetParent` (Base UI's tab indicator, its composite lists) gets the position of the element in the layout. |
| `clientLeft`, `clientTop` | The widths of the left and top borders, whole numbers (`getElementBounds` carries them too). 0 for an element with no box. |
| `getClientRects()` | A `DOMRectList` (an `Array` of `DOMRect` with `item(index)`): one rect, the element's border box in window coordinates as `getBoundingClientRect()` gives it, or an empty list for an element with no box. An inline box that wraps over several lines is still one rect, the box around its lines. `@floating-ui`'s `inline()` and Base UI's inline-reference popups read it and, finding fewer than two rects, leave the reference alone. |

#### `dispatchEvent` at `document`

`document.dispatchEvent(event)` takes the same events and sends them to `window` (capture), `document` (its listeners of both phases, with `eventPhase` 2 and `target` `document`) and, if the event bubbles, `window` (bubble). `window.dispatchEvent` is the runtime's own and does not reach Ghia's `window` listeners.

#### Activation of a dispatched click

As in the DOM, a `click` that is a `MouseEvent` (a `PointerEvent` too) and was not canceled runs the activation behaviour of the first element on its path that has one, once the dispatch is over, whether or not it bubbles and though it is not trusted. In Ghia that is native's own behaviour, the one a real click runs: a `<label>` focuses its control and dispatches a click on it, and a submit `<button>` in a `<form>` submits it with the button as `event.submitter`; an `<a href>` follows its link (see [the `<a>` tag](#the-a-tag)), as with a real click. A disabled control, a click a listener canceled, another event type and a click that is a plain `Event` run nothing. The activation click on a label's control is a native one (`detail` 0, no position). A checkbox or radio is toggled before the dispatched click's listeners run and put back when one cancels it, and fires `input` and `change` after it: see [Checkbox, radio and hidden inputs](#checkbox-radio-and-hidden-inputs). `input.checked`, `defaultChecked`, `indeterminate` and `value` are members of an `<input>` element.

```tsx
// What Base UI's checkbox does to toggle its input with the modifiers of the click it heard:
const PointerEvent = input.ownerDocument.defaultView.PointerEvent
input.dispatchEvent(new PointerEvent('click', { bubbles: true, cancelable: true, shiftKey: event.shiftKey }))
```

**Attributes on native.** The adapters also send the DOM attributes an element has to native (`MutationRenderer.setAttribute`,
wire op 13), so the Rust side reads them without a call into JS. They are exactly what `getAttributeNames()` lists: every prop
that is not `style`, `children`, `key` or `ref`, whose value is not a function or an object, named by `attributeNameOf(prop, svg)`
and valued as `getAttribute` reads it (a string as it is, a number its text, `true` the empty string; `false`, `null` and
`undefined` remove the attribute; on `data-*` and `aria-*` a boolean is its text, `"true"` or `"false"`). A prop native also
reads (`id`, `tabIndex`, `role`, `aria-*`) is sent both ways. An HTML element's names are lower case (`tabIndex` is `tabindex`,
`data-rowId` is `data-rowid`, `className` is `class`, `htmlFor` is `for`), and a selector's attribute name is compared lower-cased, so
`[tabindex="0"]` and `[tabIndex="0"]` both match `tabIndex={0}`. An SVG element keeps the case of its names and a selector is
compared exactly: `svg[viewBox]` matches and `svg[viewbox]` does not, as in Chrome. Native reads an attribute from what was sent
and from nothing else. A renderer sends none of them until a sheet can apply to it (a `<style>` element is created or a
constructed sheet is adopted), and then sends those of the elements already mounted, so an app with no sheet sends none of them
([the attribute gate](fork/stylesheets.md#the-attribute-gate)). What it still pays is the props themselves: 5000 items with a class and two `data-*` attributes each mount in 146 Minstr of JS and batch work against 125 for the same items without them (batch noise is about 12), with no op sent and native unchanged at 14.7 Minstr, and a class or `data-*` toggle costs 1.4 Minstr either way (`profile-stylesheet-cost`, `attrs` against `inline`). Setting an attribute changes nothing drawn by itself. `className` is no longer
a prop of the native element on any element type: `class` is its attribute. In Solid, `class`, `className`, `classList` and `class:name` all end in the one `class` attribute: `class` wins over `className` (as an attribute written as such does everywhere), and `classList` and `class:name` add the token of a truthy key and, as Solid's DOM `classList` does, take it away from a key that was truthy and no longer is, so `getAttribute("class")`, `className` and `.name` rules all see the result.

`style` is not one of them: native builds the `[style]` text from the element's own style, so a style written from code (`el.style`, [below](#style-and-id-from-code)) is read by a `[style]` selector as a framework's is. `el.id = "x"` is sent as the `id` attribute, as a prop is.

A `<style>` element and `CSSStyleSheet` add CSS rules that read these attributes: see [Stylesheets](#stylesheets).
### Popovers

`popover` on a `div`, a `span` or an HTML tag makes the element a popover, as in the DOM: `"auto"` (also `""` and `"hint"`) or `"manual"` (any other value). It is an attribute (`getAttribute("popover")`, and `el.popover` reads it limited to `"auto"`, `"manual"`, `"hint"` or `null`; writing it goes through the same path as `el.id`, and `null` or `undefined` takes the attribute away). A closed popover has no box: its user agent style is the open rules below plus `display: none`, so an author `display` shows it as that fixed, bordered box, as in Chrome. `showPopover()` opens it, and while it is open:

- it is a `position: fixed` box against the window with Chrome's popover style (`top: 0; right: 0; left: 0; width: max-content; max-width: 100%; margin: auto; border: 3px solid; padding: 0.25em; overflow: auto`, centred across the window and at the top of it, `color` and `background-color` as `CanvasText` and `Canvas`, which follow `color-scheme`: `#000000` on `#ffffff`, `#ffffff` on `#121212` when dark). The style is a user agent layer, between the style of the tag and the universal style, so every declared style overrides it, and its `position` is `fixed` whatever is declared;
- it is drawn in the top layer: above its siblings whatever their `z-index`, above every `<anchored>` layer, and not clipped by any ancestor. Of two open popovers the one shown last is on top. Hit testing and pointer events follow (`document.elementFromPoint`), and its box takes no part in the layout of its parent;
- it fires `beforetoggle` before it opens (cancelable; `event.preventDefault()` keeps it closed) and `toggle` after, `ToggleEvent`s with `oldState` and `newState` (`"closed"` or `"open"`), which do not bubble. `toggle` is queued as a task, and changes made in one task fire one.

| Member | |
|---|---|
| `showPopover()` | Opens the popover. A showing popover does nothing. Throws `NotSupportedError` for an element with no `popover` attribute and `InvalidStateError` for one that is not in the document. |
| `hidePopover()` | Closes it, firing `beforetoggle` (not cancelable) and `toggle`. A hidden popover does nothing; the throws are `showPopover()`'s. |
| `togglePopover(force?)` | Shows, hides, or with `force` makes sure; returns whether the popover is open. |
| `popover` | The attribute, as above. Writing it on a showing popover to another kind, or removing it, hides the popover with `beforetoggle` and `toggle`. A framework's `popover` prop that is removed or changed from a showing popover's kind does the same. |
| `ToggleEvent` | The class of the events; a global, and exported by `@ghia/native/host`. |

An `auto` popover is light dismissed: Escape closes the topmost one (it joins the layer stack of [Escape closes the top layer](#escape-closes-the-top-layer), so a Dialog above it closes first), and a press outside closes every open `auto` popover but the one the press is in and the ones that hold it. Showing an `auto` popover closes the other open `auto` popovers that do not hold it (a popover is held by its DOM ancestors). A `manual` popover is closed by `hidePopover()` alone, and neither of these touches it. Focus is not moved when a popover opens or closes.

A popover that leaves the document while open closes with no event, when native lets its element go (the next flush) or the next call that looks at it (`showPopover()`, `hidePopover()`, a press) finds it closed. `getAttributeNames()` and `cloneNode()` never see whether it is open, and a clone is closed. Not built: `::backdrop`, `popovertarget` and `popovertargetaction`, and anchor positioning (`:popover-open` is a selector, see [DOM classes and the tree](#dom-classes-and-the-tree)). The deviations are in [deviations.md](fork/deviations.md#popovers).

### DOM classes and the tree

Host elements and text are real DOM-shaped nodes. `el instanceof HTMLElement`, `Element` and `Node` hold for every host element, `SVGElement` replaces `HTMLElement` for an `<svg>` and the shapes in it, and a text child is a `Text` (a `CharacterData`). `Node`, `Element`, `HTMLElement`, `SVGElement`, `Text`, `Comment`, `CharacterData`, `Document`, `DocumentFragment`, `ShadowRoot`, `Range`, `StaticRange` and `AbstractRange` are exported by `@ghia/native/host` and installed as globals where the runtime has none (not on the browser build). Two copies of `@ghia/native` share one set of classes. `new HTMLElement()` and the other public classes throw `TypeError: Illegal constructor`. `document` is a `Document`. `ShadowRoot` is never instantiated, so an `instanceof` check against it is `false`; a `DocumentFragment` comes from `document.createDocumentFragment()` and `Range.cloneContents()` / `extractContents()`. `HTMLInputElement`, `HTMLTextAreaElement` and `HTMLButtonElement` are globals too (and exported), where a library reads `win.HTMLInputElement` to tell a text control or `el instanceof HTMLButtonElement` to tell a button: an element is one by its tag (`el instanceof HTMLInputElement` holds for an `<input>` and no other), and they cannot be constructed. `DOMRect` and `DOMRectReadOnly` are globals as well, with `fromRect`, the edges `left`, `right`, `top` and `bottom` (the lesser and the greater of the two edges for a negative size) and `toJSON()`; `DOMRect`'s `x`, `y`, `width` and `height` can be set. The other `HTML*Element` classes are not there.

| Member | |
|---|---|
| `nodeType`, `nodeName` | `1` and the tag name for an element, `3` and `#text` for text, `9` and `#document` for `document`. |
| `tagName`, `localName` | `localName` is the element type as written. `tagName` is it uppercased for an HTML element (`DIV`, `VIRTUAL-LIST`) and as written for an SVG one (`linearGradient`). |
| `parentNode`, `parentElement`, `childNodes`, `firstChild`, `lastChild`, `previousSibling`, `nextSibling`, `hasChildNodes()` | The tree as the framework built it, text included. `childNodes` is a copy: an array, not a live `NodeList`. |
| `children`, `childElementCount`, `firstElementChild`, `lastElementChild`, `previousElementSibling`, `nextElementSibling` | The same, elements only. `children` is an array, not an `HTMLCollection`. |
| `contains(node)`, `getRootNode()`, `compareDocumentPosition(node)` | `contains` includes the node itself. `getRootNode()` is the `document` of the window a mounted node is in and the top of its tree otherwise. `compareDocumentPosition` gives the `DOCUMENT_POSITION_*` bits (`DISCONNECTED`, `PRECEDING`, `FOLLOWING`, `CONTAINS`, `CONTAINED_BY`); two trees that are not in one document are `DISCONNECTED` and `IMPLEMENTATION_SPECIFIC` with a stable order. `document.contains(node)` is `node.isConnected`. |
| `textContent` | The text of the node and its descendants. Setting it on an element replaces its children with one `Text` (`""` or `null` removes them all); on a `Text` it sets its data. |
| `matches(selector)`, `closest(selector)` | A real selector, as in the DOM: type, class, id, attribute (`=`, `~=`, `\|=`, `^=`, `$=`, `*=`, with `i` and `s`), the combinators (space, `>`, `+`, `~`), selector lists, and `:not()`, `:is()`, `:where()`, `:has()`, `:root`, `:empty`, `:scope`, `:first-child`, `:last-child`, `:only-child`, `:nth-child()`, `:nth-last-child()` and the `-of-type` forms, `:lang()`, `:disabled`, `:enabled` (read from the attributes), and `:checked` and `:indeterminate` (the live state of a checkbox or radio). `closest` starts at the element itself and walks up through the parents. `:scope` is the element the method is called on. `:focus`, `:focus-visible`, `:focus-within`, `:hover` and `:active` ask the window, so they answer for the focus and pointer as they are at that moment (and are `false` for an element that is not mounted). `:popover-open` matches a [popover](#popover) that is showing. All of them work on an element that is not inserted yet and on a subtree built with `appendChild` before it is inserted. A selector the engine cannot parse, or a pseudo-class or pseudo-element it does not have, throws a `SyntaxError` `DOMException`; see [the deviations](fork/deviations.md#dom-selectors). Tag names are compared without case (`P` matches a `<p>`), as an HTML document does. |
| `querySelector(selector)`, `querySelectorAll(selector)` | On an element, on `document` and on a `DocumentFragment`. The elements below the node that match, in document order: the node itself is not one, but the whole selector is matched against the tree, so `el.querySelectorAll('main p')` finds a `p` in `el` whose `main` is above it. `querySelectorAll` returns a static `NodeList` (`length`, `item(index)`, `list[index]`, `forEach`, `keys`, `values`, `entries` and iteration; `instanceof NodeList` holds, and it has no `map` or `filter`, as in a browser: `Array.from(list)` makes an array) that does not follow later changes to the tree, and `querySelector` the first or `null`. `document.querySelector(…)` searches the `<html>` of the document's window, so an app's elements and a portal into `document.body` are both found; with nothing mounted it finds the document's own `<html>`, `<head>` and `<body>` and what was put in them. `:scope` in a query on `document` is `<html>`. A selector is compiled once and kept by its text, so asking the same question on every focus change (a focus trap's tabbable list, `a[href], button:not([disabled]), [tabindex]`) walks the tree and parses nothing. |
| `getElementsByTagName(name)`, `getElementsByClassName(names)`, `document.getElementsByName(name)` | On an element and on `document` (`getElementsByName` on `document` only). The elements below the node, in document order, as a **live** list: it searches the tree again when the tree or an attribute has changed since its last access (one counter for the whole document, moved by every insert, remove, root mount and unmount, and prop write) and otherwise answers from what it found (the next change to the tree drops that, so a list nobody reads again does not keep its elements alive), so a loop over `length` and `list[index]` walks the tree once and `length`, `item(index)`, `list[index]`, `namedItem(id or name)` (an `HTMLCollection` also answers `list.someId`) and iteration follow later changes to the tree, as in a browser. `getElementsByTagName` compares the lowercased name with an HTML element's tag and the name as written with an SVG element's, and `"*"` is every element; `getElementsByClassName` takes the whitespace-separated classes an element must all carry (an empty list is no element); `getElementsByName` is the HTML elements whose `name` attribute is the text, as a `NodeList` (no `namedItem`). `HTMLCollection` and `NodeList` are globals, `instanceof` works on them (and holds for `querySelectorAll`'s result, not for `children` and `childNodes`, which are arrays: [deviations](fork/deviations.md#dom-selectors)), and they cannot be constructed. They work on `document.head`, `document.body` and `document.documentElement` before a root mounts as well as after. Base UI's ScrollArea calls `document.head.getElementsByTagName("style")`. |
| `document.createTreeWalker(root, whatToShow = NodeFilter.SHOW_ALL, filter = null)`, `TreeWalker`, `NodeFilter` | The DOM's tree walker, as focus scopes, `ariaHideOutside` and menus use it. `NodeFilter` is a global with `SHOW_ALL`, `SHOW_ELEMENT`, `SHOW_TEXT` and the other `SHOW_*` masks and `FILTER_ACCEPT`, `FILTER_REJECT` and `FILTER_SKIP`. The walker has `root`, `whatToShow`, `filter` (a function or an object with `acceptNode`, called on the object), `currentNode` (settable to any node, even outside `root`), `parentNode()`, `firstChild()`, `lastChild()`, `previousSibling()`, `nextSibling()`, `previousNode()` and `nextNode()`, with the standard's algorithms: `FILTER_SKIP` drops a node and still walks its children, `FILTER_REJECT` drops its subtree (for `parentNode()` it is the same as skip), and `previousNode()` can end at `root` itself. It walks the nodes Ghia has, elements and text (there are no comments, so `SHOW_COMMENT` matches nothing). A filter that uses the walker it is running in throws `InvalidStateError`. `createNodeIterator` does not exist. |
| `className`, `classList`, `hasAttribute(name)`, `getAttributeNames()`, `dataset` | Read from the props: `className` is the `class` attribute (`""` without one; `class` wins over `className`, as `getAttribute("class")` does) and assigning it is `setAttribute("class", value)`, an attribute exists where `getAttribute` is not `null`, and `getAttributeNames()` lists the attribute names (`tabindex`, `class`, `for` on HTML; the props' own case on SVG, except `tabindex` and `autofocus`, which are lowercase there as in Chrome). `attributeNameOf(prop, svg)` from `@ghia/native/host` is the one function that turns a prop name into its attribute name. `dataset` is a live `DOMStringMap` of the `data-*` attributes with the names in camel case (`data-row-id` is `rowId`): a read goes through `getAttribute`, and an assignment or a `delete` through `setAttribute` and `removeAttribute`, so Base UI's `element.dataset.tabindex = ...` works. `classList` is a live `DOMTokenList` (global `DOMTokenList`) of the `class` attribute, the same object every time: `add`, `remove`, `toggle(token, force?)`, `replace`, `contains`, `item`, `length`, `value` (assignable, as is `element.classList = text`), `toString()`, `forEach`, `keys`, `values`, `entries`, iteration and `list[0]`. A write goes through `setAttribute('class', ...)`, so a stylesheet's `.name` rules, a `MutationObserver` and the framework's `class` handling see it, and it works on elements made by `document.createElement` and on `<html>` before the first `render()`. A bad token throws `SyntaxError` (empty) or `InvalidCharacterError` (white space), `supports()` throws `TypeError` as for `classList`, and removing the last token leaves `class=""` while removing from an element with no `class` attribute leaves none. |
| `a.href` and the other [link members](#the-a-tag) | `href`, `origin`, `protocol`, `username`, `password`, `host`, `hostname`, `port`, `pathname`, `search`, `hash`, `target`, `download`, `rel`, `relList`, `hreflang`, `type`, `text` and `referrerPolicy` on an `<a>`, and all of them but `hreflang`, `type` and `text` on an `<area>`; `undefined` on any other element. See [the `<a>` tag](#the-a-tag). |
| `hidden`, `tabIndex`, `disabled`, `htmlFor`, `contentEditable`, `isContentEditable`, `shadowRoot`, `assignedSlot` | `hidden` is the `hidden` attribute: `false` without it, `true` with it, and `"until-found"` when the attribute says that; assigning `true` or a non-empty string sets it, `false` removes it. An element that has it is `display: none` by its user agent style, as in Chrome (`[hidden]:not([hidden=until-found i])`), whatever its tag, so the author's own `display` is over it, and `until-found` keeps its box. `tabIndex` is the `tabindex` attribute as an integer (text that does not start with one reads the default), and without it the default of the tag, as in the HTML standard: 0 for `a`, `area`, `button`, `frame`, `iframe`, `input`, `object`, `select`, `textarea`, the first `summary` of a `details` and an editing host (see `contentEditable`), -1 for the rest; assigning writes the attribute. `disabled` is the `disabled` attribute as a boolean on `button`, `input`, `select`, `textarea`, `fieldset`, `optgroup` and `option` (assigning `true` sets it empty, `false` removes it), and `htmlFor` is the `for` attribute of a `label`, `""` without one; on any other element neither is there. `contentEditable` and `isContentEditable` are under [Editing hosts](#editing-hosts). `shadowRoot` and `assignedSlot` are `null`: there is no shadow DOM. |
| `setAttribute(name, value)`, `removeAttribute(name)`, `toggleAttribute(name, force?)` | Write the prop the attribute stands for through the framework's own prop path, so native applies it as if the app had rendered that prop, at once (the mutations are flushed before the call returns; `setAttribute('style', text)` is the exception, which waits for the next flush as every write of `element.style` does), and `getAttribute` gives it back. This is what `@floating-ui`'s `markOthers` and Base UI's focus manager do: `setAttribute('aria-hidden', 'true')` leaves the element out of the accessibility tree, `setAttribute('inert', '')` makes the subtree inert, `setAttribute('tabindex', '-1')` makes the element focusable and `'0'` a tab stop (`removeAttribute('tabindex')` undoes it), and `setAttribute(name, '')` reads back `""` with `hasAttribute(name)` true. `popover` goes through the same path as the `popover` property and a framework's prop: a showing popover whose kind the write changes, or that loses the attribute, is hidden with its events. Names are lowercased on HTML elements, as in the DOM, and an empty name or one with a space, `/`, `>`, `=` or NUL throws `InvalidCharacterError`. The value is text: `tabindex`, `colspan`, `rowspan`, `span` and `maxlength` hold the integer the text is (text that is no integer is kept as it is, and native ignores it); `inert`, `disabled`, `hidden` (except `until-found`, which is kept as that text), `required`, `readonly`, `autofocus`, `multiple`, `selected` and `open` are on whatever the text is (`""` too), and `draggable` is on for `"true"`. `class` is `className` (or `class`, where the element was given that), `for` is `htmlFor`, and any other name is the prop of that name (`aria-*`, `data-*`). On an `<input>` the `checked` attribute is `defaultChecked` (on whatever its text is) and the `value` attribute is `defaultValue`, as in the DOM: the control's `checked` and `value` follow them only while it is clean (no user toggle or edit, no script write of the property), and `getAttribute` gives the attribute back; a checkbox, radio, hidden, submit, button, reset or image `value` attribute is the control's value itself and writes `value`. A `<textarea>` has no `value` attribute, so it is kept as text only. One rule says which prop answers an `<input>`'s `checked` and `value` attributes, for `getAttribute` and for the attribute a stylesheet's `[checked]` and `[value="…"]` match alike: the default prop (`defaultChecked`, `defaultValue`) when the element has one, else the `checked` or `value` prop, as React DOM puts a controlled value in the attribute too (a checkbox's `value` is the attribute itself, so `value` comes first there). So `setAttribute('checked', '')` on an input a framework renders `checked={false}` stays matched after the framework commits `checked` again, and `setAttribute('value', 'y')` on a controlled text input reads back `"y"` while its text stays the controlled value; `removeAttribute` then falls back to the prop. An element keeps the key its framework used for an attribute. The write goes the way a rendered prop's does to the attribute store native's [stylesheet](#stylesheets) selectors read, so `[data-state="open"]`, `[hidden]` and `.foo` match what `setAttribute`, `toggleAttribute` and `dataset` write, and stop matching when it is removed. Like the DOM, a later commit of the same prop by React or Solid overwrites the attribute, a commit that leaves the prop as it was does not, and an attribute the framework never set stays. `setAttribute('style', text)` sets `style.cssText` (below), and `on*` is kept as text for `getAttribute` and does nothing else: see [deviations](./fork/deviations.md#dom-attributes). `toggleAttribute` follows the DOM and returns whether the attribute is there afterwards. A `MutationObserver` with `attributes` gets a record, with `oldValue` where it asked, for each write that changes what `getAttribute` reads. |
| `style` | The element's inline style as a `CSSStyleDeclaration`; what it reads and writes, and how a framework's `style` merges with code's, is under [Style and id from code](#style-and-id-from-code). `setAttribute('style', text)` is `style.cssText = text`, and `getAttribute('style')` is the `cssText`. |

Every window root is a real `<html>` with a `<head>` and a `<body>` in it, and the app's top-level nodes are the children of `body`. `document.documentElement` is the `<html>`, `document.head` the `<head>`, `document.body` the `<body>`, and `document.scrollingElement` is `documentElement`; each window's document has its own, and the global `document` is the first window's ([A document per window](#a-document-per-window)). They are never `null`, and the document can be written before the first `render()`, as a page's can be by a script that runs before the app: with the Solid or the React adapter loaded, `document.createElement`, `createTextNode` and `createDocumentFragment` work with no root mounted, and `document.documentElement`, `head` and `body` are elements of that adapter, of the document, that no root has mounted yet. They are `isConnected` with `document` as the `<html>`'s `parentNode`, take children (`document.head.appendChild(style)`, `document.body.appendChild(portalHost)`), attributes, `style`, listeners and observers, and `getElementById`, `querySelector` and the live lists find what is in them. The same objects are the root's when the first root of the window mounts: `const body = document.body` before `render()` is the mounted `document.body`, with its children, attributes (`document.documentElement.classList.add("dark")` before `render()` drives an `html.dark body { ... }` rule), `style`, listeners (a `keydown` listener added to `body` before `render()` fires after it) and the `MutationObserver`s that observe it; a `<style>` appended to `head` before `render()` applies its sheet from the first frame, and a node appended to `body` before `render()` is drawn, as a child of `body` before the app's own top-level nodes (the adapter appends those at the end). A document answers this way while no root is mounted (before the first `render()`, after the last `unmount()`): the first root of the window takes the elements the document made, and after the last `unmount()` the old ones are in no document (`isConnected` `false`) and the document makes new, empty ones on the next read. Each window's document has its own: the global `document` hands what was written to it to the first window that mounts, and a second window's `<html>` starts empty. Until a root mounts them (or, for a node of your own, until it is placed under a node of a window) they belong to no window and have no native element and, in React, no `nativeId` (`0`), so they answer as an element of a gone window does (a zero `getBoundingClientRect()`, `offsetParent` `null`, `focus()` and scrolling that do nothing, `getComputedStyle(el)` with an empty value for every property, `getAnimations()` `[]`, `hasPointerCapture()` `false`, and `click()` delivers a `click` to the JS listeners and the ancestors' alone), and `ownerDocument.documentElement` of an element after its root unmounted (floating-ui's `getOffsetParent`) is the document's new `<html>`, as in a browser. A node keeps its window while its window's root lives; when the root unmounts, a node you still hold that was in its tree (a portal host you put in `body`) is released with it, and can be placed in the window's next root or in another window, as a node you just made can. A node of a window refuses to go into the tree of another window's document, before or after that window's first `render()`. The imported stylesheets (`import "./app.css"`) are appended to `head` when the root mounts, so they follow what was written to `head` before `render()`: a `<style>` the entry added there comes before them in the cascade, and the imported CSS wins on equal specificity (a browser's `<link>` in the page's head precedes a script's `<style>`). The adapter registers before any script of the app reads the document: with `solid()` or `react()` in the Vite config, `ghia`'s entry transform imports the adapter's register module (`@ghia/solid/register`, `@ghia/react/register`) right after `@ghia/native/dom-globals`, and the prelude of `ghia dev`'s HTML scripts does too, as a browser has its DOM before any script. A config with one framework loads its adapter whatever its `include` and `exclude` say; in a config with both, `ghia` loads the one that compiles the entry, and an entry that neither or both compile is an error that names them (an app loads one adapter). Only a document read before any adapter registered (a native-only test, or an app that does not use these plugins) answers with JS-only stand-ins that take attributes, `style` and listeners and refuse children, and then `createElement` throws until a root is mounted ([deviations](./fork/deviations.md#dom-building-from-code)). If the first root fails to start before it changes the elements it took, they stay the document's and the next root takes them; after it changed them, they are torn down as an unmount does (a node you hold from them is released and can be placed in the next root) and the document makes new ones. `document.compatMode` is `"CSS1Compat"` always, with or without a root. `html.parentNode` is `document`, `head.parentNode` and `body.parentNode` are `html` (`documentElement.children` is `[head, body]`), a top-level element's `parentNode` is `body`, and `isConnected`, `getRootNode()`, `contains` and `compareDocumentPosition` follow. `document.body` is an element like any other: `createPortal(children, document.body)` in React mounts after the app's own nodes, `document.body.setPointerCapture(id)` routes the pointer to it, a click on bare window space has `body` as its `target`, and every event path ends at `html` before it reaches `document` and `window`. Several top-level siblings (a fragment, a Dialog's trigger and its portal layer) all draw, one after the other as block children of `body`. `html` and `body` are `display: block` and as large as the window, with no margin (the [user agent style](#html-tags) of those tags, which a stylesheet rule such as `body { display: flex }` overrides, and neither has a `style` attribute); they add no accessibility node. `head` is `display: none`: it has no box, and an element appended to it is never drawn, laid out or hit, though it is a real element in the tree (a library that prepends a node to `document.head` finds one).

#### An element in no window

An element in no window is one made before any root and not yet placed, one whose root unmounted, and one taken out of the document and released while its root lives. It has no native element, and both adapters answer its members the same way. `getAnimations()` is `[]` and `hasPointerCapture()` is `false`. `click()` delivers a `click` to its JS listeners and ancestors, as a browser's detached element does. A text control keeps its selection in JS, as described under [Selection, `disabled`, `type` and `maxLength`](#selection-disabled-type-and-maxlength). `setImage()` and `setImagePixels()` do nothing: the bytes are not decoded, so bad bytes do not throw either. A form's `requestSubmit()` and a webview's methods throw, since there is no element to act on. `setPointerCapture()`, `releasePointerCapture()`, `requestPointerLock()` and `animate()` answer by whether the element has a window. With none (made before any root, or its root unmounted) all four throw. For an element taken out of the document and released while its root lives, `setPointerCapture()` throws "not connected to the tree" and `animate()` throws "not in the tree", as for an element of a live window that is not in its tree, `releasePointerCapture()` does nothing, and `requestPointerLock()` does nothing and fires `pointerlockerror` on the element. Reads of geometry and style answer as an element of a gone window does (see above). The members of an element's type (`select()`, `selectionStart`, `setImage()`, `requestSubmit()`, the webview methods) are on a React element `document.createElement` made as well, before and after it is placed, with no ref handed out.


`document.getElementById(id)` finds the first element, in document order in the document's window, whose `id` is `id` (`null` for none and for `""`). `document.createElement(name)` and the other node makers are in [Building and moving nodes from code](#building-and-moving-nodes-from-code).

`el.id` is the `id` prop as a string, `""` without one, as in the DOM, and `el.id = "x"` sets it ([below](#style-and-id-from-code)). The number native knows an element by, which the renderer methods take, is `el.nativeId` (`renderer.scrollToItem(ref.nativeId, i)`).

#### Building and moving nodes from code

Code that is not the framework (a library such as `@dnd-kit/dom`) changes the tree as it would in a browser, mixed with the nodes the framework made. The framework's own next update keeps working on the tree the code left, and a node the framework made can be moved, removed or put back by code.

| Member | |
|---|---|
| `document.createElement(tagName)`, `document.createElementNS(ns, name)`, `document.createTextNode(data)` | New nodes of the document's window, in no tree, whose `ownerDocument` is that document: a node is drawn once it is inserted under a node that is in the document (`document.body`, `document.head` and `document.documentElement` work). `createElement` lowercases the name; `createElementNS` takes the HTML or the SVG namespace, and the SVG names keep their case (`linearGradient`). Before a root is mounted they work with the Solid or the React adapter registered, and throw with none (a native-only test): `solid()` and `react()` have ghia's entry transform, and the prelude of `ghia dev`'s HTML scripts, load the adapter before any script runs, so an app's scripts always find it. See [the document before `render()`](#dom-classes-and-the-tree). A `<style>` element is one of the element types, and a [stylesheet](#stylesheets) once it is in the document. A name that is not one of the element types (`marquee`) throws `NotSupportedError`, where a browser makes an unknown element; a name that is not an XML name throws `InvalidCharacterError`. |
| `appendChild`, `insertBefore`, `removeChild`, `replaceChild` | With the DOM's return values (the node, the node, the child, the replaced child). A node that has a parent is moved: its old parent's `MutationObserver` hears a removal and the new parent's an insertion, and a node in the document moves natively, it is not made again. `HierarchyRequestError` for a node that contains the new parent, for a parent that is `Text` or `document`, and for a node that is neither element nor text; `NotFoundError` for a reference or child that is not a child of the parent; `TypeError` for an argument that is not a `Node`. A throw changes nothing. |
| `remove()`, `before(...)`, `after(...)`, `replaceWith(...)` | On elements and text. Strings become `Text` nodes. A node among the arguments that is already beside the target moves, as in the DOM. |
| `append(...)`, `prepend(...)`, `replaceChildren(...)` | On elements. These and `before`, `after` and `replaceWith` with several nodes first take every node out of its parent, as a browser does when it gathers them in a fragment, so a node that cannot go (`HierarchyRequestError`: for `before`, `after` and `replaceWith` it contains the target's parent, for `append`, `prepend` and `replaceChildren` it contains the target itself) leaves the others detached; with one node a throw changes nothing. A node of another window throws before any node is taken out. |
| `insertAdjacentElement(where, element)`, `insertAdjacentText(where, data)` | `beforebegin`, `afterbegin`, `beforeend`, `afterend` in any letter case; `null` (or nothing) for `beforebegin` and `afterend` on a node with no parent, `SyntaxError` for another position. |
| `textContent`, `nodeValue`, `data` | Setters, as above. A text node's `data` and `nodeValue` change what is drawn. |
| `substringData(offset, count)`, `appendData(data)`, `insertData(offset, data)`, `deleteData(offset, count)`, `replaceData(offset, count, data)`, `length` | On `Text`, with the standard's "replace data": an `offset` past the end throws `IndexSizeError` and a `count` that runs past it is cut to the end. Every write, `data`, `nodeValue` and `textContent` included, is one `replaceData`, so a `MutationObserver` gets one `characterData` record and the live [`Range`s](#range-and-staticrange) are adjusted. |
| `splitText(offset)`, `wholeText` | `splitText` keeps the text before `offset`, makes the rest a new `Text` that follows it in the same parent (a `childList` record, then a `characterData` one) and returns it; `IndexSizeError` past the end. A node with no parent gets no sibling: the new node is in no tree. `wholeText` is the data of the text nodes next to this one, joined. |
| `document.adoptNode(node)`, `document.importNode(node, deep = false)` | `adoptNode` takes `node` out of the tree it is in and makes the document its owner, with every node under it; it throws `HierarchyRequestError` for a node a window mounted that another window's document would adopt, and `NotSupportedError` for a `document`. `importNode` is a copy (`cloneNode`) that the document owns, in no tree. A node no window mounted that is inserted into another window's tree is adopted by it without either call: see [A document per window](#a-document-per-window). |
| `document.createRange()`, `document.hasFocus()` | `createRange()` is a new `Range` collapsed at `(document, 0)`. `hasFocus()` is `true` when the platform reports the window as the key window (`isWindowKey`): see [Focus](#windowopen-and-the-window-object) below. |
| `cloneNode(deep = false)` | On elements and text, and on the comments of a [parsed document](#html-parsing-and-serialization), where a clone is a comment of the same document. A window's tree has no comment nodes (`innerHTML` leaves them out), so a clone of a window's element has none. An element is made again as the same type by the window that owns the original (an SVG element stays an `SVGElement`), with every attribute prop (`id`, `className`, `role`, `tabIndex`, `data-*`, `aria-*`, a `false` one too) and a copy of the live style, code-written properties such as `--x` included; with `deep`, the same for every descendant, in order, and a text node is a copy of its data. A parsed `<template>`'s `content` is copied with `deep` and empty without it. The clone is in no tree (`isConnected` is `false`, `parentNode` is `null`) and has no native element until it is inserted; no framework owns it, so the framework's next update of the original never reaches it. It has **no event handlers**: the `on*` props and listeners from `addEventListener` are not copied, as in the DOM; refs, keys, children props and the `motion` and `layout` props are not copied either ([deviations](fork/deviations.md#dom-building-from-code)). `NotSupportedError` for `document`. |

A node that code takes out of the document is kept: it stays an object with its children, props, text, style and listeners, `isConnected` is `false`, and it can be inserted again. Native drops the element at the next flush if the node is still out of the document by then, and makes it again, with all of it, when it is inserted; a node put back in the same turn is never dropped (it keeps its focus and scroll offset, [deviations](fork/deviations.md#dom-building-from-code)). A node a framework removes by itself (a `<Show>` that hides it, an unmounted React child) is destroyed as before. A node a window mounted cannot move to another window: inserting it under another window's tree throws `HierarchyRequestError` (build the node with that window's `document`, or `importNode` a copy); a node no window mounted is adopted by the tree it goes into. As in React DOM, a node React places a sibling before has to still be a child of the same parent: code that takes it out makes React's next placement before it throw. `document.createDocumentFragment()` makes a `DocumentFragment` of the document's window (it needs a mounted root, like `createElement`): a node that holds children and is never mounted, so native never hears of it. It has `childNodes`, `firstChild`, `children`, `append`, `prepend`, `replaceChildren`, `textContent`, `querySelector(All)` and `cloneNode`, and can be built from created elements and text. Inserting one (`appendChild`, `insertBefore`, `replaceChild`, `append`, `before`, `after`, `replaceWith`, `Range.insertNode`, ...) moves its children into the target in order and leaves it empty, so a fragment can be filled and inserted again; live ranges and `MutationObserver` hear ordinary moves out of the fragment and into the target (one `childList` record per child, [deviations](fork/deviations.md#dom-building-from-code)). `new DocumentFragment()` still throws `TypeError: Illegal constructor`.

#### Style and id from code

`element.style` is a `CSSStyleDeclaration` (the global class, no public constructor) over the element's **live style**: what the framework rendered into `style` and what code wrote, as one style. It is made on the first read of `el.style`, so an element whose style nothing reads costs what it did.

```ts
el.style.setProperty("--dnd-top", "10px")   // custom properties are kept as written
el.style.translate = "4px 8px"              // camelCase members, one for every style property
el.style.removeProperty("--dnd-top")        // returns the old value, "" when there was none
```

| Member | |
|---|---|
| `setProperty(name, value, priority?)`, `removeProperty(name)`, `getPropertyValue(name)`, `getPropertyPriority(name)` | `name` is the CSS name (`background-color`, `-webkit-font-smoothing`, `--x`) in any case, except that a custom property keeps its case. `""` or `null` removes the property. A property a browser has and Ghia has no style key for (`touch-action`, `will-change`, `scroll-snap-type`) is kept: `getPropertyValue`, the accessor, `cssText` and `getAttribute("style")` read it back, it is listed by `length`, `item` and iteration after the declarations that have a key, and it is never sent to native; the names are those of `mdn-data`'s CSS property index ([deviations](fork/deviations.md#dom-building-from-code)). A name that is no CSS property (`foo-bar`) and a value ending in `!important` change nothing. A value is not checked against the property: an invalid one is stored and native's lenient parser drops it ([deviations](fork/deviations.md#dom-building-from-code)). A number property takes numeric text as a number (`"10"` is `10`) and any other text (`"auto"`, `"50%"`, `"none"`, a CSS-wide keyword) as written. `priority` `"important"` stores the value with the `!important` suffix a framework writes one in (`display: "none !important"`), which native ranks above a stylesheet's `!important` rule as Chrome does; `getPropertyPriority(name)` reports `"important"`, `getPropertyValue`, the accessors and `removeProperty` give the plain value, and `cssText` prints `top: 1px !important;` ([deviations](fork/deviations.md#dom-building-from-code)). |
| `cssText` | The declarations as `a: b; --c: d;` (a priority as `a: b !important;`), and `""` for none. Setting it replaces every declaration and reads `!important` as the priority (the state blocks and queries of the framework's style stay: they are no CSS text). |
| `length`, `item(index)`, `[Symbol.iterator]`, `parentRule` | The declarations' names in written order, those of properties Ghia has no style key for (`touch-action`) after the others; `parentRule` is `null`. |
| `el.style.backgroundColor`, `el.style.translate`, ... | A camelCase member to read and to write for every CSS property in `mdn-data`'s index, which is every property of `StyleDesc` (the list `STYLE_PROPERTIES` in `@ghia/native/host`) and those Ghia has no style key for (`el.style.touchAction`), with the vendor-prefixed names in both spellings (`webkitMaskImage` and `WebkitMaskImage`) and `cssFloat`. A number is read as CSS has it: `10px` for a length, a plain number for `opacity`, `zIndex`, `flex`, `scale` and the like, `45deg` for `rotate`. |

A write from code makes the whole new style the element's and sends it as the framework's own style change is sent; the framework's next change of `style` is applied **property by property** onto it: a property the framework sets or changes overwrites code's, a property it had and no longer has is removed, and every other property keeps what code wrote. So a re-render that leaves `--dnd-top` alone keeps it, and one that sets `width` replaces a `width` code set. A property written by code replaces its declaration where it stands. An unchanged value is no change (nothing is sent and no `MutationObserver` record is made) unless a later declaration overlaps it, and then it moves last, as CSS has it: of two overlapping declarations the later one wins. Two declarations overlap when one covers the other (a shorthand and a longhand it covers) and when two shorthands share a longhand (`borderTop` and `borderWidth`). `el.style = "..."` sets `cssText`.

`el.id = "x"` sets the `id` prop (`getAttribute("id")`, `el.id`, native) and the framework's next render that changes or removes the `id` prop overwrites it; a render that leaves `id` as it was keeps what code set. Both writes make the `MutationObserver` record an attribute change would (`attributeName` `style` or `id`, `oldValue` the old text), and only when the text changed.

The `on*` prop and the listeners of one type and phase are one list, called in the order the DOM gives: a listener in the order it was added, the prop where it was first set (so before the listeners added after it), and a prop that is set again after it was unset last. A change of the prop replaces its handler in place. At the target the capture listeners run first, then the bubble ones, as in current browsers.

```tsx
const scroller = useRef<PublicInstance>(null)
useEffect(() => {
  const element = scroller.current!
  const onScroll = () => setOffset(element.scrollTop)
  element.addEventListener('scroll', onScroll, { passive: true })
  return () => element.removeEventListener('scroll', onScroll)
}, [])
```

A `scroll` listener is the `onScroll` event: it runs before the frame that paints the offset (see Events under Scrolling). It reports from the first paint after it was added.

### `window` and `document`

Listen above the element tree with the `window` and `document` objects the
adapters export. They are `EventTarget`-shaped:

```tsx
import { document, window } from '@ghia/react' // or '@ghia/solid'

function onKey(event) {
  if (event.key === 'k' && event.modifiers?.cmd) openPalette()
}
window.addEventListener('keydown', onKey, { capture: true })
window.removeEventListener('keydown', onKey, { capture: true })
```

Types are the DOM's lowercase names: `keydown`, `keyup`, `focusin`, `focusout`,
and `focus` and `blur` (which do not bubble, so only capture listeners hear
them). One event runs window capture, document capture, the element path,
document bubble, window bubble. The `onKeyDown` and `onKeyUp` options of
`render()` are window bubble listeners that also receive the renderer.

Importing the adapter (or `@ghia/native/host`) also installs browser globals,
so code written for the web runs unchanged: `window` is the global object,
`document` is the same `document`, and `window.addEventListener` is
`globalThis.addEventListener`. A listener added there is registered with Ghia's
`window` (so `keydown`, pointer and focus events reach it) and with the runtime's
own target, so `error`, `unhandledrejection` and `message` listeners keep
working. `scrollTo`, `scroll` and `scrollBy` scroll the document and `scrollX`, `scrollY`, `pageXOffset` and `pageYOffset` read where it is
([Document scrolling](#document-scrolling)); with no root mounted there is nothing to scroll and they read 0. Libraries that
check `typeof window` for a browser, such as TanStack Query, see a client.
`getComputedStyle`, `matchMedia` and `IntersectionObserver` are globals too, and
so is a handful of members of `window`: `innerWidth` and `innerHeight` (the window's
content size in CSS pixels, read live from the global window, the first one that mounted, and an
error before any root is mounted, as for `matchMedia`; another window's size is `windowOf(renderer).innerWidth`), `visualViewport`,
`frameElement` (`null`) and `parent`, `top` and `self` (the global object, unless the
runtime defines them). `visualViewport` has `width` and `height` equal to the inner size,
`offsetLeft` and `offsetTop` of 0, `pageLeft` and `pageTop` the document's `scrollX` and `scrollY`,
`scale` of 1, and `addEventListener` and `removeEventListener` for `resize` (a listener
added before any root is mounted is accepted, though `width` and `height` throw until one is). `window` gets
a `resize` event too: both are sent when the size of their own window changes
(not for a change of OS preference), `visualViewport` first, from one subscription that
exists only while either has a listener, and a listener added before any root is mounted
starts to hear the first one that is. The event's `target` and `currentTarget` are the
global `window`, and `visualViewport` for its own. It neither bubbles nor can be cancelled, as in Chrome.
`MutationObserver` and `MutationRecord` are globals too, with the standard's semantics.
`observe(node, { childList, attributes, characterData, subtree, attributeOldValue,
characterDataOldValue, attributeFilter })` throws a `TypeError` for the option sets the standard
rejects (none of the three kinds, `attributeOldValue` or `attributeFilter` with `attributes: false`),
and observing the same node again replaces its options. Records go to the observer in one
microtask per batch, in the order the observers were made, with `type`, `target`, `addedNodes`,
`removedNodes`, `previousSibling`, `nextSibling`, `attributeName`, `attributeNamespace` (`null`)
and `oldValue`; `takeRecords()` empties the queue and `disconnect()` drops it. An observer does not
keep the nodes it observes alive, as in the standard: an unmounted node nothing else refers to is
collected with its registration. A callback that captures the node keeps it alive for as long as
the observer is reachable, and both are collected once the observer is dropped too. The adapters report
the changes they make to their tree: a node placed or removed (a move is a removal, then an
insertion), a text change (`characterData`) and a prop change. An attribute is what `getAttribute`
reads, so a record is made only when that string changed, with the old string as `oldValue`, and
`attributeName` is the attribute's name (`tabindex` for a `tabIndex` prop, so an `attributeFilter`
of `["tabindex"]` matches): `className` is the `class` attribute, a handler, an object and `children` are no
attribute and make no record, and a change of the style, from the framework or from code, is a record for `style` with the old
`cssText` as `oldValue`. `html`, `head` and `body` are in the tree, so
`observe(document.body, { childList: true, subtree: true })` sees the app's nodes. A subtree
observer keeps hearing of changes inside a node that was removed from the subtree until its next
delivery, as in the standard. With no observer alive each hook is one integer check and no node
gets a field. Code that changes a host tree itself calls `queueChildListMutation`,
`queueAttributeMutation` or `queueCharacterDataMutation` from `@ghia/native/host` (and `recordAttributeChanges` around a prop write), whether or not an observer is alive: `queueChildListMutation` and `recordAttributeChanges` also move the counter that tells a live `getElementsBy…` list to search again
([deviations](fork/deviations.md#observers-and-content-visibility) for what is not reported).
`location`, `history`, `localStorage` and `sessionStorage` are installed too
([below](#location-history-and-storage)). Nothing else is: a missing API
throws a `ReferenceError` or gives `undefined`. The browser (wasm) build runs in a real page and installs nothing.
Installing twice is harmless. `isWebBuild`, exported by the adapters and
`@ghia/native/host`, is `true` on the browser build and `false` on the native
build; use it to tell them apart, not `typeof window`.

`document.getAnimations()` lists the CSS transitions and animations of the document's
window ([Web Animations](#web-animations)). `document.defaultView` is the global
`window` for the first window's document, and an element's `ownerDocument` is the
document of its window
([Listeners and DOM members on an element](#listeners-and-dom-members-on-an-element)).

`requestAnimationFrame(callback)` and `cancelAnimationFrame(handle)` are globals too,
and so is `ResizeObserver` (unless the runtime has one). A callback gets the time of the
frame, on the clock the frame's steps ran at, and runs in the steps before the frame
that paints what it changes: after the frame's `scroll` events and before anything is built,
so a state write or a mutation it makes is in that frame. What a callback requests runs in
the next frame, and `cancelAnimationFrame` stops a callback that has not run yet, one of
the frame that is running included. The steps run once per frame and only for a frame (a draw
that answers the display link): a `scrollTo`, a layout read or any other draw between two frames
runs no callback and no `scroll` event. An error a callback throws goes to the renderer's
error handler (`onError`), as a handler's does, and the other callbacks still run.
`requestAnimationFrame` itself never throws; callbacks wait for the window when it is not
open yet, or when a request fails.
The global one is the first window's: each window has its own list, run by the frame steps of
that window (`windowOf(renderer).requestAnimationFrame`), and the handles are unique across them.

A `window` or `document` listener hears every event that bubbles to the top of
the tree (pointer, mouse, click, wheel), whether or not any element on the path
listens. `window.addEventListener('pointermove', fn)` fires while the pointer is
over bare background, where the event's `target` is the element under it, `body`
at the least (it fills the window). Nothing fires while the
pointer is outside the window or over an `appRegion` drag area. Native produces
only the types that have a listener on `window`, `document` or an element on the
path, so adding the first listener of a type is what turns it on.

`document.activeElement` is the focused element, the same object a `ref` gives
(a React instance, a Solid `HostElement`), and `document.body` when nothing is focused,
as in a browser. It is current inside a `mousedown` handler, where it is still the element the
press is about to take focus from. Each window's document answers for its own focus: the
focused element of its window, whichever window has the focus.

`document.elementFromPoint(x, y)` and `document.elementsFromPoint(x, y)` take client
coordinates in CSS pixels from the top left of the document's window, and answer
as [`getElementsAt`](#find-what-is-under-a-point) does, with the elements a `ref` gives:
`elementsFromPoint` lists them topmost first and ends with `body` then `html`, and
`elementFromPoint` is its first, or `null` for a point outside the window (the list is
empty there). They are forced reads: the pending mutations are flushed and the window is
laid out first, so an element mounted in the same turn is found, and an element with
`pointer-events: none`, `visibility: hidden` or `display: none` is left out. A coordinate
that is not finite throws a `TypeError`, and both throw before a root is mounted.

`document.caretPositionFromPoint(x, y)`, `document.caretRangeFromPoint(x, y)`, `document.getSelection()` and `window.getSelection()`, and the `selectionchange` event they fire are described under [Editable content](#editable-content): [Selection](#selection) and [Range and StaticRange](#range-and-staticrange).

### A document per window

Every window of an app has its own `document` and its own window target (`windowOf(renderer)`, the top of its event path):
its own `<html>`, `<head>` and `<body>`, `activeElement` and `hasFocus()`, `getSelection()`, `elementFromPoint` and
`caretPositionFromPoint`, `execCommand`, `adoptedStyleSheets`, node makers, `readyState`, `visibilityState` and `hidden`
(`"visible"` while its root is mounted and the window open, as native does not report an occluded or minimized window), and
for its window target `innerWidth`, `innerHeight`, `visualViewport`, `resize`, `matchMedia`, `requestAnimationFrame` and
`cancelAnimationFrame`, `getComputedStyle`, and `scrollTo`, `scroll`, `scrollBy`, `scrollX`, `scrollY`, `pageXOffset` and `pageYOffset` of its own document. Two windows of one app are two
renderers, each with its own root (`createRoot(renderer)`), and `documentOf(renderer)` and `windowOf(renderer)` from
`@ghia/native/host` (and `@ghia/native/testing`, where a `TestRenderer` also has `.document` and `.windowTarget`) are how code
reaches them. The window target of a second window is its public `Window` object: `documentOf(renderer).defaultView` is it,
and `window.open()` returns it ([below](#windowopen-and-the-window-object)).

**The global `document` and `window` are the first window's,** for as long as its root is mounted. A second window that mounts
does not take them over. When the first window closes (the user, `closeWindow()`, the app ending) they stay its own: the global
`document` is that window's document with a fresh empty `<html>`, `<head>` and `<body>` and `visibilityState` `"hidden"`, and no
later window takes it over. When its root only unmounts (the window stays open, or a test renderer is disposed) the global ones
answer as the [document before `render()`](#dom-classes-and-the-tree) does, and the next window that mounts takes them: that is how one
test after another sees its own window as `document`. Before any window has mounted they are that document. A remount of the
same renderer (`ghia dev` reloading the entry on the same window) keeps its document object.

**An event is heard by the window it happened in.** An event in window B's tree bubbles through B's document and B's window
target and is never seen by the global `window` or `document` (unless B is the first window); a `dispatchEvent` on an element
walks the same path. `window` listeners added through the global `window.addEventListener` are the global window's; a second
window's go on `windowOf(renderer).addEventListener`. `focus`, `blur`, the state pseudo-classes and `hasFocus()` are per
window.

**`ownerDocument` follows the window.** A node's `ownerDocument` is the document of the window its root belongs to, and before
it is in one, the document whose `createElement`, `createTextNode` or `createDocumentFragment` made it (a node nothing made
belongs to the global `document`). A node no window has mounted that is inserted into another window's tree, or into an
unmounted node of another document, is adopted by that tree, as a browser adopts; `document.adoptNode()` and
`document.importNode()` do it explicitly. A node a window mounted is that window's for good: inserting it under another
window's tree throws `HierarchyRequestError`. A React node is bound to its root when it is created: React renders into a
second window's document with `createRoot(container)` or `createPortal(children, container)`, which create the nodes for the
container's window (the adapters' `render(code, container)` and `createRoot(container)`, [below](#windowopen-and-the-window-object)).

`MutationObserver` works on any node of any window. The `location`, `history` and storage below, and the shell, are the app's,
and `popstate` and `hashchange` go to the global window.

### `window.open` and the Window object

`window.open(url = "", target = "_blank", features = "")` opens a window, on the global `window` and on every `Window` object,
as in a browser. A Ghia app has one document and no page loads, so what a window can open is a blank one that the app then
renders into:

```tsx
const win = window.open('', 'inspector', 'width=480,height=320,left=900,top=120')
render(() => <Inspector />, win.document.body) // Solid: render(code, container), as solid-js/web's
createRoot(win.document.body).render(<Inspector />) // React: createRoot(container), as react-dom/client's
```

| Call | Result |
|---|---|
| `open()`, `open("")`, `open("about:blank")` with `_blank` | A new native window on the app, with a `document` whose `<html>`, `<head>` and `<body>` are empty, returned as a `Window`. It opens with the opener's title and `fonts`, and focused unless the opener's window was opened with `focus: false`. |
| the same with a name (`open("", "inspector")`) | The open window of that name (compared ASCII case-insensitively, as a browser matches target names) when there is one: it is focused and returned (`null` with `noopener` or `noreferrer`), the features are ignored. A window whose root is gone (the app unmounted it) gets a fresh root from the opener's factory first, so it can be rendered into again. A closed window, and a test window that was disposed, is not found. Otherwise a new window with that `name`. `_blank` always opens a new one. |
| `open("https://example.org/")` (`http:`, `https:`, `mailto:`, `tel:`, another origin) | Handed to the system's default handler, as a click on a link is ([the `<a>` tag](#the-a-tag)); returns `null`, and no window opens. |
| `target` `_self`, `_parent` or `_top` | The window itself: a URL navigates it as `location.assign` does ([`location`, `history` and storage](#location-history-and-storage)), and `""` leaves it as it is. Returns the window. |
| any other URL (this origin's, `data:`, `file:`...) | Throws a `NotSupportedError`: Ghia has no document loading, so open `""` and render into it. A URL that does not parse throws `SyntaxError`. `javascript:` does nothing and returns `null`. |

**Features** are tokenized as the HTML standard does, comma or space separated and case-insensitive. `width` and `innerWidth`,
`height` and `innerHeight` set the size of the window's content in CSS px (a value that is not a positive integer is ignored);
`left` and `screenX`, `top` and `screenY` place its top-left corner in [the global display space](#displays) and are used only
when both are given. `popup` is accepted and changes nothing. `noopener` and `noreferrer` open the window but return `null`
and give it no `opener`; on a named window that is found they return `null` and focus it, as a browser does. Names and values are
case-insensitive (`NOOPENER=YES`). Any other feature is ignored.

**The adapter makes the root.** A new window needs `<html>`, `<head>` and `<body>` and the node makers of the adapter that
renders into it, and those are the adapter's. `@ghia/solid` and `@ghia/react` register, for every renderer they own a root on
(`render()` and `createRoot(renderer)`), a factory that mounts an empty root on the renderer `window.open` made: an app calls
`window.open('')` and renders into `win.document.body`, with nothing registered. The root registers a window disposer of its own (`registerWindowDisposer(renderer, dispose)` from `@ghia/native/host`, which
the returned function takes back), and the window going away runs it once: the root and what the app rendered into the window
with it unmount when the window closes, the first window's root too, which is what a window the user closed while a popup stays
open does (the factory's own returned disposer, below, does the same for a custom host). `window.open` of a window with no factory (a root made by
other means) throws an `Error` that says so, and a custom host registers one itself:

```ts
import { registerWindowFactory } from '@ghia/native/host'

const unregister = registerWindowFactory(renderer, (opened) => {
  const root = mountEmptyRoot(opened) // an element source with html, head and body, and the node factory
  return () => root.unmount()         // optional: called once when the window closes
})
```

`unmountAllRoots()` (`@ghia/native/roots`, which `ghia dev` runs before it runs the entry again) closes the windows `window.open`
made, with the roots, so a reload does not leave the old popups open beside the new ones.

The adapters keep one slot for each renderer a `render()` mounts on, in `@ghia/native/host` (`renderSlotFor`, `renderSlots`,
`resetRenderSlots`): a slot is dropped when its window is gone, so a later `render()` makes a window again. `ownRenderer()` is the
renderer of the window `render()` opened itself (`undefined` before it opens and after it closes), for a test or a script that
drives the app's window.

A window a factory opened has the same factory, so its own `window.open` works. The test renderer opens test windows: a
`TestRenderer`'s `window.open` makes another `TestRenderer` (size and title from the features and the opener) and a test
registers the factory for its root. `dispose()` of a test window closes it as the user's close does: the window hears `pagehide` and `unload`, the roots its adapter
mounted in it unmount while the window is whole, and `closed` is `true`.

**The Window object** is the `GpuixWindow` of the new window's renderer (`windowOf(renderer)`); the first window's is the
global object. `window instanceof Window` holds for both. A window has:

- **Identity.** `document`, `window`, `self`, `frames`, `parent` and `top` (itself: there are no frames), `frameElement`
  (`null`), `length` (0), `opener` (the window that opened it, `null` after `noopener` or `opener = null`; it stays when
  the opener closes), and `name` (settable; what `open(url, name)` finds it by).
- **State.** `closed`, `innerWidth`, `innerHeight`, `outerWidth` and `outerHeight` (the same as the inner size: the frame is
  not measured), `screenX`, `screenY`, `screenLeft` and `screenTop` (the window's place in the global display space; `0` while it
  has no root), `devicePixelRatio` (the display's scale factor; `1` while the window has no root), `visualViewport`.
  `matchMedia`, `getComputedStyle`, `getSelection`, `requestAnimationFrame` and `cancelAnimationFrame` are the window's own.
- **Actions.** `close()` sets `closed` at once and, in a later task as a browser queues it, fires `beforeunload`, `pagehide` and
  `unload` on the window, unmounts its root and closes it (a `beforeunload` listener that cancels does not keep it open, as a
  script's close is not stopped in a browser); the document is empty once that task has run, so the handler that called `close()`
  is not unmounted under itself. `focus()` brings it forward and makes it the key window. `blur()` does nothing: nothing resigns the key
  window to another window of the app. `resizeTo(width, height)` and `resizeBy` set the size of its content. `moveTo` and
  `moveBy` do nothing: GPUI places a window when it opens and cannot move it after.
- **Events.** `addEventListener`, `removeEventListener`, `dispatchEvent` and the handler properties `onresize`, `onscroll`, `onfocus`,
  `onblur`, `onbeforeunload`, `onpagehide`, `onpageshow`, `onunload` and `onmessage`. An event of the window's own tree
  bubbles to that window and no other. The global object has the same members (`onmessage` where the runtime has none).
- **`postMessage(message, targetOrigin = "/", transfer)`** (also `postMessage(message, { targetOrigin, transfer })`) clones the
  message with `structuredClone` (a value that cannot be cloned throws `DataCloneError`) and fires a `MessageEvent` at the
  window in a later task, with `data`, `origin` the app's origin (`location.origin`) and `source` the sending window. The windows
  share one JS realm, so nothing else is needed to pass objects between them. A `targetOrigin` other than `"*"`, `"/"` or the
  app's origin drops the message, and one that is not a URL throws `SyntaxError`. `source` is the window whose event is being
  handled, and the first window outside a handler.
- **The realm's members.** What a window does not define it answers with the global object's, because there is one realm:
  `window.open(...).setTimeout`, `fetch`, `queueMicrotask`, `structuredClone`, `Promise`, `HTMLElement` and the other classes,
  `localStorage`, `sessionStorage`, `location` and `history` are the same objects. `location`, `history` and storage are the app's,
  not the window's: a `pushState` in one window moves the URL of all of them ([deviations](./fork/deviations.md#several-windows)).

**Closing.** A window closes when a script calls `close()`, when the user closes it, and when the app ends. The first two fire
`pagehide` and then `unload` on that window (`close()` fires `beforeunload` first, in a later task: `closed` is `true` at once),
once, and the root of the window unmounts with them; the app ending fires them on every window that is left. That holds for the
first window too: when the user closes it while popups stay open, its root unmounts and the global `window` hears `pagehide` and
`unload`, and the global `window` and `document` stay that closed window's. An opener that closes leaves the windows it opened
open, as in a browser, and the app ends with its last window.

**Focus.** `document.hasFocus()` is the platform's key window (`isWindowKey`), and a window listening for `focus` or `blur`
(`addEventListener` or `onfocus`) hears them, with the window as `target`, when it becomes or stops being the key window; a
window that nobody listens for costs nothing. A window opened with `GPUIX_BACKGROUND=1` ([Let an agent drive the app](#let-an-agent-drive-the-app))
emulates focus for its elements and is never key, so `hasFocus()` is `false` and no window `focus` or `blur` is sent there.

### `location`, `history` and storage

A Ghia app has one document and no page loads, so the URL is state that code owns, as in a single-page app: `window.location`,
`window.history`, `localStorage` and `sessionStorage` are installed with the other web globals, and a router written for the
browser (`@solidjs/router`, TanStack Router, React Router) runs unchanged on them. `Location`, `History`, `Storage`,
`PopStateEvent` and `HashChangeEvent` are globals too; none of the first three has a public constructor.

- **`location`** has the members of a URL: `href`, `origin`, `protocol`, `host`, `hostname`, `port`, `pathname`, `search`, `hash`,
  `toString()`, `assign()`, `replace()` and `reload()`. The URL starts at `http://localhost/`, an http origin so that
  `new URL(link.href).origin === location.origin` holds for a link a router builds, and `history.pushState` moves it.
  Setting `window.location` is setting `location.href`.
- **A fragment navigation works as it does in a browser.** `location.hash = 'x'`, `assign('#x')`, `href = '#x'` and
  `replace('#x')` (and a URL that differs from the current one in its fragment only) change the URL at once, add a history entry
  (`replace()` replaces the current one), and fire `popstate` at once, then `hashchange` in a later task when the fragment changed
  (a navigation to the current URL with a fragment fires `popstate` only). Setting `hash` to the fragment it already has does
  nothing: no entry, no event, and `history.state` stays. Setting `hash` to `''` leaves an empty fragment (`http://localhost/#`),
  which `location.hash` reads as `''`.
- **Another origin opens in the system.** Assigning an `http:`, `https:`, `mailto:` or `tel:` URL of another origin to `href`,
  `assign()` or `replace()` hands it to the system's default handler, as a click on a link does ([the `<a>` tag](#the-a-tag));
  the document and `location` stay where they are.
- **Any other navigation throws.** Assigning a URL with another path or query, or of another scheme, setting `pathname`,
  `search` and the like, and `reload()` would load a document, which Ghia has not: they throw a `DOMException` named
  `NotSupportedError` whose message says to use `history.pushState`. A URL that does not parse throws `SyntaxError`.
  A click on an `<a href>` follows the same rules ([the `<a>` tag](#the-a-tag)): a fragment link navigates, a link to another
  origin opens in the system, and any other link only warns.
- **`history`** is a session history in memory: a list of entries of `{ url, state }`, kept for the life of the process.
  `length`, `state`, `scrollRestoration` (`'auto'` or `'manual'`; other values are ignored) and
  `pushState(state, unused, url?)` and `replaceState(state, unused, url?)`, which fire no event. `state` is cloned with
  `structuredClone` (a value it cannot clone throws `DataCloneError`), and `history.state` is that clone. The `url` is
  resolved against the current URL; one of another origin throws `SecurityError`. A push discards the entries after the
  current one.
- **`history.scrollRestoration`** is the mode of the current entry: setting it changes that entry only, and an entry `pushState` makes
  starts with the mode of the one before it. Each entry also keeps the scroll position of the document (`<html>`'s `scrollLeft` and
  `scrollTop`, see [Document scrolling](#document-scrolling)) it was left at, saved when `pushState`, a traversal or a fragment
  navigation leaves it and when `replaceState` replaces it. A traversal to an `auto` entry scrolls the document there in the next frame, after
  `popstate` and the mutations its handlers made; a `manual` entry is not scrolled, and the mode is read in that frame, so a `popstate` handler that sets `manual` takes the restoration back and one that sets `auto` gives it. The history is the first
  window's, so it is that window's document that is saved and restored.
- **`back()`, `forward()` and `go(n)` traverse in a later task**, not synchronously, and `n` counts from the entry that is
  current when the task runs. Past either end they do nothing. A traversal fires `popstate` with the entry's `state`,
  and then `hashchange` (`oldURL`, `newURL`) when the fragment of the URL changed; each traversal makes a new copy of the state, so `history.state` after it is not the object an earlier read returned. `go(0)`, `go(NaN)` and `go(Infinity)` do nothing, where a browser reloads.
- **`popstate` and `hashchange`** go to `window`: `addEventListener` and `onpopstate` / `onhashchange` both work. The events
  are `PopStateEvent` (`state`) and `HashChangeEvent` (`oldURL`, `newURL`); neither bubbles nor can be cancelled, and `target` is `window`.
- **`sessionStorage`** is a `Storage` in memory, for the life of the process. A `Storage` has `getItem`, `setItem`, `removeItem`,
  `clear`, `key(n)` and `length`; keys and values are strings (anything else is converted, a `Symbol` throws `TypeError`),
  and items read and write as properties (`localStorage.theme = 'dark'`, `delete localStorage.theme`, `Object.keys(localStorage)`),
  where a name that is a member (`getItem`, `length`) reads as the member. `setItem` throws `QuotaExceededError` when the keys and values
  would hold more than 5 MiB of UTF-16 code units (5 * 1024 * 1024).
- **`localStorage`** is the same `Storage`, kept in `~/Library/Application Support/<appId>/Local Storage/localStorage.json`.
  The file is read when `localStorage` is first used. A change updates memory at once and the file is written whole (to a
  temporary file that is fsynced and renamed over it) once for a burst of changes, from a task the first one queues, as a
  browser persists storage after the call returns; the process exit, `SIGINT` or `SIGTERM` (when no listener of the app handles it; the signal then
  still ends the process) and the close of the last window write what is still waiting, and a change made during exit is
  written at once, so a crash leaves the old content or the new and a quit loses nothing. A write that fails is logged and tried again by
  the next change or the exit flush; a file that is not a JSON object of strings throws, naming the file. There is one file per
  app id and no `storage` event: Ghia has one document. Two processes with the same app id overwrite each other.
- **The app id** is the `appId` option of `ghia()` (a directory name: no slash), and by default the `name` of the
  `package.json` in the Vite root (`@scope/app` is `scope-app`). `ghia dev` and a built app (`ghia build`, compiled or not)
  get it from the plugin, which sets it before the app's first module runs. With no app id (a script run
  with Bun, a test, an app with neither option nor package name) `localStorage` is in memory for the process.

### `getComputedStyle(element, pseudoElt?)`

A read-only `CSSStyleDeclaration` of Chrome's resolved values, with camelCase members and
`getPropertyValue`, `length`, `item` and iteration, and `--custom` properties; a write throws a
`NoModificationAllowedError`. It is a forced read (the pending mutations are flushed and the
window is laid out first, see [deviations](fork/deviations.md#forced-reads)) and reads the
transitions and animations at the instant of the read. The properties are those a library reads
(`COMPUTED_STYLE_PROPERTIES`, 82 of them); any other reads `""`. Lengths are px (the used value
for `width`, `height`, `padding`, `margin` and the border widths), `transform` is `none` or a
`matrix()`, colours are `rgb()` or `rgba()`, durations are in seconds. An element that is not in
the document reads `""`. `::before` and `::after` read the style the stylesheet rules for that box declare, with the values it inherits from the element and `content` as Chrome writes it; a box no rule matches reads as one the element does not have (`content: none`). `width`, `height`, the padding and `transform` of a box that was drawn are its used values, and a box that was not reads `0px` ([deviations](fork/deviations.md#stylesheets)).

### Tab and Escape are defaults

**Tab** and **Shift+Tab** move focus through the tab order, like a browser, and
scroll the newly focused element into view: every scrolling ancestor moves to the
nearest edge, and only if the element is not already in view. A focusable element
inside the skipped content of a `contentVisibility: "auto"` element is in the tab
order too; `"hidden"` content is not. The
default runs after every handler of that keystroke, so any handler can cancel
it:

```tsx
<div
  tabIndex={0}
  onKeyDown={(event) => {
    if (event.key !== 'Tab') return
    event.preventDefault() // this Tab stays here
    insertIndent()
  }}
/>
```

Tab never types a tab character into `<input>` or `<textarea>`, also like a
browser. An editor that wants one calls `preventDefault()` and inserts it. Turn
the default off for the whole window with `render(<App />, { tabNavigation: false })`.

Escape closes the top layer, see
[Escape closes the top layer](#escape-closes-the-top-layer). Neither default
runs for a key held with Ctrl, Alt or Cmd.

### A press moves focus

A mouse press on something that is not focusable blurs the focused element, as
in a browser. `preventDefault()` in an `onMouseDown` keeps focus where it is,
which is how a Combobox item can be pressed while its input stays focused.
`onPointerDown` does not keep focus, as in browsers. On Windows and Linux the
press reaches JavaScript through a queue after native has already moved focus,
so `preventDefault()` in `onMouseDown` has no effect there.

### A cancelled `pointerdown` hides the press's mouse events

`preventDefault()` in an `onPointerDown` keeps the mouse events of that press from
firing, as in browsers (Pointer Events, "prevent mouse events"): no `mousedown`, no
`mousemove` while the button is held, and no `mouseup`, until the button is released.
`pointermove`, `pointerup`, `click` and the others still fire, and so do `contextmenu`
and `onMouseDownOutside`. The focus move of the press is not cancelled (only
`onMouseDown` does that), and `mouseover`, `mouseout`, `mouseenter` and `mouseleave`
are never held back. The rule belongs to the press, not to a button: a second button
pressed while the first is down joins it, and the next press starts afresh. A
`mousemove` with no button held is unaffected. It works on macOS and in the test
renderer; on Windows and Linux the press reaches JavaScript through a queue, so the
mouse events are not held back.

### Calling the renderer from a handler

Key and focus handlers run in the middle of a native call, and may still use the
renderer: `focusElement`, `scrollTo`, `getScrollOffset`, the clipboard,
`promptForPaths`, `getWindowSize`, `getA11yTree` and the `setWindow*` calls all
run against the window being dispatched. A handler that throws is reported like
any other event error and the next handler still runs. Handlers that trigger each
other (a `focus` handler that moves focus to an element whose `focus` handler moves
it back) stop at 16 nested calls: [deviations](./fork/deviations.md#events-and-input).

`mousedown`, `pointerdown`, `mouseup`, `pointerup`, `click` and `wheel` handlers
run the same way on macOS and in the test renderer. The input does not hold the
root view, so a handler can read anything (`getFocusedElementId`, `matches()`,
`getBoundingClientRect()` after a change made earlier in the same handler,
scroll metrics, motion values) and gets the current value, and a write
(`focusElement`, selection, motion-value writes, `setImage`, `setWindowTitle`)
applies at once. A press moves focus after its `mousedown` handlers have run, so
focus reads in them still name the element that held it before the press. Only
the calls that start another input, or drive the test app itself
(`nativeSimulate*`, `advanceTime`, `captureScreenshot`), cannot be made from a
handler.

### Imperative focus

`element.focus()` does nothing, with no focus change, no event and no scroll into view, in exactly these
cases: the element is not in a mounted root, it is not focusable (no `tabIndex`, not a focusable control, or
`disabled`), it or an ancestor is `display: none` (its `style`, a stylesheet rule or the `hidden`
attribute), it is inside `content-visibility: hidden` content, its computed `visibility` is `hidden` or
`collapse` (inherited, so a `visible` element inside a `visibility: hidden` parent does take focus, and
`inherit` and `unset` take the parent's), or it is inside an `inert` subtree. Content that
`content-visibility: auto` skips off-screen takes focus, as in Chrome. Chrome refuses these too, and a
focus trap that falls back to a popup inside a closed `[hidden]` positioner depends on it; the one case
Chrome refuses that this does not is a control inside a `<fieldset disabled>`
([deviations](./fork/deviations.md#html-tags)). The decision uses the style the element has when `focus()` is called,
with the queued mutations sent first (as a browser flushes style before `focus()`), so an element mounted in
the same tick, or one a signal just made visible, takes focus. It is one native call that walks the ancestors
once and lays nothing out ([forced reads](./fork/forced-reads.md#getcomputedstyle)), so a `focus()` after a
mutation, as a roving-focus menu makes on every key, costs the same at any depth. `renderer.focusElement(id)`
takes the same decision and returns whether focus was asked for. A press focuses natively and needs no
check: a `display: none` element cannot be pressed, and a label click's focus of its control is not checked.

`focus()`, `blur()`, `focusNext()`, `focusPrevious()` and the `within` variants fire
their `blur`, `focusout`, `focus` and `focusin` events before they return, on
macOS and in the test renderer, so a handler that moves focus hears them before
its next line (a focus handler may move focus again). The focus a mouse press, an
`autoFocus` mount and a frame cause is delivered the same way, and
`document.activeElement` already names the new element: after the `mousedown`
handlers and their `preventDefault()`, before the press returns; inside the commit
that mounts the element; before the frame that noticed it returns. On Windows and
Linux all of them are queued.

A `mousedown` handler that mounts an `autoFocus` element (a popup opened on
press) therefore loses its focus to the pressed element, as on the web: the press
takes focus after the handlers. Call `preventDefault()` on the `mousedown` to keep
it where the popup put it.

`focusNext()` and `focusPrevious()` move along GPUI's tab order and scroll the new
focus into view like Tab does: every scrolling ancestor moves to the nearest edge,
and only if the element is not already in view.
`focusNextWithin(id)` / `focusPreviousWithin(id)` wrap inside that subtree and do
not scroll. `getFocusedElementId()` returns the host id, or `null`. Browser focus requests made
while WebGPU opens are queued and applied after the first focus handles exist. If
several requests arrive before that render, the latest request wins.

Element refs have the DOM focus methods (React instances and Solid
`HostElement`):

```tsx
const buttonRef = useRef(null)

buttonRef.current.focus()                       // scrolls it to the nearest edge, if it is out of view
buttonRef.current.focus({ preventScroll: true })
buttonRef.current.blur()                        // no-op unless it is focused
buttonRef.current.matches(':focus-visible')

<div ref={buttonRef} tabIndex={-1}>Focused on demand</div>
```

`matches()` is the DOM's, so any selector works (see [DOM classes and the tree](#dom-classes-and-the-tree)),
and `:focus`, `:focus-visible`, `:focus-within`, `:hover` and `:active` read the focus and pointer
state of the window. Removing `tabIndex` removes the element from the focus order and
blurs it if it was focused.

`:focus-visible` follows Chrome's heuristic (see [Focus styles](#focus-styles)).
A script focus (`focus()`, `autoFocus`, `focusElement`) changes nothing in it and
reads it: it matches unless the mouse was the last to focus an element and no key
has gone down since. A fresh window, a Tab, or a press on blank body leave it
matching, so a script-focused button on a fresh window has the ring, as in Chrome.
After a click on a button, `focus()` on another shows none, even if the click
landed on a text field in between.

The same holds on an element with a `transition` or an `animation`: `focus`, `focusWithin`,
`hasFocusVisible`, `focusVisible` and the pointer states match exactly as without one and
fold in the same order (the pointer states, then `focus`, `focusWithin`, `hasFocusVisible`,
`focusVisible`), and the style transitions in, one declared in a focus style included.

## Headless controls

The built-in controls are **unstyled primitives**, not a fixed component
library. Use them like Radix primitives in shadcn: import a primitive namespace,
wrap and style it in a local file, then import those local components throughout
the app.

```text
@ghia/react/select ► components/ui/select.tsx ► application screens
  native behavior       local styles/variants       product-specific use
```

Each primitive has a dedicated namespace entry point:

| Import | Main parts |
|---|---|
| `@ghia/react/button` | `Button`, `buttonProps` |
| `@ghia/react/select` | `Root`, `Trigger`, `Value`, `Content`, `Item` |
| `@ghia/react/combobox` | `Root`, `Input`, `Content`, `List`, `Item`, `Empty` |
| `@ghia/react/tooltip` | `Provider`, `Root`, `Trigger`, `Content` |
| `@ghia/react/dialog` | `Root`, `Trigger`, `Portal`, `Backdrop`, `Popup`, `Title`, `Description`, `Close` |
| `@ghia/react/floating` | `FloatingLayer`, `renderSlot` |

### Build a local Select

Create `components/ui/select.tsx`. This file is application code, so it can be
copied and changed without waiting for Ghia to add a theme option:

```tsx
import * as React from 'react'
import * as SelectPrimitive from '@ghia/react/select'

export const Select = SelectPrimitive.Root
export const SelectValue = SelectPrimitive.Value
export const SelectGroup = SelectPrimitive.Group

export const SelectTrigger = React.forwardRef<
  React.ElementRef<typeof SelectPrimitive.Trigger>,
  SelectPrimitive.SelectTriggerProps
>(({ style, ...props }, ref) => (
  <SelectPrimitive.Trigger
    ref={ref}
    {...props}
    style={(state) => ({
      width: 220,
      height: 36,
      padding: 8,
      backgroundColor: state.open ? '#334155' : '#1e293b',
      borderRadius: 8,
      ...(typeof style === 'function' ? style(state) : style),
    })}
  />
))

export const SelectContent = React.forwardRef<
  React.ElementRef<typeof SelectPrimitive.Content>,
  SelectPrimitive.SelectContentProps
>(({ style, ...props }, ref) => (
  <SelectPrimitive.Content
    ref={ref}
    sideOffset={6}
    {...props}
    style={{
      width: 220,
      maxHeight: 240,
      overflowY: 'scroll',
      padding: 4,
      backgroundColor: '#0f172a',
      borderRadius: 8,
      ...style,
    }}
  />
))

export const SelectItem = React.forwardRef<
  React.ElementRef<typeof SelectPrimitive.Item>,
  SelectPrimitive.SelectItemProps
>(({ style, ...props }, ref) => (
  <SelectPrimitive.Item
    ref={ref}
    {...props}
    style={(state) => ({
      padding: 8,
      opacity: state.disabled ? 0.4 : 1,
      backgroundColor: state.highlighted
        ? '#334155'
        : state.selected
          ? '#1e3a5f'
          : '#0f172a',
      ...(typeof style === 'function' ? style(state) : style),
    })}
  />
))
```

Pass **`items`** on `Root` when `SelectValue` should show a label while the
menu is closed. Keyboard nav reads the mounted `SelectItem` children. A styled
wrapper around `Item` is fine. Without `items`, `SelectValue` shows the raw
value.

```tsx
import {
  Select,
  SelectContent,
  SelectGroup,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from './components/ui/select'

const models = [
  { value: 'sonnet', label: 'Sonnet' },
  { value: 'opus', label: 'Opus' },
]

<Select items={models} value={model} onValueChange={setModel}>
  <SelectTrigger>
    <SelectValue placeholder="Select a model" />
  </SelectTrigger>
  <SelectContent>
    <SelectGroup>
      {models.map((item) => (
        <SelectItem key={item.value} value={item.value}>
          {item.label}
        </SelectItem>
      ))}
    </SelectGroup>
  </SelectContent>
</Select>
```

The trigger is a tab stop, also with `asChild`, unless the part or its child
sets its own `tabIndex`. Opening the Select focuses its content. `Up`, `Down`,
`Ctrl+P`, `Ctrl+N`, `Enter`, and `Escape` control the menu. Escape goes through
the [layer stack](#escape-closes-the-top-layer). The popup is modal
like Base UI: Tab does not leave it. Closing with the keyboard or a selection
restores focus to the trigger. A press outside closes it and leaves focus where
the press put it. Disabled items are skipped.

GPUI does not bubble clicks. Use `asChild` when a styled row paints the item
fill, so that row becomes the real hit target:

```tsx
<SelectItem value="opus" asChild>
  <MenuRow>Claude Opus 4.6</MenuRow>
</SelectItem>
```

The child must forward its ref and host props. `ComboboxItem` supports the same
pattern.

### Style Combobox and Tooltip the same way

Start their local files from namespace imports too:

```tsx
// components/ui/combobox.tsx
import * as ComboboxPrimitive from '@ghia/react/combobox'

// components/ui/tooltip.tsx
import * as TooltipPrimitive from '@ghia/react/tooltip'
```

The application still uses compound components, not one large configuration
object:

```tsx
<ComboboxPrimitive.Root items={['Next.js', 'SvelteKit', 'Astro']}>
  <ComboboxPrimitive.Input style={{ width: 220, height: 36, padding: 8 }} />
  <ComboboxPrimitive.Content style={{ width: 220 }}>
    <ComboboxPrimitive.Empty>No frameworks found.</ComboboxPrimitive.Empty>
    <ComboboxPrimitive.List>
      {(item) => (
        <ComboboxPrimitive.Item key={item} value={item}>
          {item}
        </ComboboxPrimitive.Item>
      )}
    </ComboboxPrimitive.List>
  </ComboboxPrimitive.Content>
</ComboboxPrimitive.Root>
```

```tsx
<TooltipPrimitive.Provider delayDuration={350}>
  <TooltipPrimitive.Root>
    <TooltipPrimitive.Trigger asChild>
      <div tabIndex={0} style={{ padding: 8 }}>Copy</div>
    </TooltipPrimitive.Trigger>
    <TooltipPrimitive.Content side="top" sideOffset={6}>
      Copy message
    </TooltipPrimitive.Content>
  </TooltipPrimitive.Root>
</TooltipPrimitive.Provider>
```

Combobox uses the native input for text editing, IME, clipboard, and focus.
Focus leaving the input closes the popup, so a Tab that moves focus closes it and
a prevented Tab keeps it open. Combobox and Tooltip triggers
are tab stops like the Select trigger. Tooltip `asChild` preserves the child ref
and merges trigger behavior into that host element. The child's own handlers
run first. All floating content uses GPUI's deferred `anchored()` layer,
snaps inside the window, and sits above the controls behind it, so those controls
are not hit where the content is.

### Overlay menus

Menus, tooltips, and dialogs must use **`SelectContent`**, **`ComboboxContent`**,
or `<anchored deferred>`. Those paint in a later pass, on top of
`<virtual-list>` and the rest of the page.

A `position: "absolute"` card that overflows out of the composer sits **under**
the virtual list. The list paints after the composer, so you still see the
markdown through the menu, and clicks hit the text behind it.

```tsx
<Select items={[{ value: 'flash', label: 'DeepSeek V4 Flash' }]} value={model} onValueChange={setModel}>
  <div style={{ position: 'relative' }}>
    <SelectTrigger>
      <SelectValue />
    </SelectTrigger>
    <SelectContent side="top" sideOffset={4} style={{ backgroundColor: '#232323' }}>
      <SelectItem value="flash">DeepSeek V4 Flash</SelectItem>
    </SelectContent>
  </div>
</Select>
```

Give every overlay an **opaque** fill (`#232323`, not `#23232399`).
`FloatingLayer` defaults to `#1A1A1A`. Item rows should use the same solid
color, or a solid hover color. A `#00000000` child on a blurred window punches
through Metal to the desktop.

A raw `<anchored>` with no fill in its style paints `#1A1A1A`. Set
`backgroundColor: "transparent"` to paint nothing, as `Dialog.Portal` does.

`<anchored>` placement follows floating-ui. With `side`, `align`, `gap` and
`offset` it opens on `side` of its parent (the trigger). When that side runs
out of room in the window it opens on the opposite side with the same `gap`,
or on the side with more room if neither fits (`fit="flip"`, the default;
`fit="snap"` never flips), then slides along the other axis to stay inside the
window, `snapMargin` away from its edges. `align="center"` centers on the
trigger. `onPlacement` fires with `{ side, align, availableWidth,
availableHeight, anchorWidth, anchorHeight }` (whole pixels, the last two being
the trigger's border box) when any of them changes. Placement is recomputed on
every layout, so the side changes live as the trigger scrolls, the window
resizes or the layer's content changes size. `onPlacement` reaches JS after the
frame it was measured in, so a `maxHeight` set from it applies a frame later and
the popup's first frame is laid out at its full content height; use
`constrainToAvailable` (below) for a cap that holds from the first frame. A direct child of `<anchored>` can
size or offset itself from the trigger with `width`, `minWidth`, `maxWidth`,
`height`, `minHeight`, `maxHeight`, any `margin*` or `top` / `right` / `bottom`
/ `left` set to `"anchor-size(width)"` or `"anchor-size(height)"`, resolved
natively (a trigger that has already painted is measured from that frame, so
the child is right in its first frame; under a trigger that has not, the child
is transparent for the one frame before the trigger is first measured). And
`constrainToAvailable` caps the layer's `maxWidth` / `maxHeight` to that room
natively on every layout, with no JS round trip. An explicit `anchor` corner
keeps the older corner-based placement.

An `<anchored>` lays its children out as a box with the `display` its style gives
it (`flex`, `grid`, `block`, with `flexDirection`, `gap`, `gridTemplateColumns` and
the rest), and its children are the items of that box: a `zIndex` on a child of
a `flex` or `grid` one stacks as it does on any item, without a `position`. With no
`display` it is a flex column; with `display: "flex"` and no `flexDirection` it is a
row, as in CSS.

`fill="window"` makes an `<anchored>` cover the whole window, like
`Dialog.Portal`. Native reads the viewport size every frame, so the layer
follows a resize in the same frame. It ignores `position`, `side`, `align`,
`anchor`, `offset`, and `fit`.

```tsx
<anchored fill="window" style={{ backgroundColor: 'transparent' }}>
  <div style={{ position: 'absolute', top: 0, right: 0, bottom: 0, left: 0 }} />
</anchored>
```

`FloatingLayer` copies uniform and per-corner border radii to its anchored
surface, so rounded Select, Combobox, and Tooltip content does not show square
corners behind it. It also puts `visibility` and `opacity` on that outer surface
so the fallback fill follows them without multiplying nested opacity.
`pointerEvents: "none"` makes the anchored layer transparent to the pointer.
Backgrounds, borders,
shadows, overflow, and layout remain on the inner content to avoid double paint
or changed popup geometry.

### Which element gets a pointer event

Ghia hit-tests like the DOM. The pointer's **target** is the topmost element
under it, whatever that element paints or has a listener for, and the event
then runs along the target's ancestors in the tree you wrote: capture from the
root down, the target, bubble back up. A `div` with no fill, a transparent
overlay and an absolutely positioned card are all targets where they are, and
none of them hides its ancestors, which still get the event as bubbling and
are still hovered. A card positioned outside its parent's box is still in the
parent's subtree, so the parent's `onMouseEnter` fires when the pointer moves
onto the card.

An `<anchored>` layer paints in a later pass, over the page, but its events
bubble to the element it is declared under, as a React portal's do. The layer
is a target where it paints, so it is hit before what it covers. Under a
[transform](#transforms) the layer is not turned with its trigger and is placed
against the trigger's transformed box.

Set **`pointerEvents: "none"`** to make an element never the target. The pointer
reaches whatever is under it. It **inherits**: a descendant of a `none` element
is also not a target until one sets **`pointerEvents: "auto"`**, which is how a
clickable control sits inside a `none` layer. An element with `none` stays in
the path of an event whose target is one of its descendants, so its own
listeners still hear it.

Text is hit by its glyphs. A paragraph is one painted string, so the topmost
element over it is the element that holds it, and the inline `<span>`
under a glyph is the target instead (see [Events on inline boxes](#events-on-inline-boxes)).

A filled child of a click target (switch thumb, radio dot, check icon) needs no
special care: a click on it bubbles to the parent's `onClick` like any child's.
Give it `pointerEvents: "none"` only if you want the pointer to treat it as part
of the parent.

A box's own rounded corners are excluded from hit testing, as in a browser: a
pointer over the rounded-away corner of a `borderRadius` box does not hit it
and reaches what is underneath, whatever its `overflow`. The cut is the box's
own: a child that covers the corner is still hit through its own box.
`overflow` other than `visible` also cuts the box's content at the radius, and
`clipPath` clips the box and everything inside it.

> [!IMPORTANT]
> This changes three rules from earlier versions. A filled or absolutely
> positioned `div` no longer blocks what is behind it from hover: it is only the
> target where it paints. `pointerEvents: "auto"` no longer stops the wheel. And
> `<anchored>` has no `occlude` prop: set `pointerEvents: "none"` to let the
> pointer through. The wheel itself is unchanged.

### Portals

`createPortal(children, target)` mounts `children` as the children of an element
that is already mounted, wherever the calling component sits in the tree. Use it
for a toast layer, a drag preview, or any content that belongs to another part of
the window. Context still flows from the caller, as in React DOM.

Take `target` from a `ref` and render the portal once it is set. A portal into an
element that has not mounted has nowhere to attach.

```tsx
import { createPortal, type PublicInstance } from '@ghia/react'

function Screen() {
  const [layer, setLayer] = useState<PublicInstance | null>(null)
  return (
    <>
      <div ref={setLayer} style={{ position: 'absolute', top: 0, right: 0, bottom: 0, left: 0 }} />
      <Sidebar>{layer && createPortal(<Toast />, layer)}</Sidebar>
    </>
  )
}
```

The portal's children are appended after whatever the target already holds, and
React keeps them in key order among themselves. `target` may be an element of
another window: `createPortal(<Palette />, win.document.body)` renders the component's content in the window `window.open('')`
gave, follows the calling component's state and context, and is removed with it. The nodes are created for the target's window,
and that window's batch is sent when the commit ends, in a microtask rather than inside the commit.

For floating menus that must paint above a `<virtual-list>`, use
[`<anchored>`](#overlay-menus) rather than a portal: a portal changes where
elements live in the tree, not the order gpui paints them in.

### Measure an element

`element.getBoundingClientRect()` returns the element's border box in window
coordinates, like the DOM: `{ x, y, width, height, top, left, right, bottom }`.
It is never stale. Mutations your framework has queued are sent first (Solid
sends in a microtask, React at commit) and the window is laid out synchronously
if anything changed, without painting, as a browser forces layout. The first
read after a mount, or a read right after a style change in the same turn,
answers for the tree as it is, and the next frame draws once however many reads
came before it. A layout a read forces does not advance time: it samples
animations, transitions and motion values at the instant of the last draw, as a
browser's animation clock stands still between frames, so a handler that reads
layout from a `change` event cannot make the animation it listens to run ahead.
A scroll offset write does not make a read of `scrollTop` or `scrollHeight` lay
out (a read of bounds does, the children moved). An
element with no box (not mounted, not painted) returns a zero
rect, as in the DOM.

```tsx
const ref = useRef<PublicInstance>(null)
useLayoutEffect(() => {
  const { width } = ref.current!.getBoundingClientRect()
}, [])
```

Two reads in one turn see the same frame: a window with nothing pending does not
redraw, so the offset between a parent and a child stays constant under a moving
ancestor.

A read right after a write that cannot move a box lays nothing out, as in Chrome. A
motion value that drives only `opacity`, `boxShadow` or a colour (`color`,
`backgroundColor`, a border, outline, text decoration, scrollbar or selection colour) is
such a write, so reading a rect on every frame of a fade costs a read and not a layout. A
value that drives a size or an inset, or that a transform or a follower computes one from,
and every state commit, hover, scroll or resize, make the next read lay the window out.

The rect is the layout, as in Chrome, and not the box that is painted: `x`, `y`, `width`
and `height` are fractions of a pixel, cut down to a multiple of 1/64 of a device pixel (1/128 px at
2x) as a browser's `LayoutUnit` is (a `width: "33.3333%"` of 100 px is 33.328125, a `width: 100.4` is
100.390625, and a box after a text starts where the text ends, say 69.3125). Painting, hit testing and the pointer's
`clientX`, `offsetX` and `offsetY` use the box snapped to device pixels and are
unchanged. `ResizeObserver` sizes, `IntersectionObserver` rects, `onLayout`, the
bounds of a `<span>` and `getElementsAt` read the same boxes. The integer members are
rounded as Chrome rounds them: `clientWidth`, `clientHeight`, `scrollWidth` and
`scrollHeight` (see [Scrolling](#scrolling)) are the padding box and the scrollable overflow
rounded half up, `clientLeft` and `clientTop` of `getElementBounds` are the border
widths, which are whole device pixels, rounded half up,
and `scrollTop` and `scrollLeft` are as they were. A few cases of a
percentage, a flex share or a text are still a unit off Chrome's, the scroll offset an element is placed
at is a whole device pixel, and a box that is not a scroller reports its padding box as `clientWidth` and the
same number as `scrollWidth`: [deviations](./fork/deviations.md#layout).

`renderer.getElementBounds(id)` is the raw read on the live `GpuixRenderer` and
on the test renderer. It does the same flush and layout, and returns `null`
instead of a zero rect when the element has no box. `<input>` reports its border
box like every other element. The browser (wasm) build still answers from the
last painted frame. An element inside a `contentVisibility` subtree that is skipped
gets its true box too (see [Skipping content](#skipping-content-with-contentvisibility)).

### Observe size and visibility

`ResizeObserver` and `IntersectionObserver` follow the DOM. Export them from
`@ghia/react` or `@ghia/solid` and pass a host element (a React `ref`, a Solid
`ref`) where the DOM takes an `Element`. They are not installed as globals.

```tsx
const observer = new ResizeObserver((entries) => {
  for (const entry of entries) setWidth(entry.contentRect.width)
})
useEffect(() => {
  observer.observe(ref.current!, { box: "border-box" })
  return () => observer.disconnect()
}, [])
```

`ResizeObserver` calls back with `entries` (`target`, `contentRect`,
`borderBoxSize`, `contentBoxSize`) and the observer. The sizes are fractions of a
pixel, as layout has them (see [Measure an element](#measure-an-element)); so are
the rects of an `IntersectionObserver` entry. The first callback follows
`observe()` for an element that is not 0 by 0, then one per change of the
observed box (`"content-box"`, the default, or `"border-box"`). The content box
is the border box minus the element's laid-out `padding` and border, so `em`, `calc()`
and a `hover`, `active` or focus style (or a transition) that changes them are exact and
report too. An element that has no box
(`display: "none"`, a virtual list row outside its window) reports 0 by 0. A
`visibility: "hidden"` element keeps its box and reports its size.
`device-pixel-content-box` throws a `TypeError`.

`IntersectionObserver` takes `{ root, rootMargin, threshold }`. `root` is a host
element, or `null` or a `Document` (`document`, `element.ownerDocument`) for the
window; `observer.root` returns what was passed, and anything else throws a
`TypeError`. Entries have `isIntersecting`,
`intersectionRatio`, `boundingClientRect`, `intersectionRect`, `rootBounds`,
`time` and `target`. Each target gets an entry after `observe()` (an element
that never paints reports not intersecting) and then one per threshold crossing
or `isIntersecting` flip. As in Chrome, an intersection under the first threshold
reports `isIntersecting: false` (with its `intersectionRatio`), so `threshold: 0.5`
means half of the target shows. The intersection is the target's border box clipped by
every ancestor's `overflow` between it and the root, then by the root. For an
`absolute` target those are the ancestors from its containing block up, and a
`fixed` one is clipped by none. The `overflow` and `position` are the ones each
ancestor is painted with, so a `hover` style that makes an ancestor `relative`
with `overflow: hidden` clips its absolute targets while it applies. As in the DOM, an element root and an `overflow` ancestor clip at their padding box: a
target that lies entirely under their border does not intersect, and `rootBounds`
is the root's padding box.
`rootMargin` takes 1 to 4 lengths in `px` or `%` (a percentage is of the padding
box), and with no `root` it can reach past the window edge, which does not clip
the target. The test is geometry only, so
a `visibility: "hidden"` target still intersects.

Callbacks run once per batch of a frame's reports, after the frame, so state set
in one paints a frame later; `onScroll` is the exception, which runs before the frame
it reports (see `onScroll` under Scrolling, Events). A frame's reports arrive in the order of the DOM's
rendering steps: `onScroll` events first, then `onLayout` handlers and the
`ResizeObserver` callbacks (`onLayout` is `ResizeObserver` for an element), then the
`IntersectionObserver` callbacks. `onScroll` and `onLayout` run in document order
(`onScroll` in paint order). Observer callbacks run in the order the observers were
created, and the entries of one observer are in the order its targets were observed
(`observe()` again moves a `ResizeObserver` target to the end), as the specs say.
Observations are made when a frame is presented, never by a read of layout:
`getBoundingClientRect`, a `scrollTop` write and the other reads lay out and deliver nothing, and the change they laid out is reported by the next frame, after that frame's `onScroll` event, as the DOM runs its scroll steps before the resize observations. `observe()` reads no layout: every observation
started since the last frame is probed together in the next step, so any number
of observers started by one commit cost one draw. Each observer gets its own
initial entry for a target, also when another observer already watches it. Observing an element that is not mounted yet is
allowed, as in the DOM: it reports once it has a box, and an `IntersectionObserver`
first reports it as not intersecting. An element that is removed behaves like one
that lost its box: `ResizeObserver` reports 0 by 0 and `IntersectionObserver`
reports `isIntersecting: false`, once, and nothing after that. The report comes with the
next frame that is presented, not with a layout read in between. Call `unobserve` or
`disconnect` to release it.

A target inside [skipped](#skipping-content-with-contentvisibility) `contentVisibility`
content has no box to observe, and the observers do not build the content to find one. A
`ResizeObserver` reports nothing for it while it is skipped (no 0 by 0 when the content
hides), keeps the size it last reported, and reports on show only if the size differs; a
target that was never rendered reports once when it shows. An `IntersectionObserver`
reports it as not intersecting with an empty rect at (0, 0) in `hidden` content, and the
real geometry on show; in `auto` content it does so for a target that was never laid out
and keeps the last rect of one that was. A `getBoundingClientRect` that forces the content
delivers nothing and changes no size reported. `display: none` and a removed element are
still 0 by 0.

Observers work on `<div>`, `<span>`, `<input>`, `<textarea>`, `<img>`, `<svg>`,
`<anchored>`, `<code-block>`, `<diff>` and `<markdown>`. `<virtual-list>` itself does not
report; its rows do, and a row outside the window reports as not painting.

### Find what is under a point

`getElementsAt(x, y)` returns the ids of the elements whose last box (as laid out, not
snapped; see [Measure an element](#measure-an-element))
holds a window point, topmost first, like the DOM's `elementsFromPoint`. It
works on the live `GpuixRenderer` and on the test renderer.

```tsx
const [topmost] = renderer.getElementsAt?.(event.x, event.y) ?? []
```

It answers from the last frame, so an element that did not paint (outside a
virtual list's window) is never listed, and neither is one with
`visibility: "hidden"` (a descendant with `visibility: "visible"` is). The
styles it reads (`visibility`, `pointerEvents`, `overflow`, `position`, `zIndex`,
`opacity` and the other effects that make a stacking context, `display`) are the
ones each element was painted with, so a `hover`, `active` or focus state, a
group or `has*` state, an `@container` block, a transition, a CSS animation or a
`motion` value that changes them counts, as `document.elementsFromPoint` does.
A deferred [`<anchored>`](#overlay-menus) layer is listed too, below what it holds.
A [transformed](#transforms) element is listed where it is drawn, in perspective too (a point at or behind the
horizon lists nothing of it), and not while `backfaceVisibility: "hidden"` hides it.
`overflow: hidden` and
`scroll` clip what lies outside them (not an `absolute` or `fixed` descendant whose
containing block is outside), `pointer-events: none` is skipped (and
inherited, until a child sets `auto`), and a deferred
[`<anchored>`](#overlay-menus) layer comes first, ordered by `priority`,
because gpui paints it after the tree and outside the clip of its ancestors.
Beyond that, the order is the paint order of [stacking contexts](#layout-like-css):
a positioned element, a flex or grid item with a `zIndex` and a translucent one
are listed by `zIndex` in the nearest context, however many static boxes sit
between, and everything else in tree order.

### Button

A `div` with `onClick` is not reachable with Tab and ignores the keyboard; the
native [`<button>`](#the-button-tag) is, with Chrome's default look and its form
behaviour. `Button` is the [Base UI Button](https://base-ui.com/react/components/button)
for a button you style, in the Base UI shape: a `div` that adds `focusableWhenDisabled`,
`asChild` and a style that is a function of its state:

```tsx
import { Button } from '@ghia/react/button'

<Button onClick={save} disabled={saving} style={(state) => ({ opacity: state.disabled ? 0.5 : 1 })}>
  Save
</Button>
```

| Behavior | Detail |
|---|---|
| Tab stop | `tabIndex` 0, `role="button"` |
| `onClick` | Press, **Enter** on key down (not on repeat), **Space** on key up. A key clicks the element, so the handler gets a [click without a pointer](#click-without-a-pointer) |
| `disabled` | No `onClick`, leaves the Tab order |
| `focusableWhenDisabled` | Stays in the Tab order while disabled, for a busy "Saving…" button |
| `asChild` | Merges the behavior into your own element |
| `style` | Object, or a function of `{ disabled }` |

`buttonProps(behavior, renderer)` returns the same props for your own parts; `renderer` is
`useGpuixRequired()`, and it delivers the key's click.
`Dialog.Trigger` and `Dialog.Close` are built on it.

### Dialog

Same parts as [Base UI Dialog](https://base-ui.com/react/components/dialog):

```tsx
import * as Dialog from '@ghia/react/dialog'

<Dialog.Root>
  <Dialog.Trigger>Settings</Dialog.Trigger>
  <Dialog.Portal>
    <Dialog.Backdrop style={{ backgroundColor: '#00000080' }} />
    <Dialog.Popup style={{ width: 420, padding: 16, backgroundColor: '#232323' }}>
      <Dialog.Title>Settings</Dialog.Title>
      <Dialog.Close>Done</Dialog.Close>
    </Dialog.Popup>
  </Dialog.Portal>
</Dialog.Root>
```

| Part | Behavior |
|---|---|
| `Root` | `open`, `defaultOpen`, `onOpenChange`, `modal` (default `true`), `disablePointerDismissal` |
| `Trigger` | Tab stop. Click, Enter, or Space opens |
| `Portal` | Full-window deferred layer (`<anchored fill="window">`). Follows a resize in the same frame. Paints over `<virtual-list>`. Centers its children by default. Modal: blocks clicks and the wheel behind it |
| `Backdrop` | A click closes the dialog. The press and the release both land on it, so a press that starts or ends in the popup does not |
| `Popup` | Moves focus in on open and out on close. Modal: Tab and Shift+Tab stay inside |
| `Close` | Tab stop. Click, Enter, or Space closes |

`initialFocus` and `finalFocus` on the Popup choose where focus goes, like
Base UI:

```tsx
<Dialog.Popup initialFocus={searchRef} finalFocus={composerRef}>
```

| Value | `initialFocus` (open) | `finalFocus` (close) |
|---|---|---|
| unset / `true` | The popup itself, so the first Tab enters it | The trigger, else the element focused when the popup opened |
| ref or element | That element | That element |
| `false` | Focus stays | Focus stays |
| function | Returns one of the above. `null` means the default | Same |

The default for `initialFocus` differs from Base UI, which picks the first
tabbable element. GPUI's tab order exists only after the popup has painted,
so Ghia focuses the popup and lets the first Tab walk that order
([deviations](./fork/deviations.md#base-ui)).

A dialog opened from app state, with no `Trigger`, still returns focus: the
Popup records the focused element before it mounts.

`initialFocus` beats an `autoFocus` inside the popup. Pass the field as
`initialFocus` instead.

Nested dialogs follow the layer stack. When both open in one update, the inner
one takes focus. When both close in one update, focus goes to the outer one's
return target.

A Select or Tooltip inside the Popup opens above it, and Escape closes it first.

### Escape closes the top layer

Every open Dialog popup, Select, Combobox, and Tooltip is on one **layer stack**
per window. Escape closes only the most recently opened layer, even when nothing
is focused. It is a default action, like Tab, so any `onKeyDown` can keep it
open:

```tsx
<Dialog.Popup
  onKeyDown={(event) => {
    if (event.key === 'Escape' && dirty) event.preventDefault()
  }}
/>
```

A custom overlay joins the same stack with `DismissableLayer`. Mount it only
while the overlay is open:

```tsx
import { DismissableLayer } from '@ghia/react' // or '@ghia/solid'

{open && (
  <DismissableLayer onEscapeKeyDown={() => setOpen(false)}>
    <anchored deferred>{/* overlay */}</anchored>
  </DismissableLayer>
)}
```

A layer mounted inside another is always above it, even when both open in the
same commit. `DismissableLayer` also takes `initialFocus()` and
`finalFocus(previous)`, which return an element id or `null`. The stack calls
them in stack order, so only the top layer takes focus on open. The queued mutations are sent first, so a target
mounted, shown or made focusable in the same update as the layer is judged by what it has now.
`focusElementById(renderer, id)` from `@ghia/native/host` does the same for code that calls `renderer.focusElement(id)` itself.

Framework-free code uses `pushDismissLayer(renderer, layer, { previousFocus })`
with a `parent` field, and calls the returned function when the layer closes.

### Trap Tab inside a custom panel

`Dialog.Popup` already does this. For your own panel, prevent the default Tab,
then wrap inside it with `focusNextWithin` / `focusPreviousWithin`.

```tsx
function onKeyDown(event: KeyEvent) {
  if (event.key !== 'Tab' || !panel) return
  event.preventDefault()
  if (event.modifiers?.shift) renderer.focusPreviousWithin?.(panel.nativeId)
  else renderer.focusNextWithin?.(panel.nativeId)
}

<div ref={setPanel} onKeyDown={onKeyDown}>
  <div tabIndex={0} autoFocus>Ok</div>
  <div tabIndex={0}>Cancel</div>
</div>
```

## Text selection

Every text Ghia paints is **selectable and copyable**, including text inside
`<code-block>`, `<diff>` and `<markdown>`. A drag that starts in a heading and ends
inside a fenced code block selects everything between; Cmd+C copies it joined in
document order.

There is nothing to opt into. A tap does not select. Only a drag does.
To opt *out* — toolbars, buttons, line-number gutters — set
`userSelect: "none"`, which inherits like the CSS property:

```tsx
<div style={{ userSelect: 'none' }}>
  <div>toolbar label, never selected</div>
</div>
```

![Text selected across markdown blocks](./images/selection.png)

Read the selection from the renderer, or react when it changes:

```tsx
render(<App />, {
  onSelectionChange(event) {
    setCopied(event.value ?? '')
  },
})

renderer.getSelectedText()   // joined text, or null
renderer.clearSelection()
```

`onSelectionChange` is a **window-level** callback on `render()` / `createRoot()`,
the same attachment as `onKeyDown`. Text selection is app-wide, not per element.
It fires once when the selected ranges change, including a clear to empty
(`value` is then omitted). An unchanged frame does not fire.

The event is a `RootEvent`, an event with no propagation. `value` is the joined selected text.

This is the selection of painted text. Code that selects nodes (`getSelection()`, a click in a `contenteditable`) makes a [selection of nodes](#selection) instead, and the two replace each other.

Selection works because each painted text element registers itself into a
per-frame registry. A drag anchored in one element resolves against that
registry into per-element spans: partial in the anchor and head, whole for
everything between.

As in a browser, the range, the wash and the copied text follow **document
order**: the order of the elements in the tree, not the order they paint in.
A `position: relative` element, a `zIndex` or a flex `order` moves what is
painted on top, not where the text sits in the selection. Only the hit test
follows paint order, so a press lands on the topmost text under the pointer.

<details>
<summary>Why not one big text element, like Zed?</summary>

Zed's markdown selects continuously because its whole document is a single
element over one text model. Ghia renders a *tree* of text elements, so it
rebuilds that continuity at paint time instead. The mechanism is ported from
[Comet](https://github.com/zeronsh/comet) (MIT), which faced the same problem.
</details>

## Editable content

A `contenteditable` element is an editing surface as on the web, so an editor written for the DOM (Lexical is the one tested) runs unchanged: it hears `beforeinput`, edits the DOM, reads a live `Selection` and `Range`, and handles `copy` and `paste` itself. Ghia follows Chrome on macOS, and each part below ends with what differs from it, listed in [deviations](./fork/deviations.md#editing). `<input>` and `<textarea>` are not editing hosts: they edit themselves ([Text input](#text-input)). The mechanisms are in [editing.md](./fork/editing.md). The caret of a collapsed selection in a focused host blinks as an input's does ([Text input](#text-input)) and is painted above the text of its paragraph, as in Chrome.

### Editing hosts

An element is **editable** when its own `contenteditable` is `true` (an empty attribute too), `false` or `plaintext-only`, in any letter case, or when it has none (or a value that is no keyword) and its parent is editable. An **editing host** is an editable element whose parent is not editable. React writes `contentEditable` and Solid (or `setAttribute`) writes `contenteditable`; both work, and `contentEditable={true}` is the text `"true"`, as in React DOM.

| Member | |
|---|---|
| `contentEditable` | `"true"` for `true` and an empty attribute, `"false"`, `"plaintext-only"`, and `"inherit"` without the attribute or with any other text. Assigning `"true"`, `"false"` or `"plaintext-only"` (any case) sets the attribute in lower case, `"inherit"` removes it, and any other text throws a `SyntaxError` `DOMException`. |
| `isContentEditable` | `true` when the nearest element at or above this one that has a valid `contenteditable` says `true` or `plaintext-only`. |
| `:read-write`, `:read-only` | `:read-write` matches an editable element as well as a text control that is not read only or disabled, and `:read-only` everything else, in `matches()`, `querySelector` and [stylesheets](#stylesheets) (the list is under [What matches](#what-matches)). |

- **Focus.** A host is focusable like an element with `tabIndex` 0: Tab reaches it, `focus()` makes it `document.activeElement`, and `tabIndex` reads 0 without a `tabindex`. What is editable inside it takes no focus of its own, so `<div contenteditable><p contenteditable></p></div>` has one tab stop. Moving an editable subtree into or out of a host, or writing `contenteditable` on any ancestor, updates what takes focus. An element with `display: contents` has no box and is not a host.
- **Islands.** A `contenteditable="false"` element inside a host is not editable: the caret steps over it as one stop, and a Backspace or Delete next to it removes it whole. An editable element inside the island is a host of its own, and a focusable control inside it (a button, an `<input>`) keeps its own press and focus.
- **Keys.** While a host, or an element inside one, has focus the arrow keys and Space do not scroll, as with a focused `<input>`. Home, End, Page Up and Page Down scroll the nearest scroller, as in Chrome on macOS. A host dims no other focusable element ([Focus styles](#focus-styles)).

### Selection

`document.getSelection()` and `window.getSelection()` give the `Selection` of the document's window, one for each window (`Selection` is a global, and its constructor throws `Illegal constructor`); a window's selection holds only nodes of that window. Once code selects nodes (`setBaseAndExtent`, `collapse`, `selectAllChildren`, `addRange`, `modify`, or `focus()` on an editing host) or the user clicks into a host, it holds a live `Range` over the DOM and answers everything from it, with no mounted root needed; a React or Solid insertion, removal or text update under it moves its boundary points. Otherwise it is the [text selection](#text-selection) of its window: the spans of painted text a drag selects, which are not nodes. The two never exist together: selecting nodes clears the painted text, and a drag that paints text drops the node range.

| Member | |
|---|---|
| `anchorNode`, `anchorOffset`, `focusNode`, `focusOffset`, `isCollapsed`, `rangeCount`, `type`, `direction`, `toString()` | From the node range: the anchor is the start of a `forwards` selection and the end of a `backwards` one, `type` is `"Caret"` when collapsed and `"Range"` otherwise, `direction` is `"none"` when collapsed, `rangeCount` is 1, and `toString()` is the range's text. With painted text and no node range: `rangeCount` is 1 while text is selected and 0 otherwise, `isCollapsed` is the opposite of that, `type` is `"Range"` or `"None"` (never `"Caret"`), `toString()` is the selected text (`""` for none), the nodes are `null`, the offsets 0 and `direction` `"none"`; these need a mounted root. |
| `getRangeAt(0)` | The selection's own live `Range`, as in the standard and Chrome: the same object until the selection is set anew (`collapse`, `setBaseAndExtent`, ...); changing it (`setStart`, `collapse`, `deleteContents`, ...) changes the selection and queues `selectionchange`, and tree changes move it without replacing it. A `Range` that was handed out and then replaced stops being the selection's. `IndexSizeError` for no range or an index but 0; `NotSupportedError` for painted text, which is not a range of nodes. |
| `addRange(range)`, `removeRange(range)` | `addRange` does nothing while a node range exists, or for a range outside the document; the range itself becomes the selection's (a painted selection gives way). `removeRange` takes the selection's range, else `NotFoundError`. |
| `removeAllRanges()`, `empty()` | Clear the node range and the painted text. |
| `collapse(node, offset = 0)`, `setPosition`, `collapseToStart()`, `collapseToEnd()`, `extend(node, offset = 0)`, `setBaseAndExtent(anchorNode, anchorOffset, focusNode, focusOffset)`, `selectAllChildren(node)` | The standard's steps (a Text, which has no children, ends at 0). `collapse(null)` clears the selection. `IndexSizeError` for an offset past the node's length, `InvalidNodeTypeError` for a `DocumentType`, `InvalidStateError` from `collapseToStart`, `collapseToEnd` and `extend` with no node range (painted text counts as none), `TypeError` for a value that is not a `Node`. A node that is not in the document (a detached one, or one of a [parsed document](#html-parsing-and-serialization)) leaves the selection as it was. |
| `containsNode(node, allowPartialContainment = false)` | Whether all of the node, or with the flag any of it, is in the node range (with the flag a node whose first point is not after the range's end, or whose last point is not before its start, counts). `false` with no node range. |
| `deleteFromDocument()` | `deleteContents()` on the node range, leaving a caret. Painted text is not nodes and stays. |
| `getComposedRanges(...)` | A one-item array of a `StaticRange`, or `[]`. There is no shadow DOM, so no argument changes it. |
| `modify(alter, direction, granularity)` | `alter` is `"move"` or `"extend"`, `direction` `"forward"`, `"backward"`, `"left"` or `"right"` (the last two read as the first two: there is no bidirectional layout). Granularities are listed below. Moving a range by character collapses it to its edge, as Chrome does. A name the standard does not have does nothing, and so does an empty selection or a caret with no Text node next to it that is not in an empty paragraph (an empty block with no `<br>`). |

`modify` granularities:

| `granularity` | Moves |
|---|---|
| `"character"` | One grapheme cluster, over the Text nodes under the editing host the focus is in (or the document), in tree order. A block element or a `<br>` between two Text nodes is one step, an inline element none, and a `contenteditable="false"` element in the host is one step whole. |
| `"word"` | To the end of the next word going forward and the start of the previous one going back, as on macOS. |
| `"line"` | One painted line down (`forward`) or up (`backward`) in the paragraph or the one after or before it, to the character nearest the x the caret had when the run of moves began: consecutive `modify(..., "line")` calls keep that goal x across a shorter line, and any other change of the selection forgets it. With no line left in the host the caret goes to the start of its text going up and the end going down, as on macOS. An empty paragraph (a block of nothing but a `<br>`) is one line at its painted box: Down from the line above stops in it with the caret at `(block, 0)`, and a move from it goes to the neighbouring line at the same goal x. |
| `"lineboundary"` | The start or the end of the painted line (the end of a line that wraps is before the space that hangs off it). |
| `"documentboundary"` | The first or last position of the host's text. |
| `"sentence"`, `"sentenceboundary"`, `"paragraph"`, `"paragraphboundary"` | Throw `NotSupportedError`. |

**`selectionchange`.** `document` hears it when the selection changes: a node selection made from code, moved by a tree or data change under it, changed through its `Range`, or cleared, which is one event in one task however many changes came before it, queued whether or not a listener exists yet, so one added in the same turn hears it; and painted text selected by a drag, a clear, `removeAllRanges()` or `renderer.clearSelection()`. A node selection's change does not reach a root's `onSelectionChange`. Like the event of `onSelectionChange` (`event.value` is the selected text, absent after a clear) it comes from the frame that changed the selection, and it is the one native signal: a `selectionchange` listener on `document` or `window` turns it on, as a root's `onSelectionChange` does. It does not bubble, so `window` hears it in the capture phase only, and `target` is `document`.

**Focus follows the selection.** A selection that code sets with its focus inside an editing host that does not hold focus focuses the host, as in Chrome (`editor.focus()` in Lexical is a selection update and no `focus()` call), whether or not the selection was already in that host: one set again after a toolbar button took focus takes it back. A host that already holds focus is left alone, and the focus is not scrolled to.

**A caret goes in at focus.** Focus moving into an editing host puts a collapsed caret at its first position (the start of its first Text, else `(host, 0)`), unless the selection is already inside it: `focus()` does it, and so do Tab and Shift+Tab, before `focusin` is delivered. A click does not: it moves the selection to the point after the focus events.

#### The pointer in an editing host

A press of the primary button on an editing host, or on text in it, focuses the host and then puts the caret at the character under the pointer (the nearer edge of it), as Chrome does: `focus` and `focusin` listeners see the selection as it was before the press, and the focus puts no caret at the start of the host first. A drag extends the selection from there, the focus following the pointer even outside the host, where it is the nearest position in the host. Shift+click extends the focus and keeps the anchor (a plain click when the selection is not in the host). A double click selects the word under the pointer, a triple click the contents of its block (the nearest `p`, `div`, `li`, heading and the like below the host; the host's own contents when there is none), and a drag that follows either extends by words or blocks, from the word or block the press began in, in the direction the pointer went.

- A press on an empty paragraph (`<p><br></p>`) puts the caret in it, as `(paragraph, 0)`. A host that paints no text has its caret at `(host, 0)`.
- A point on a `contenteditable="false"` element goes to the nearest editable position outside it (next to an island that sits in a paragraph, on the side the point is nearer), and a press on a focusable control inside an island is the control's.
- It is the default of `mousedown`: `preventDefault()` on it keeps the caret and the focus where they were, and `pointerdown`'s does not (it holds back the `mousedown` that follows, not the selection).
- The selection is a node selection, so it is painted as the caret or the wash ([below](#the-caret-and-the-selection-wash)), `selectionchange` fires and a framework editor reads it. A press outside every editing host keeps making painted text selection.

Differs from Chrome: [painted text is not nodes, `toString()` has no line breaks, `modify` has no paragraph or sentence and no caret affinity](./fork/deviations.md#selection-and-ranges); [no auto-scroll at the edge while dragging, and no `selectstart`](./fork/deviations.md#editing-input).

### Range and StaticRange

`Range`, `StaticRange` and `AbstractRange` are globals (and exported by `@ghia/native/host`), written from the DOM standard's ranges chapter over the elements, text and `document` Ghia has. `new Range()` and `document.createRange()` start collapsed at `(document, 0)`; `AbstractRange` cannot be constructed; `new StaticRange({ startContainer, startOffset, endContainer, endOffset })` checks only that the members are there and keeps them, and a `StaticRange` never moves.

A `Range` is **live**. Taking a node out of its parent moves the boundary points inside it to the parent at the node's index and lowers the ones after it; placing a node raises the ones after the place; a data change (`replaceData` and the writes built on it, `splitText`) moves the points in that text as the standard's "replace data" and "split a Text node" say. This holds for what the framework does too: a React or Solid insert, removal, move or text update moves the live ranges, because the adapters tell them where they change a node's children or text. A range nothing refers to is collected and stops being adjusted; with no range anywhere a tree change pays one counter check.

| Member | |
|---|---|
| `startContainer`, `startOffset`, `endContainer`, `endOffset`, `collapsed`, `commonAncestorContainer` | The boundary points. A range over two trees that are not one document (a node in no tree and the document's) has no common ancestor to find: `setStart` and `setEnd` keep the two ends in one tree by moving the other end, as the standard says. |
| `setStart`, `setEnd`, `setStartBefore`, `setStartAfter`, `setEndBefore`, `setEndAfter`, `collapse(toStart = false)`, `selectNode`, `selectNodeContents`, `cloneRange()`, `detach()` | `IndexSizeError` for an offset past the node's length, `InvalidNodeTypeError` for `setStartBefore` and the others on a node with no parent. A start set after the end, or in another tree, moves the end to it, and an end set before the start moves the start. `detach()` does nothing. |
| `compareBoundaryPoints(how, other)`, `Range.START_TO_START`, `START_TO_END`, `END_TO_END`, `END_TO_START`, `comparePoint(node, offset)`, `isPointInRange(node, offset)`, `intersectsNode(node)` | The standard's comparisons, in tree order, with `-1`, `0` and `1`. `WrongDocumentError` for a range or a node in another tree (`isPointInRange` and `intersectsNode` answer `false`), `NotSupportedError` for a `how` that is not 0 to 3. |
| `toString()` | The text the range covers: the end texts cut at the offsets, and the text of the nodes between. |
| `deleteContents()`, `insertNode(node)` | `deleteContents` cuts the data of the two end texts and removes the nodes between, then collapses the range where the standard says (so a `MutationObserver` and other live ranges see ordinary removals and data changes). `insertNode` splits a text start at the offset and places the node there (a `DocumentFragment`: its children, in order), wrapping the nodes when the range was collapsed; `HierarchyRequestError` for a start that cannot hold it. |
| `cloneContents()`, `extractContents()`, `surroundContents(newParent)` | The standard's algorithms, returning a `DocumentFragment` of the window the start container is in. `cloneContents` copies the covered part of the two end texts and the nodes between (`cloneNode`) and leaves the tree alone. `extractContents` moves the nodes between into the fragment, cuts the end texts, leaves the range collapsed where the standard says, and the other live ranges follow it as for ordinary removals. `surroundContents` extracts, empties `newParent`, inserts it at the range and puts the contents in it. `InvalidStateError` when an element lies across a boundary, `InvalidNodeTypeError` for a document or a fragment as `newParent`. |
| `getClientRects()`, `getBoundingClientRect()` | The CSSOM View rules, read from the painted text: for each Text node the range selects or partly selects, one rect for each line fragment of the selected part (the content area of the font there, as Chrome gives for a text node), and for each element the range selects whole, whose parent it does not select, its border box (`element.getClientRects()`). A collapsed range in a Text node is the caret: one rect with no width and the height of the font; a collapsed range in an element has none. `getBoundingClientRect()` is the union, or `new DOMRect()` with no rects. The read lays out and paints what changed first, so a change made earlier in the same handler is seen. Text that did not paint (`display: none`, `user-select: none`, hidden, or inside an anchored or virtual-list leaf run) has no rects. |

`document.caretPositionFromPoint(x, y)` takes client coordinates and answers with a `CaretPosition` (a global; `offsetNode` is a Text node, `offset` a UTF-16 offset in its data, and `getClientRect()` the rect of the caret there, or `null` when the text did not paint): the character boundary nearest the point, in the painted text under it or the nearest to it. `document.caretRangeFromPoint(x, y)` is the same as a collapsed `Range`. Both are `null` when no text is painted, lay out and paint what changed first, and throw a `TypeError` for a coordinate that is not finite. Only text that is a Text node of a paragraph counts (not text of a `<code-block>`, `<markdown>` or `<diff>`, nor text under `user-select: none`).

Differs from Chrome: [rects only for painted text, `caretPositionFromPoint` answers the nearest text and never an element, and `createContextualFragment` and `expand()` are missing](./fork/deviations.md#selection-and-ranges).

### Input events

Typing into an editing host follows the DOM's Input Events sequence, in Chrome's order. The target is the editing host that holds the node selection's focus, and only while it is `document.activeElement`.

| Step | Event |
|---|---|
| 1 | `keydown` (the key's default action runs only if no handler called `preventDefault()`; an editing host hears it whether or not a listener is on its path) |
| 2 | `beforeinput`: an `InputEvent` that bubbles, is cancelable (except for `insertCompositionText`) and is composed, aimed at the host |
| 3 | the change to the DOM: text goes through `insertData`, `deleteContents` and `insertNode`, so a `MutationObserver` records `characterData`, and live ranges and the selection move |
| 4 | `input`: an `InputEvent` that bubbles, is not cancelable, with the same `inputType`, `data` and `isComposing` |
| 5 | `keyup` |

`preventDefault()` on `beforeinput` cancels the change, and `input` does not fire. `InputEvent` takes `targetRanges` (an array of `StaticRange`) in its init, and `getTargetRanges()` returns a fresh copy of it, an empty array for an event that has none. `beforeinput` carries the one range the edit will affect: the caret or the selection for `insertText`, the marked text for `insertCompositionText`, and the characters a deletion removes (worked out from the caret without moving the selection). `input` has none. A text control (`<input>`, `<textarea>`) fires `input` after the edit and no `beforeinput` ([The input and change events](#the-input-and-change-events)).

What makes an edit, and the event it fires:

| `inputType` | Made by | `data` |
|---|---|---|
| `insertText` | A typed character, a dead key's result, an emoji from the picker, dictation: whatever the platform's text input gives the host | the text |
| `insertReplacementText` | The same, when the platform names a non-empty range to replace | the text |
| `insertCompositionText` | Each change of an input method's composition, and its commit; not cancelable, `isComposing` true | the composition's text |
| `insertParagraph`, `insertLineBreak` | Enter, Shift+Enter (no Ctrl, Alt or Cmd) | `null` |
| `deleteContentBackward`, `deleteContentForward` | Backspace, Delete; Ctrl+H, Ctrl+D | `null` |
| `deleteWordBackward`, `deleteWordForward` | Alt+Backspace, Alt+Delete | `null` |
| `deleteSoftLineBackward` | Cmd+Backspace (from the caret to the start of the painted row) | `null` |
| `deleteByCut` | Cmd+X, Edit > Cut, `execCommand('cut')` (the last fires no `beforeinput`) | `null`, and `dataTransfer` `null` |
| `insertFromPaste` | Cmd+V, Edit > Paste; `dataTransfer` is a read-only store of the clipboard, the same object on `input` | `null` |

Typing over a selection is `insertText` and deleting a selection is the delete type of its key. A selection is replaced or deleted whole; a caret deletes one grapheme (or word, or row), into the neighbouring Text of the host when it sits at the edge of its own, or the whole `contenteditable="false"` element it is next to. The caret ends after the inserted text, or at the deletion. The platform does not type Enter, Backspace or Delete as text as well: Enter makes no line feed. Tab and Escape keep their usual actions. Undo and redo are not made by the host: an editor handles them itself.

**Text comes from the platform's text input, not from `keydown`.** A focused editing host registers the window's input handler, so what the keyboard types arrives once, after the `keydown`, and a `keydown` that was prevented gives no text. Nothing the page does on `keydown` has to repeat it. An input method's `keydown`s are `"Process"` ([Input method composition](#input-method-composition)). The test renderer makes an edit without a key with `simulateEditingInput` ([Simulating keys](#simulating-keys)).

**One microtask checkpoint for each key.** Keys from the keyboard that are waiting together are handled one at a time, with a checkpoint before and after each, so an editor that commits in a microtask (Lexical) has applied one key before it sees the next one's `keydown` ([frames-and-wakes.md](./fork/frames-and-wakes.md#one-key-event-per-pump)). There is none between a key's `keydown` and its `beforeinput` and `input`, and none between the keys of one synchronous `simulateKeystrokes` call ([Simulating keys](#simulating-keys), [deviations](./fork/deviations.md#events-and-input)).

#### Keys that move the caret and delete

The same keys, with Ctrl, Alt or Cmd, on a focused editing host whose node selection is inside it, move the caret and delete by a unit of text. The table is Chrome's on macOS (the AppKit key bindings that Chrome runs). Each is a `keydown` default: a handler that calls `preventDefault()` stops it, and one that performs it tells the platform so, so nothing else is typed or scrolled for the key. A key that is not in the table is left to the platform.

| Keys | Does |
|---|---|
| Left, Right | `selection.modify("move", ..., "character")`; a range collapses to its start (Left) or end (Right) |
| Alt+Left, Alt+Right | by word |
| Cmd+Left, Cmd+Right | to the start or end of the painted row (`lineboundary`) |
| Up, Down | by painted row, keeping the column across rows (a range collapses to its start or end first); on the first or last row, to the start or end of the host's text |
| Cmd+Up, Cmd+Down | to the start or end of the host (`documentboundary`) |
| Shift with any of the above | `modify("extend", ...)` with the same granularity |
| Shift+Home, Shift+End | extend to the start or end of the host |
| Cmd+A | `selectAllChildren(host)`: the host's contents, not the document's |
| Alt+Backspace, Alt+Delete | `deleteWordBackward`, `deleteWordForward` |
| Cmd+Backspace | `deleteSoftLineBackward` |
| Ctrl+B, Ctrl+F; Ctrl+P, Ctrl+N (Shift extends) | the same as Left, Right; Up, Down |
| Ctrl+H, Ctrl+D | the same as Backspace, Delete |

A deletion fires `beforeinput` (cancelable) with `targetRanges` of the text it will remove, then changes the DOM and fires `input`. Home and End alone do not move the caret: on macOS Chrome scrolls the nearest scroller for them (and for Page Up and Page Down), and so does a focused editing host here.

#### Input method composition

On macOS an input method (Japanese, Chinese, Korean, dead keys) composes text in an `<input>`, a `<textarea>` or an editing host, and the events follow Chrome's:

- A key the input method takes is a `keydown` with `key` `"Process"` (its `code` is the physical key, `keyChar` is absent), sent before the input method sees it. `isComposing` is false for the key that starts a composition and true for the keys after it. `preventDefault()` has no effect on it: the input method gets the key anyway. A key the input method hands back (an arrow with no candidate window) follows as an ordinary `keydown`, with `isComposing` true while text is still marked; in a host a plain `keydown` that arrives while composing does not run the Enter and Backspace defaults.
- `compositionstart` (`data` is the text the composition takes over, usually `""`), then `compositionupdate` (`data` is the composition's current text) for every change, then `compositionend` (`data` is the final text, `""` when the composition was cancelled) on commit. They are aimed at the control or host, bubble, and cannot be cancelled. `onCompositionStart`, `onCompositionUpdate` and `onCompositionEnd` have `…Capture` twins.
- The `input` of a composition's edits has `inputType` `insertCompositionText` and `isComposing` true, the commit's included. In a text control `compositionstart` and `compositionupdate` come before the `input` of their edit and `compositionend` after the `input` of the final one. In a host the order of one change is `compositionstart` (the first time), `beforeinput` (`insertCompositionText`, not cancelable), `compositionupdate`, the change, `input`; a commit that differs from the marked text runs the same four events with the final text and then `compositionend`.
- A `keyup` while text is marked has `isComposing` true. It keeps its real `key`.

A dead key (Option+E, then E) is a composition of one character, `´` then `é`. In a host, `unmark` ends the composition with `compositionend` and keeps the text, and marking no text cancels it: the text goes and `compositionend` has no data. A composition belongs to the host it started in, and it ends with `compositionend` when the host loses focus (before `blur`) and when the next edit finds that the selection has left the marked text. The platform is told where the marked text is on screen, for its candidate window, and which character a point is on.

Windows and Linux report `isComposing` false and fire no composition events. A value an app sets on a text control while a composition is open ends it without a `compositionend`. In the test renderer, [`simulateComposition`](#simulating-keys) runs the sequence.

Differs from Chrome: [Enter and any edit that would join or split blocks fire `beforeinput` and change nothing, some keys are not done, the platform is asked about the paragraphs the selection reaches, and a composition ends on the next edit](./fork/deviations.md#editing-input).

### The caret and the selection wash

A node selection that is not collapsed is painted: the text between the two points, in every paragraph it reaches, gets a wash in the colour the dragged selection has (the theme's accent at 35%, or the CSS `selectionColor` as for dragged text), under the glyphs, for each line the selection covers; `user-select: none` text takes none.

A collapsed selection in an editing host is painted as a caret: a 2px quad as tall as the row it is on, in the theme's caret colour, solid when it moves or comes and then blinking every 500 ms as an `<input>`'s does. It shows while the host has focus and the window is key, and not while a range is selected, the host is blurred or the window is inactive; a caret that is not shown asks for no frame. A caret at an element boundary with no text next to it, as in Lexical's empty `<p><br></p>`, is painted at the start of the line the `<br>` makes.

A blink repaints only the paragraph that holds the caret. Changing the selection rebuilds the paragraphs it touches and no others (retention skips the rest), but the frame is built whole, not patched ([editing.md](./fork/editing.md#painting-the-node-selection)). The wash and the caret are read back in tests with `renderer.getPaintedNodeSelection()`: `{ washes, caret }`, where `washes` has one `{ key, start, end, rects }` per washed paragraph (the washed text as UTF-16 offsets and a box for each line) and `caret` is `{ key, rect, lit }` (window coordinates; `lit` is false in the phase it is painted in no colour; `key` is empty for the caret of an empty line) or absent.

Differs from Chrome: [`caret-color` is not read, and a caret in a block with no inline content is not painted](./fork/deviations.md#the-caret-and-the-selection-wash).

### Clipboard

Cmd+C, X, V and A and the Edit menu's Cut, Copy, Paste and Select All run one set of commands that fire the DOM clipboard events. An app reads and writes the clipboard from those events, through `clipboardData`, or directly with `clipboard` and the renderer's typed calls.

#### Clipboard events

`copy`, `cut` and `paste` are `ClipboardEvent`s: `new ClipboardEvent(type, { clipboardData, bubbles, cancelable, composed })` builds one, `clipboardData` is a [`DataTransfer`](#datatransfer) or `null`, and `constructor.name` is `"ClipboardEvent"`, which is what a library such as Lexical checks. They are heard by `addEventListener('copy', …)` and by the `onCopy`, `onCut` and `onPaste` props (React and Solid, each with an `on…Capture` twin), and they bubble and can be cancelled. A script can dispatch one itself with `element.dispatchEvent(new ClipboardEvent('paste', { clipboardData, bubbles: true, cancelable: true }))`.

**When they fire.** Cmd+C, Cmd+X and Cmd+V and the Edit menu's Cut, Copy and Paste fire `copy`, `cut` and `paste`, after the `keydown` (which can cancel the command) and unless a `<textarea>`, or an `<input>` that edits text, has focus (a checkbox, radio, range or hidden `<input>` is an ordinary element to them). They fire in every context: `copy` fires in a read-only editing host and in text that is not editable, with or without a selection. The target is the element that holds the start of the selection (Chrome's `FindEventTargetFrom`: the paragraph a forward selection begins in, and the element a script selected, as Lexical does for a node selection, even while an editing host has focus); with no selection, the focused element, which is `body` when nothing has focus. They bubble and are `composed`.

**The Edit menu** runs the same commands as the keys: the key window handles a key equivalent before the menu does, so `⌘C` still reaches the page's `keydown` first (a `preventDefault` there cancels the command, as in Chrome), then the focused `<input>`, then the page's event. The menu fires for a click, and for a key nothing handled. The four items are always enabled, with a selection or not and with focus anywhere: a command with nothing to do (a copy of nothing, a paste into a page with no editing host) fires its event and then does nothing, as the key does. The menu bar itself is under [The macOS menu bar](#the-macos-menu-bar).

**`clipboardData`.** For `copy` and `cut` it is a `DataTransfer` in read/write mode: a handler that calls `preventDefault()` makes the clipboard hold exactly what it put in (`setData`, `items.add`; the string items, in order), and a handler that cleared the data (`clearData()` or `items.clear()`, with no write after) and put nothing in empties the clipboard, or removes only the types it named. One that put nothing in and cleared nothing leaves the clipboard as it was. For `paste` it is read-only and holds the clipboard's types (`text/plain`, `text/html`, `text/uri-list`, and the rest, as [`readClipboard`](#typed-clipboard) returns them). After the event it is protected, so a handler that kept it reads nothing from it later.

**The default of `copy`.** Not cancelled, with a node selection that is not collapsed: `text/plain` is the range's rendered text as Chrome copies it (the [`innerText`](#html-parsing-and-serialization) algorithm over the range: a line break between blocks, two between paragraphs, one at a `<br>`; `getSelection().toString()` has none) and `text/html` is `<meta charset='utf-8'>` and the markup of `range.cloneContents()`. With no node selection, text a drag selected in the page is copied as plain text.

**The default of `cut`.** Not cancelled, in an editing host with a range selected: the range is copied as for `copy`, then `beforeinput` (`deleteByCut`, cancelable, `getTargetRanges()` the selection), the range is deleted, and `input`. A handler that cancels the `beforeinput` keeps the text, and the clipboard still has the copy. With a caret, or outside an editing host, nothing happens after the event.

**The default of `paste`.** Not cancelled, in an editing host that holds the selection: `beforeinput` (`insertFromPaste`, cancelable, `getTargetRanges()` the selection), then the range is replaced by the `text/plain` string (or the text of `text/html` when there is none), with a `<br>` for each line break, then `input`. Outside an editing host nothing is inserted, and a clipboard with neither `text/plain` nor `text/html` changes nothing after the `paste` event: no `beforeinput`, no deletion of the selection, no `input`. A page that wants the markup reads `clipboardData` in `paste` and cancels it.

**Select All** (Cmd+A, and the Edit menu's) selects the contents of the focused editing host (a `keydown` default there, as before) and, with focus elsewhere, the contents of `body`.

**`document.execCommand(name)`.** `'copy'`, `'cut'` and `'selectAll'` run the command at once, as the keys do, so the `copy` or `cut` event fires before the call returns (the way Lexical copies a node selection: a temporary `copy` listener, then `execCommand('copy')`). They return true when done, and false when an `<input>` or `<textarea>` has focus or a `copy` has nothing to copy, and any call made while another runs (from the `copy` event it fired) returns false and does nothing, as Chrome's does. A cut made this way fires no `beforeinput` (Input Events does not fire it for `execCommand`) and the same `input`. `'paste'` returns false and does nothing, as in Chrome without the clipboard-read permission; every other command returns false. `queryCommandSupported` is true for those four and `queryCommandEnabled` is true for `copy` with a range selected, `cut` with a range selected in an editing host, and `selectAll`. In tests, `simulateMenuAction(name)` chooses an Edit menu item ([Simulating keys](#simulating-keys)).

#### DataTransfer

`DataTransfer`, `DataTransferItemList` and `DataTransferItem` are globals (HTML, "The DataTransfer interface"), installed where the runtime has none; the browser build keeps the browser's. A `DragEvent`'s `dataTransfer` and a `ClipboardEvent`'s `clipboardData` are instances of it, and `new DataTransfer()` is an empty store in read/write mode that an app fills itself (a library builds one to dispatch a `paste` or `drop`).

- `getData(format)`, `setData(format, data)` and `clearData(format?)`: the format is lower-cased, `"text"` is `text/plain` and `"url"` is `text/uri-list`; `getData("url")` returns the first URL of the list (a line that is not a comment). `setData` replaces the data of a type and moves it to the end. `clearData()` removes every string and keeps the files.
- `types`: a frozen array of the types of the strings in order, then `"Files"` when there is a file. It is the same array until the data changes.
- `files`: a frozen `FileList`-like (`length`, index access, `item(i)`).
- `items`: a `DataTransferItemList` with `length`, index access, iteration, `add(data, type)`, `add(file)`, `remove(index)` and `clear()`; each `DataTransferItem` has `kind` (`"string"` or `"file"`), `type`, `getAsString(callback)` (the callback runs in a microtask) and `getAsFile()`. `add` of a type already present throws `NotSupportedError`, and `items` and the methods above always agree.
- `dropEffect`, `effectAllowed` (`"none"` for a constructed one) and `setDragImage`, which does nothing: there is no drag image.

A `DataTransfer` has a mode, as the DOM's drag data store does. In read/write mode everything above works. In read-only mode (`paste`, and `drop`) `getData` and `types` work and every write does nothing: `setData`, `clearData`, `effectAllowed` and `items.add` do nothing (`add` returns `null`), `items.clear()` does nothing and `items.remove()` throws `InvalidStateError`. In protected mode (every other drag event) `getData` returns `""`, `getAsString` never calls back and `types` and `items` are still listed. A script cannot change the mode of the one a handler gets, and a `DataTransfer` it builds is read/write. A drag of files from the OS lists its `files` in every mode, which the DOM does not in protected mode.

#### Typed clipboard

The renderer's `writeClipboard(items)` and `readClipboard()` take and return the entries of a `DataTransfer`, `{ type: string, data: string }[]` (`data` is a `DOMString`). A write replaces the whole clipboard. On macOS these types round-trip through the system pasteboard:

| MIME type | Pasteboard |
|---|---|
| `text/plain` | `public.utf8-plain-text` |
| `text/html` | `public.html` |
| `text/uri-list` | `public.url` (the first URL, for native apps) and the web custom data (the whole list) |
| any other type, such as `application/x-lexical-editor` | the `org.chromium.web-custom-data` entry |

The custom-data entry is the pickle Chrome writes and reads, so what a page in Chrome puts there is what a page in Ghia reads, and the reverse. A custom entry that Chrome wrote is read in full whatever its size; a corrupt one is skipped with a warning and the types beside it are still read. The system pasteboard lower-cases a type on write, as a `DataTransfer` does. `readClipboard` returns `text/plain`, `text/html`, `text/uri-list`, then the custom types, which is the pasteboard's order and not always the order of the write. Files and images are not read or written. Windows and Linux hold `text/plain` only, and a write of another type throws there. How the clipboard is laid out, and why it is Ghia's and not GPUI's, is in [events-and-input.md](fork/events-and-input.md#clipboard). `TestRenderer` has its own in-memory clipboard behind the same two calls, so a test can write several types and read them back, `writeText()` then paste into an `<input>`, or copy out of one and `readText()`, without touching the system pasteboard.

#### `clipboard`

`clipboard` is the text subset of `navigator.clipboard`. Both methods return promises, as in the DOM.

```tsx
import { clipboard } from '@ghia/react' // or '@ghia/solid'

await clipboard.writeText('copied')
const text = await clipboard.readText() // '' when the clipboard has no text
```

When a renderer is created and the runtime has no `navigator.clipboard`, Ghia installs `clipboard` there so code written for the web runs unchanged. An existing `navigator.clipboard` is never replaced. It always talks to the renderer created last. Only text is supported through it, not images or `ClipboardItem`s; the browser build leaves the browser's own `navigator.clipboard` alone. `writeText` replaces the whole clipboard, as in Chrome.

`@ghia/native` also declares `Navigator.clipboard` globally, so a project whose `tsconfig` has no DOM lib (`lib: ["ESNext"]`) type-checks `navigator.clipboard` too. With the DOM lib the declaration is identical to its own and merges.

Differs from Chrome: [`<input>` and `<textarea>` fire no clipboard events, paste inserts text and not markup, the copied markup has no inline styles, and `execCommand` is a subset](./fork/deviations.md#clipboard).

### HTML parsing and serialization

HTML is parsed and written by [parse5](https://github.com/inikulin/parse5), the spec-compliant parser Node tools use, over Ghia's own DOM nodes: there is no second tree. The parser is loaded on the first use of one of these members (or of an HTML paste), so an app that never parses markup does not pay for it at startup. The members are installed with the other DOM globals (not on the browser build, which keeps the browser's).

| Member | |
|---|---|
| `new DOMParser().parseFromString(markup, "text/html")` | The `Document` a browser makes of the markup: an `<html>` with `<head>` and `<body>` (implied ones included), tables and lists fixed up by the HTML parser, entities decoded, comments kept. Scripting is off, so `<noscript>` has its elements. The nodes are `Element`, `HTMLElement`, `SVGElement`, `Text`, `Comment` and `DocumentFragment` like a window's, with attributes, `style` (a `CSSStyleDeclaration` of the `style` attribute), `classList`, `dataset`, the tree members, `querySelector(All)`, `getElementsBy*`, `closest`, `matches`, `cloneNode` and `MutationObserver`, and a `<template>`'s `content` is a `DocumentFragment`. The document answers `documentElement`, `head`, `body`, `title`, `getElementById`, `createElement`, `createElementNS`, `createTextNode`, `createComment`, `createDocumentFragment`, `contentType`, `compatMode`, `defaultView` (`null`) and `styleSheets`. Any other type than `text/html` throws: the XML types (`text/xml`, `application/xml`, `application/xhtml+xml`, `image/svg+xml`) a `NotSupportedError`, an unknown one a `TypeError`. |
| `parsedDocument.styleSheets` | A `StyleSheetList` with one `CSSStyleSheet` for each `<style>` element, in order, made with the [stylesheet](#cssstylesheet) CSSOM (`cssRules`, `selectorText`, `style`). It is for reading: nothing applies it to what is drawn. It follows the `<style>` elements and their text. |
| `el.innerHTML`, `el.outerHTML` | Getters: the markup of the children, or of the element and what is in it, as the HTML fragment serialization writes it (attributes quoted and escaped, void elements without an end tag, `<template>` content, raw text in `<style>`). They work on a window's element and a parsed one alike; the `style` attribute is the element's current inline style. |
| `el.innerHTML = markup` | Parses the markup in the context of the element (`<tr>` stays in a `<tbody>` and is dropped in a `<div>`) and replaces the children with new nodes of the element's own document, so they are drawn when it is in a window. `null` is `""`. The whole markup is made before any child changes: markup with an element Ghia does not draw throws `NotSupportedError` and the element is left as it was. Comments are left out. |
| `el.outerHTML = markup` | The same for the element itself, in the context of its parent (a `<body>` for a parent that is a fragment): it replaces the element. Nothing happens for an element with no parent; a parent that is the document throws `NoModificationAllowedError`. |
| `el.insertAdjacentHTML(where, markup)` | `beforebegin`, `afterbegin`, `beforeend`, `afterend` in any letter case (`SyntaxError` for another position, `NoModificationAllowedError` for `beforebegin` and `afterend` on an element with no parent). |
| `el.innerText` | The text as a browser renders it (CSSOM View's rendered text collection): a block (`div`, `p`, `li`, headings, `pre`, `table` and the like) is a line break on each side and a `<p>` two, a `<br>` a line feed, the white space of text collapses (kept in `<pre>`, `<textarea>` and an inline `white-space: pre`), the cells of a row are tab separated and the rows line separated, and the breaks at either end are dropped. Elements that are `script`, `style`, `template`, `head`, `title`, `noscript`, `hidden` or have an inline `display: none` give nothing, and an element that is itself one of those gives its `textContent`. Assigning it replaces the children with text and a `<br>` for each line break. |

A parsed document is **inert**: it is never rendered, reaches no native renderer and is not found by `document`. Its nodes have `isConnected` `false`, `getRootNode()` gives the parsed document and `ownerDocument` is it, and nothing in them is a batch to a renderer. A node moves inside its own parsed document only: inserting one into a window's tree or another parsed document throws `WrongDocumentError`. To bring markup into a window, set `innerHTML` or call `insertAdjacentHTML` with its text (`el.innerHTML = parsed.body.innerHTML`). 

```ts
const doc = new DOMParser().parseFromString(clipboardData.getData("text/html"), "text/html")
const color = doc.querySelector("span")?.style.color
const rules = doc.styleSheets[0]?.cssRules // CSSStyleRule: selectorText, style
host.innerHTML = '<p class="note">saved</p>'  // drawn
```

Differs from Chrome: [`DOMParser` takes `text/html` only and makes an inert document, markup set on an element may contain only elements Ghia draws, and `innerText` reads tags and not CSS](./fork/deviations.md#html-parsing-and-serialization).

## Text highlighting and search

The **`highlight` prop** paints a background wash behind matched text. Put it on
any element and it applies to that element's subtree, so the root searches the
window and a container searches only that container.

```tsx
<div highlight={{ query: 'fox' }}>
  <div>the quick brown fox</div>
</div>
```

It reaches strings, `<code-block>`, `<markdown>` and `<diff>` with no extra props,
because every string Ghia paints goes through the same funnel.

Text in a [`contentVisibility`](#skipping-content-with-contentvisibility) subtree is
searched as a browser's find does: the text of a skipped `"auto"` element is found
and counted, and the element is built (and the match painted as the active one) when
`activeIndex` reaches a match in it; the text below a `"hidden"` element, and
`display: none` text, is not found. Matches in `<code-block>`, `<markdown>` and `<diff>` text
inside skipped content are not counted, since that text exists only while the
element renders. Scrolling to the active match is the app's: a skipped element has the
box `containIntrinsicSize` gives it, so scrolling to the element works before it is built.

### A find bar

`useTextSearch` owns the cursor and the count. `next` and `previous` are plain
event handlers, so nothing here needs an effect.

```tsx
import { useTextSearch } from '@ghia/react'

function Find() {
  const [query, setQuery] = useState('')
  const search = useTextSearch({ query })

  return (
    <div style={{ display: 'flex', flexDirection: 'column', flex: 1 }}>
      <div style={{ display: 'flex', gap: 8, alignItems: 'center' }}>
        <input value={query} onChange={(e) => setQuery(e.value ?? '')} />
        <div>{search.total === 0 ? 'No results' : `${search.active + 1}/${search.total}`}</div>
        <div onClick={search.previous}>↑</div>
        <div onClick={search.next}>↓</div>
      </div>

      <div {...search.props} style={{ flex: 1 }}>
        <Transcript />
      </div>
    </div>
  )
}
```

### Explicit ranges

When you already have offsets, from an LSP range or your own model, pass them
instead of a query. They are `[start, end)` in **UTF-16 code units**, the units
`indexOf` and `RegExp.exec` return.

```tsx
<div highlight={{ ranges: [[6, 11]], color: '#f43f5e55' }}>
  <div>Hello {name}!</div>
</div>
```

A pair that splits a surrogate pair is **rejected**, never snapped. Ranges index
retained text only; native elements build their strings in Rust, so use `query`
for those.

### Options

| field | meaning |
|---|---|
| `query` | substring to match, case-insensitive by default |
| `caseSensitive` | exact case only |
| `wholeWord` | neither neighbour may be alphanumeric or `_` |
| `ranges` | explicit `[start, end)` UTF-16 pairs |
| `color` / `activeColor` | any CSS colour; defaults come from the theme |
| `activeIndex` | which match gets `activeColor`, for a find cursor |
| `matchIndexOffset` | matches before this subtree; only for virtualized content |
| `radius` | corner radius of the wash, default 2 |

Pass an **array** to paint several at once, for example search matches plus a
persistent mention tint. Later entries draw on top.

### Matching rules

Matches are **non-overlapping** and leftmost-first. Case-insensitive matching
uses Unicode **lowercasing**, not full case folding, so `ﬀ` does not match `ff`.
A word boundary is any code point that is not Unicode Alphabetic, a digit,
or `_`.

Matches are numbered in **document order**, as browser find numbers them, so
`activeIndex` does not move when a positioned element paints late.

A match never crosses a line, exactly like browser find. It **does** cross the
several host nodes React creates for one interpolated line, which matters more
than it sounds:

```tsx
// React makes 3 host text nodes here. `Hello Tommy` still matches.
<div highlight={{ query: 'Hello Tommy' }}>
  <div>Hello {name}!</div>
</div>
```

The nearest declaration wins, so a nested `highlight` replaces its ancestor's
for that subtree.

**`userSelect: "none"` does not opt out of search.** A browser still finds that
text, so Ghia still highlights it. Only element chrome, a code gutter or a diff
file header, is excluded.

<details>
<summary>Searching a virtual list</summary>

`<virtual-list>` never builds off-screen rows, so native can only see the
mounted window. Two things follow, and both are the app's job because the app
owns the row data.

**Count the matches yourself** with `findRanges`, which runs the same algorithm
as the native matcher on a string you give it.

**Say where your window starts**, as a count of **matches** above it, not a row
index. Without it native numbers the mounted rows from zero, `activeIndex` means
"the nth visible match", and the find cursor lands on the wrong row.

Both numbers travel together in `matches`, because supplying one without the
other is always wrong.

```tsx
import { findRanges, useTextSearch } from '@ghia/react'

// One entry per row, so a prefix sum gives both numbers.
const perRow = useMemo(
  () => rows.map((row) => findRanges({ text: row.text, query }).length),
  [rows, query],
)

const search = useTextSearch({
  query,
  matches: {
    total: perRow.reduce((n, count) => n + count, 0),
    indexOffset: perRow.slice(0, windowStart).reduce((n, count) => n + count, 0),
  },
})

// search.next() moves the cursor; you do the scrolling
listRef.current.scrollToItem(rowOfMatch(search.active))
```

`findRanges` matches the native algorithm for the **same** string. Call it on
the same logical lines native paints: adjacent text nodes of one parent are one
line, and `<markdown>` paints inline runs rather than its source.
</details>

<details>
<summary>Why a wash and not gpui's HighlightStyle</summary>

`HighlightStyle.background_color` is painted natively by gpui, but only with
square corners, and it cannot report the boxes it drew. Ghia paints quads from
`range_rects`, the same helper selection and inline-code pills use, so a
soft-wrapped match is one box per visual row and `getPaintedHighlights()` can
assert the geometry without a screenshot. Zed's own editor paints search
highlights manually for the same reason.
</details>

## Native text components

Three elements render text with Syntect syntax highlighting computed in
Rust. Colours come from a theme prop, so a late-arriving highlight recolours runs
without ever changing layout.

### `<code-block>`

A syntax-highlighted code block. One row per line at an exact line height, so the
block's height is known before highlighting runs.

**Migrating:** this element was `<code code=... language=...>`. `<code>` is now
HTML's inline element ([HTML tags](#html-tags)): rename the tag to `<code-block>`
(`findByType("code")` is `findByType("code-block")`), and the props are the same.

It paints **no surface of its own**: no fill, border, radius, padding or language
header. `style` is the surface, so the card look is yours.

```tsx
<code-block
  code={source}
  language="typescript"        // or path="src/app.ts" to detect from extension
  showLineNumbers
  style={{
    padding: 12,
    borderRadius: 10,
    borderWidth: 1,
    borderStyle: 'solid',
    borderColor: '#ffffff1f',
    backgroundColor: '#ffffff09',
  }}
/>
```

![A syntax-highlighted code block](./images/code.png)

`fontFamily`, `fontSize`, `fontWeight`, `lineHeight` and `color` in `style` beat
the theme. Rows are a fixed height, so `fontSize` alone scales that height by the
theme's ratio; pass `lineHeight` to set it exactly.

The theme's `fontSans` and `fontMono` set the default families. For a custom font, load
the file with the `fonts` window option (see [Usage](#usage)).

Two things stay owned by the element: lines **never wrap**, and the block is its
own horizontal scroller. A long line pans on a horizontal wheel inside it, so
`whiteSpace` and `overflowX` in `style` do nothing.

For a language header, or any other chrome, wrap it in a `<div>` you own:

```tsx
<div style={{ display: 'flex', flexDirection: 'column', borderRadius: 10, overflow: 'hidden' }}>
  <div style={{ padding: 6, backgroundColor: '#ffffff09' }}>
    <div style={{ fontSize: 12, color: '#a3a3a3' }}>{language}</div>
  </div>
  <code-block code={source} language={language} style={{ padding: 12, minWidth: 0 }} />
</div>
```

`<markdown>` is different: it keeps its own fenced-block card, because a document
renderer owns its layout. Tune that card with the `mdCode*` metrics.

### `<diff>`

A unified diff viewer. It **flows** with its parent by default, so a parent
list can be the only scroller. Collapsing a file removes its rows rather than hiding
them, so a collapsed 10k-line file costs one row.

Use `maxLines` to keep a long patch short. Show more fires `onShowMore`. Clear
`maxLines` in that handler to reveal the rest.

Pass `scroll` and a **bounded height** only for a dedicated full-window viewer.
That path uses GPUI's `list()` and virtualizes. Do not nest it inside another
scroller. See [Scrolling](#scrolling).

```tsx
<diff
  patch={unifiedPatch}
  wordDiff                     // highlight only the tokens that changed
  maxLines={open ? undefined : 24}
  collapsedPaths={['pnpm-lock.yaml']}
  onShowMore={() => setOpen(true)}
  onToggleFile={(e) => toggle(e.value)}
  onLineClick={(e) => console.log(e.oldLine, e.newLine, e.value)}
/>
```

![A unified diff with word-level highlights](./images/diff.png)

### `<markdown>`

GitHub-flavoured markdown: headings, lists, tables, block quotes, fenced code,
strikethrough, task lists, and autolinked bare URLs.

```tsx
<markdown source={readme} onLinkClick={(e) => open(e.value)} />
```

![Markdown with headings, lists, a table and a code fence](./images/markdown.png)

### Theming

All three take the same optional `theme` prop. Every field layers on top of the
built-in dark theme, so overriding one token leaves the rest alone.

```tsx
<code-block
  code={source}
  language="rust"
  theme={{
    appearance: 'dark',        // or 'light'
    accent: '#7c86ff',
    syntax: { keyword: '#f38ba8', string: '#a6e3a1' },
  }}
/>
```

**Layout numbers live in the theme too**, under `metrics`. Row heights, gutter
widths, paddings and the heading scale are props, not Rust constants, so tuning
the design is a React re-render and never a native rebuild.

```tsx
<diff
  patch={patch}
  theme={{
    metrics: {
      diffLineHeight: 26,
      diffGutterWidth: 48,
      mdHeadingSizes: [24, 19, 16, 14],
    },
  }}
/>
```

When `scroll` is on, `<diff>` virtualizes from these numbers without measuring,
so changing `diffLineHeight` also re-sizes the scroll model.

The same three components, retuned entirely from `metrics` with no rebuild:

![The components with enlarged metrics](./images/metrics.png)

Languages bundled: Rust, TypeScript, TSX, JavaScript, JSX, Python, Go, JSON,
Bash, TOML, YAML, Markdown, HTML, CSS, C.

## Supported Elements

| Element         | Description                                      |
|-----------------|--------------------------------------------------|
| `div`           | Container with flexbox layout                    |
| `code-block`    | Syntax-highlighted code block                    |
| `diff`          | Unified diff viewer. Flows by default            |
| `markdown`      | GitHub-flavoured markdown                        |
| `input`         | Native single-line text editor                   |
| `textarea`      | Native multiline, auto-growing text editor       |
| `virtual-list`  | Long collections; only visible rows are built    |
| `img`           | Local, data URL, or http(s) raster or SVG images  |
| `svg`           | Tintable monochrome SVG icons from source or disk |
| `anchored`      | Positioned overlay                               |
| `webview`       | A web page in a native view of the window (macOS) |
| `nativeview`    | A `div` with an AppKit view from another library in it (macOS) |
| `style`         | A stylesheet: its text is the CSS, never drawn (see [Stylesheets](#stylesheets)) |
| `canvas`        | Custom drawing (planned)                         |

HTML tags (`p`, `h1`, `ul`, `a`, `button`, `table` and the rest) are elements too: see [HTML tags](#html-tags).

## HTML tags

Markup written for the web works: `<p>`, `<h1>`, `<ul>`, `<strong>`, `<button>`, `<table>` and the rest of the tags below are host elements that look, lay out and behave as Chrome's defaults make them. A tag is a `div` (or a `span`, for the inline ones) with Chrome's user agent style under it, an implicit [accessibility role](#accessibility) and, for `button` and `a`, focus and key activation. Your own `style` wins over the default property by property, and so does [`<UniversalStyle>`](#universal-style) (the default is under both). `div`, `span`, `label`, `form`, `img`, `svg`, `input`, `textarea` and `select` are Ghia's own elements and take no part in this table: `select` is not an HTML select. `<code>` is HTML's inline element, as in a browser (the syntax-highlighted block is [`<code-block>`](#code-block); an app that used `<code code=... language=...>` renames the tag).

```tsx
<article>
  <h1>Release notes</h1>
  <p>
    Fixed <strong>three</strong> bugs, see <a href="/notes/42">the list</a>.<br />
    Next release: <em>Friday</em>.
  </p>
  <ul>
    <li>Scrolling</li>
    <li>Forms</li>
  </ul>
</article>
```

| Tags | Default display | What they get |
|---|---|---|
| `p`, `section`, `nav`, `header`, `footer`, `main`, `article`, `aside`, `figcaption`, `details`, `summary`, `dt`, `legend` | `block` | `p` has `1em` margin above and below; `legend` has `2px` inline padding |
| `h1` to `h6` | `block` | Chrome's sizes (`2em` to `0.67em`), bold, and the margins that go with them; role `heading` with `aria-level` 1 to 6 |
| `ul`, `ol` | `block` | `1em` block margins (none inside another list) and `40px` of start padding; `list-style-type` `disc` (`circle` in a list, `square` in two) and `decimal`; role `list` |
| `li` | `list-item` | role `listitem`; see [Lists](#lists) |
| `dl`, `dd` | `block` | `dl` has `1em` block margins; `dd` has a `40px` start margin; `dl`, `dt` and `dd` are a description list, a term and a definition |
| `figure`, `blockquote` | `block` | `1em` block margins and `40px` inline margins; roles `figure` and `blockquote` |
| `pre` | `block` | `white-space: pre`, `1em` block margins, the generic `monospace` family (see [Monospace size](#monospace-size)) |
| `address` | `block` | Italic |
| `fieldset`, `hr` | `block` | A `2px` groove border for the fieldset (role `group`, as for `details`); a `1px` inset grey rule with `0.5em` margins for `hr` (role `separator`) |
| `dialog` | `none` | Closed: see [Deviations](#html-tag-deviations) |
| `head`, `area`, `base`, `basefont`, `datalist`, `link`, `meta`, `noembed`, `noframes`, `noscript`, `param`, `rp`, `script`, `style`, `template`, `title` | `none` | The elements that carry data or code for the page: no box, so the text of a `<style>` or `<script>` in the body is never laid out. A sheet rule can still give one a box (`style { display: block }`), as in a browser. An `<area>` is never a tab stop (there is no image map to focus a shape of) |
| `strong`, `b` | `inline` | Bold |
| `em`, `i`, `cite`, `var` | `inline` | Italic |
| `u`, `s` | `inline` | Underline, strikethrough |
| `small`, `sub`, `sup` | `inline` | `0.8333em`; `sub` and `sup` also move the baseline |
| `mark` | `inline` | Yellow background, black text |
| `code`, `kbd`, `samp`, `tt` | `inline` | The generic `monospace` family (see [Monospace size](#monospace-size)); `code` has the role `code` |
| `a`, `abbr`, `q`, `time` | `inline` | Nothing |
| `br`, `wbr` | `inline` | `br` is a line break; `wbr` is a place where a line may break |
| `button` | `inline-block` | Chrome's non-native button look (see below); a tab stop; key and form behaviour |
| `table`, `thead`, `tbody`, `tfoot`, `tr`, `td`, `th`, `caption`, `colgroup`, `col` | the [table](#tables) values | `2px` border spacing, `1px` cell padding, cells vertically centred; `th` is bold and centred. Roles `table`, `rowgroup`, `row`, `cell`, `columnheader` |

`nav`, `main`, `aside` and `article` are the `navigation`, `main`, `complementary` and `article` landmarks. A `header` or `footer` is the `banner` or `contentinfo` landmark only outside `article`, `aside`, `main`, `nav` and `section`, and a `section` is a `region` only with `aria-label` or `aria-labelledby`. A tag that has no role here (`div`-like, or inline) gets none from its tag. An explicit `role` or `aria-level` wins.

### Inline and block

A tag whose default `display` is `inline` takes part in a paragraph like a `<span>` (see [Inline text](#inline-text)): `a`, `strong`, `em`, `b`, `i`, `u`, `s`, `small`, `mark`, `abbr`, `cite`, `q`, `sub`, `sup`, `time`, `code`, `kbd`, `var`, `samp`, `tt`, `br` and `wbr`. A run of strings and inline tags is one paragraph that wraps, selects and is searched as one. A block tag in the middle of the run ends the paragraph and starts the next after it. `style={{ display }}` overrides the default either way: `<em style={{ display: 'block' }}>` is a block, and `<p style={{ display: 'inline' }}>` joins its paragraph.

An element is an inline box when its effective `display` is `inline`, whatever its tag: it shows what a `<span>` shows, and a motion value it binds is limited to what a span can animate (see [Animate an inline span](#animate-an-inline-span)). An `<a>` or `<span>` with `display: 'block'` is a block, so it takes a transform and a motion value in `style.x`; a `<div>` with `display: 'inline'` is an inline box and does not. `display: "inline-block"` makes any tag an [atomic inline](#inline-block-inline-flex-inline-grid-and-inline-table), which is what `button` is by default, and a `<button>` stays one when its `display` says `inline`: it computes to `inline-block`, as in Chrome.

`<br>` is a line feed whatever `white-space` is, and a space before it is dropped as at the end of a line. `<wbr>` adds a zero width space, which is not read out.

### Monospace size

`pre`, `code`, `kbd`, `samp` and `tt` use the generic `monospace` (Menlo on macOS), and, as in Chrome, it is drawn at 13px where the text around it is 16px: `<p>a <code>b</code></p>` has a 13px `code` in a 16px paragraph. The rule is Chrome's: a `font-size` that is not an absolute length is scaled by 13/16 where an element's `font-family` becomes the generic `monospace` alone, and by 16/13 where it stops being (a `span` with `font-family: Menlo` inside a `code` is 16px again). So `code` in a `font-size: 150%` parent (24px) is 19.5px; in a parent of `font-size: 20px`, `2rem` or `calc(1em + 4px)` it is the same size as the parent, since a size with a `px`, `rem` or viewport part is absolute, and so is everything that inherits it. A `calc()` is absolute too, `calc(1.5em)` included (`code` in a parent of `font-size: calc(1.5em)` is 24px, and `font-size: calc(1em)` on a `code` is 16px), except one that reduces to a percentage (`calc(150%)` scales as `150%` does). An `em` or `%` size set on the element itself is scaled too (`font-size: 1em` on a `code` is 13px, `2em` is 26px). To turn it off, name more than the generic: `font-family: monospace, monospace` is 16px, as is `Menlo`, `ui-monospace` and a quoted `'monospace'`. The scaled size is the element's computed `font-size`, which `em` and `getComputedStyle` read, and the one a `transition` of `font-size` or a `focus` state moves from and to (`1em` and `1.5em` on a `code` transition between 13px and 19.5px). A keyframe's `font-size` is not scaled, as in Chrome, which builds a keyframe's style from the parent's: `2em` at the end of an animation of a `code` is 32px. An `inline-block` inside a `code` keeps the rule (a `span` with `font-family: Helvetica` there is 16px).

### The `<button>` tag

A `<button>` paints Chrome's default button look: a `2px` outset border, `#efefef` background, black centred text in the system font at `13.3333px`, `1px 6px` padding and the default cursor. It is not the themed macOS button (see [Deviations](#html-tag-deviations)). Your style replaces any part of it; set `border: 'none'` and a `backgroundColor` to drop the outset look.

```tsx
<button type="button" disabled={saving} onClick={save} style={{ backgroundColor: '#3b82f6', color: '#fff' }}>
  Save
</button>
```

- **A tab stop.** An enabled `<button>` is focusable and in the Tab order without a `tabIndex`; `tabIndex` still orders it, and `-1` takes it out. A disabled button is not focusable, whatever its `tabIndex`.
- **Keys.** Enter clicks a focused button on key down (repeating while held), and Space on key up if the button still has focus. A `keydown` or `keyup` a handler cancelled does nothing; a key with Ctrl, Alt or Cmd is no activation for a button (a link takes Enter with any modifier, see [the `<a>` tag](#the-a-tag)). Space on a button does not scroll the page. The button matches `:active` while Space is held, until the key up or until it loses focus. The click is the [non-pointer one](#click-without-a-pointer) (`detail` 0).
- **`disabled`.** No click from the pointer, a key, `click()` or the VoiceOver Press, and the button matches `:disabled` (see [Form control state](#form-control-state-disabled-enabled)).
- **Name.** A button is named by `aria-labelledby`, then `aria-label`, then its `<label>`s' text, then its own content. A label with no text leaves the content as the name.
- **`<label>`.** A button is labelable: `<label htmlFor="save">` clicking activates it, and a click on the button's label submits its form as a click on the button does (see [`<label>`](#label)).
- **In a form.** `type` is `"submit"` (the default, also for a value HTML does not know), `"button"` or `"reset"`. See [Forms](#forms).

`Button` from `@ghia/react/button` is a different thing: the [Base UI Button](#button), a `div` with `focusableWhenDisabled` and a style that is a function of its state.

### The `<a>` tag

An `<a>` with an `href` has the `link` role and is a tab stop; Enter clicks it once per press (a held key does not repeat the click), and with Shift, Ctrl, Alt or Cmd held the click carries them in `event.modifiers`, as in Chrome. An `<a>` without one is neither. An `<a>` with an `href` is styled as Chrome's `a:-webkit-any-link` does: `color` `#0000ee` (`#9e9eff` where the element's `color-scheme` is dark), `text-decoration-line: underline` and `cursor: pointer`, and the color is `#ff0000` (`#ff9e9e` in a dark scheme) while the link is pressed (`:active`). It is the user agent style, so a rule or an own style of yours is over it, and it goes when the `href` does. No link is visited.

An `<a>` and an `<area>` have the members of the HTML standard's hyperlink utilities. `href` reads the attribute resolved against `location.href` (`""` without one, and the text as written when it is not a URL); assigning it sets the attribute. `origin` (read only), `protocol`, `username`, `password`, `host`, `hostname`, `port`, `pathname`, `search` and `hash` read that URL's parts and, when assigned, change the part and write the resolved URL back to `href` (nothing happens without an `href`). `target`, `download`, `rel`, `hreflang` (`<a>` only), `type` (`<a>` only) and `referrerPolicy` (limited to its keywords) reflect their attributes, `relList` is a live `DOMTokenList` of `rel` (`supports()` knows `noopener`, `noreferrer` and `opener`), and `text` is the `textContent` of an `<a>`. A router that reads `a.href` and compares its origin to `location.origin`, as `@solidjs/router` does on a click, works on them unchanged.

A click that no listener canceled follows the link, once the dispatch is over (a router that handles the click calls `preventDefault()`, so it runs nothing): a URL that differs from the current one in its fragment only is a [fragment navigation](#location-history-and-storage), which adds a history entry and fires `hashchange`; a link to **another origin** (`http:` and `https:` with an origin other than `location.origin`, and `mailto:` and `tel:`) is opened by the system's default handler (`App::open_url`: the browser, the mail client, the phone handler), once for each click. Any other URL is not followed, because Ghia has one document: a same-origin path or query (a router handles it: `@solidjs/router` calls `preventDefault()` and navigates by `history.pushState`) and a scheme such as `file:` or an app's own, which a document may not hand to the system, get a `console.warn` naming it once per URL, and a `javascript:` URL does nothing at all. The test renderer opens nothing: `renderer.openedUrls()` lists what was asked for, in order. An `<a download>`, a link without `href` and a click on a `<button>` inside a link do nothing; `target` and the modifier keys change nothing. The click may be a pointer, Enter on the focused link, `a.click()` or a dispatched `MouseEvent`. An inline `<a>` has no accessibility node (no inline box has one), and only an `<a>` with `display: block` or `inline-block` is a `link` in the accessibility tree.

### Lists

`display: "list-item"` is a `block` box that also has a marker (`li` is one). `listStyleType` (`"disc"` (default), `"circle"`, `"square"`, `"decimal"`, `"lower-alpha"`, `"upper-alpha"`, `"lower-latin"`, `"upper-latin"`, `"lower-roman"`, `"upper-roman"`, `"none"`) and `listStylePosition` (`"outside"` (default), `"inside"`) are inherited, and `listStyle` is the inherited shorthand of the two: a type, a position, or both in either order (`"none"`, `"inside"`, `"square inside"`); what it leaves out is the longhand's initial value, and the one written later wins on the same element. A value CSS does not have drops the declaration. An image in `listStyle` (`url(...)`) is ignored and `listStyleImage`, a string or `symbols()` for the type are not supported.

The marker is the counter and `. ` (`"1. "`, `"a. "`, `"iv. "`) for the counting types, in the item's font, size and colour with tabular digits (Chrome's `::marker` has `font-variant-numeric: tabular-nums`, so in a font with proportional digits the numbers keep one width), and a shape for `disc`, `circle` and `square`, which Chrome draws and does not set in type (their size is the ascent of the font, rounded in device pixels). `lower-alpha` counts `a` to `z`, then `aa`; the roman types stop at 3999 and a number a type cannot show (roman above 3999, alphabetic below 1) is shown as `decimal`. The counter is the list-item counter of the item's parent element: the first item has `start` of an `<ol>` (default 1), each next one counts on (down with `reversed`, which starts at the number of items), and a `value` on an `<li>` sets the count there, the items after it continuing from it. An element that is not `display: list-item` has no marker and does not count. A `<ul>` inside one list is a `circle` and inside two or more a `square`, at any depth, and a `<ul>`, `<ol>` or `<dl>` inside any of them has no block margin (a `<dl>` takes the margin but not the marker type), as in Chrome's user agent style; what you set on the list is over them. `li.value`, `ol.start` and `ol.reversed` are reflecting properties as in the DOM (`li.value` is a `long`, `0` without a valid attribute; `ol.start` a `long`, `1` without one; `ol.reversed` a boolean), so a library that assigns `li.value = n`, as Lexical does, numbers the marker as the attribute would.

An `outside` marker takes no part in layout: it ends where the item's border box starts and is on the item's first line, baseline to baseline, so adding or removing a marker moves nothing. It is clipped by an `overflow` of the item as any ink outside the box is. An `outside` marker is part of the item for the pointer, as in Chrome: over the bullet or the number `elementFromPoint` returns the `li`, a click is the `li`'s, and its `:hover` and `hover` styles apply (`pointer-events: none` and `visibility: hidden` on the item turn that off; the item's `cursor` is not shown there, see [deviations.md](./fork/deviations.md#html-tags)). An `inside` marker is at the start of the first line of the item's text and takes room there: the text starts after it, aligned with it as one line (`text-align` moves the marker and the text together), and a line that wraps goes back under the marker. `listStyleType`, `listStylePosition` and `listStyle` work in state styles, `hover: { listStyleType: "square" }` or `li:hover { list-style-type: square }`, and a hover on the list reaches the items that inherit them. The marker is not text of the item: a selection, a search and `textContent` never see it. A number follows its list: inserting, removing or moving an item, or changing `start`, `reversed`, a `value` or the type, renumbers the items after the change. `list-style-type: none` (or `list-style: none`) draws nothing. What is not drawn is in [deviations.md](./fork/deviations.md#html-tags).

### HTML tag deviations

What differs from Chrome is listed once in [deviations.md](./fork/deviations.md#html-tags) and not repeated here. A tag is the user agent style of one tag, and a rule that needs the element's place or its attributes (other than the `href` of an `<a>`, the `type` of an `<input>` and `hidden`) cannot be one, so:

- `dialog` is always `display: none`: `open` is not forwarded. Set `display: "block"` yourself to show one.
- `q` has no quotes, `legend` does not sit on the fieldset's border, `details` has no open state, `abbr[title]` has no dotted underline and a nested `h1` is not smaller.
- `font-size` has no keywords (`larger`, `xx-large`), so Chrome's monospace size below holds for lengths, `em` and `%` only.
- `<fieldset disabled>` does not disable its controls (see [Form control state](#form-control-state-disabled-enabled)).
- `th` is always a column header (`scope` is not forwarded).

## Images and icons

`<img>` takes a **filesystem path, `file://` URL, data URL, `blob:` URL, or
http(s) URL**. Pass a path or `file://` URL for local files, encode in-memory
bytes as base64 or wrap them in a `Blob`, or pass a remote URL and let GPUI
fetch it.

### `<img>`

`<img>` paints through GPUI's image element. It loads **PNG, JPEG, WebP, GIF,
SVG, BMP, TIFF, ICO, and Netpbm** from disk, data URLs, or http(s). SVG here is a
full-colour image, not a tintable icon.

```tsx
<img
  src={fileURLToPath(new URL('./photo.png', import.meta.url))}
  objectFit="cover"
  style={{ width: 240, height: 140, borderRadius: 12 }}
/>
```

```tsx
const src = `data:image/png;base64,${Buffer.from(pngBytes).toString('base64')}`

<img src={src} style={{ width: 240, height: 140 }} />
```

```tsx
<img
  src="https://example.com/avatar.png"
  objectFit="cover"
  style={{ width: 48, height: 48, borderRadius: 24 }}
/>
```

Set **both** `width` and `height`. GPUI fetches and decodes on a background
task. The tree does not wait. Without a definite size the box is empty until
decode, then jumps to the bitmap size.

Data URLs support every image format listed above. Base64 and percent-encoded
payloads are accepted. Base64 is read as browsers read it: white space is
ignored, padding may be left off, and the payload may itself be percent-encoded.
A `file://` URL's query and fragment are not part of the path. Remote URLs use
the same GPUI image cache as disk files. They are not written to a temp file.

`objectFit` matches CSS: `"contain"` (default), `"cover"`, `"fill"`,
`"scaleDown"`, or `"none"`. An empty `src` or a failed load shows a fallback
placeholder instead of crashing. A URL that is still loading paints an empty
box of the declared size. There is no spinner.

`onLoad` and `onError` fire once per `src` change, like the DOM events. The
`onLoad` payload carries `naturalWidth` and `naturalHeight` in pixels; `onError`
carries the reason in `value`. An empty `src` fires neither. As in a browser,
an `<img>` that `display: none` keeps out of the layout (itself or an ancestor)
still loads and fires them. Removing `src` clears the image.

```tsx
<img
  src={url}
  onLoad={(event) => setSize([event.naturalWidth, event.naturalHeight])}
  onError={(event) => console.warn('image failed:', event.value)}
/>
```

A `blob:` URL from `URL.createObjectURL(new Blob([bytes]))` works in this
process: the JS layer fetches the blob and hands the bytes to `setImage`. Revoke
the URL only after `onLoad`; a revoked URL fires `onError`. Blob URLs are not
files, so the box is empty until the fetch resolves, and it needs a runtime where
`fetch` accepts blob URLs (Bun does).

`borderRadius` clips the bitmap. GPUI paints the image with those corner
radii. A parent `overflow: "hidden"` wrapper does **not** clip an `<img>`
child. Put the radius on the image.

```tsx
<img
  src={avatarUrl}
  objectFit="cover"
  style={{ width: 32, height: 32, borderRadius: 16 }}
/>
```

### Live images from a buffer

A data URL still works, but it base64-encodes the bytes into the mutation JSON.
For a waveform, a canvas dump, or any frame you already have in memory, push
**raw bytes** through the `<img>` ref. That call skips JSON.

`setImage` takes encoded **PNG, JPEG, WebP, GIF, SVG, BMP, TIFF, ICO, or
Netpbm**. `setImagePixels` takes packed **RGBA** by default. Prefer pixels for
a live waveform. There is no PNG encode, and no JSON.

Pass `{ format: 'bgra' }` when your source already produces **BGRA**. That is
GPUI's native order, so the upload skips a full per-pixel swizzle. ffmpeg
(`-pix_fmt bgra`), VideoToolbox, and node-canvas `toBuffer('raw')` all produce
it.

```ts
img.current?.setImagePixels(width, height, rgba)
img.current?.setImagePixels(width, height, bgra, { format: 'bgra' })
```

Do not compress frames before the call. A PNG or JPEG encode costs far more
than the copy it saves.

Call either from `useLayoutEffect` after mount. A later React `src` **change**
overwrites the pixels. Alpha is straight, not premultiplied.

There is **no density argument**. `width` and `height` on `setImagePixels` are
bitmap pixels. `style.width` and `style.height` are the layout box. On a retina
display, upload **2x** (or `devicePixelRatio`) the box size so GPUI does not
stretch one logical pixel into four screen pixels.

```tsx
import { createCanvas } from 'canvas'
import { useLayoutEffect, useRef } from 'react'
import type { ImgInstance } from '@ghia/react'

function Waveform({ samples }: { samples: Float32Array }) {
  const img = useRef<ImgInstance>(null)

  useLayoutEffect(() => {
    const width = 1600
    const height = 160
    const canvas = createCanvas(width, height)
    const ctx = canvas.getContext('2d')
    ctx.fillStyle = '#1a1a2e'
    ctx.fillRect(0, 0, width, height)
    ctx.strokeStyle = '#5ca9ff'
    ctx.lineWidth = 2
    ctx.beginPath()
    for (let x = 0; x < samples.length; x++) {
      const y = height / 2 - samples[x]! * (height / 2 - 8)
      if (x === 0) ctx.moveTo(x, y)
      else ctx.lineTo(x, y)
    }
    ctx.stroke()
    img.current?.setImagePixels(width, height, canvas.toBuffer('raw'), {
      format: 'bgra',
    })
  }, [samples])

  return <img ref={img} objectFit="fill" style={{ width: 800, height: 80 }} />
}
```

node-canvas `toBuffer('raw')` is **BGRA** on little-endian machines (every
Apple Silicon, x86, and ARM64 desktop), with no row padding. It is
**premultiplied**, and Ghia expects straight alpha. That is identical only for
opaque pixels, which is why the example fills the background first. For a
transparent canvas, use `getImageData().data` with the default `'rgba'` format.

The [waveform example](../examples/waveform.tsx) writes BGRA by hand, at 2x.

### `<svg>`

`<svg>` rasterises the document with resvg in **full colour**, at the window's
device resolution, so fills, strokes, gradients and opacity all paint. Raw
`source` works on desktop and in the browser. Desktop apps can also use a local
`src` path. The drawing keeps its aspect ratio inside the box, centred, like
`preserveAspectRatio="xMidYMid meet"`.

The raster is made once per size, colour and document. A small SVG (up to about 4 KB of
markup, drawn at up to about 128 x 128 device pixels) is rasterised while the frame paints,
so an icon is there on its first paint, and so is any SVG while an animation runs on its
shapes. A bigger one at rest is rasterised on a background thread,
one job at a time per `<svg>`, and never holds up a frame. Until the job lands the `<svg>`
keeps drawing its previous raster, stretched to fit the box, and draws nothing on its first
paint. The view repaints when the new raster is ready, and a size, colour or document that
changed again while a job ran is rasterised once the job is done, skipping the ones in between.
The test renderer waits for these jobs before `render()` and `flush()` return.

`currentColor` in the SVG is the element's computed `color`, inherited like in
the DOM, so `style.color` recolours an icon drawn with `fill="currentColor"` and a
`color` on an ancestor reaches it too. An SVG that sets its own `color` on the
root keeps it. The default `color` is black, white under a dark `colorScheme`, and
an element with no fill paints black, as in a browser.

For application icons, prefer **raw SVG source**. It works with both Ghia
targets and lets a bundler embed each icon in the JavaScript bundle. Use `src`
only for a desktop app that intentionally ships loose asset files.

`src` is a filesystem path **or** a `data:image/svg+xml,…` URL. Vitest and some
Bun `import … with { type: 'file' }` bindings emit the data URL. Ghia decodes
both.

Give the element a `width` and `height`: an `<svg>` has no intrinsic size here.
Earlier versions drew a monochrome mask tinted `#e2e2e2` when no `color` was set;
now the SVG paints its own colours, so icons that used `fill="#000"` and relied
on `style.color` to tint them need `fill="currentColor"`.

#### Shapes as children

`<svg>` also takes DOM-style children, so an icon or a chart can be written as
JSX instead of a markup string: `path`, `circle`, `ellipse`, `rect`, `line`,
`polyline`, `polygon`, `g`, `image` and `text`, and what they refer to by `id`:
`defs`, `linearGradient`, `radialGradient`, `stop`, `clipPath`, `mask`,
`symbol`, `use`, `pattern`, `marker` and `filter` (`<rect fill="url(#fade)" />`,
`clipPath="url(#left)"`, `<use href="#bar" />`). They are valid only inside
`<svg>` (anywhere else is an error, `<text>` included: outside an `<svg>`, put the
string in a `<div>` or `<span>`), and they are not layout boxes: the `<svg>` paints them all as one image,
so they take no layout or paint `style` and no pointer events. Their `style` takes
[CSS animations](#css-keyframes-on-svg-properties) only, and the animation events fire from them.

- **`pattern`** tiles its children over a `fill="url(#id)"`: `patternUnits`,
  `patternContentUnits`, `patternTransform`, `x`, `y`, `width`, `height`,
  `viewBox`, `preserveAspectRatio` and `href`.
- **`marker`** is drawn at the vertices of a `path`, `line`, `polyline` or
  `polygon` that sets `markerStart`, `markerMid` or `markerEnd` to
  `url(#id)`. The `marker` prop sets all three that are not set themselves.
  It takes `markerWidth`, `markerHeight`, `markerUnits`, `refX`, `refY`,
  `orient`, `viewBox` and `preserveAspectRatio`.
- **`filter`** holds the `fe*` primitives (`feBlend`, `feColorMatrix`,
  `feComponentTransfer` with `feFuncR/G/B/A`, `feComposite`,
  `feConvolveMatrix`, `feDiffuseLighting` and `feSpecularLighting` with
  `feDistantLight`, `fePointLight` or `feSpotLight`, `feDisplacementMap`,
  `feDropShadow`, `feFlood`, `feGaussianBlur`, `feImage`, `feMerge` with
  `feMergeNode`, `feMorphology`, `feOffset`, `feTile`, `feTurbulence`) and is
  applied with the `filter` prop on a shape or `g`: `filter="url(#id)"`. Give
  it `filterUnits`, `primitiveUnits` and a region (`x`, `y`, `width`,
  `height`). This is the SVG attribute, so `filter` on an `<svg>` child is not
  the CSS `filter` style. Chain primitives with `in`, `in2` and `result`.
- **`text`**, `tspan` and `textPath` take their string children as the text,
  and `x`, `y`, `dx`, `dy`, `rotate`, `textLength`, `lengthAdjust`,
  `fontFamily`, `fontSize`, `fontWeight`, `fontStyle`, `textAnchor`,
  `dominantBaseline`, `letterSpacing`, `wordSpacing` and `textDecoration`. White
  space collapses as in a browser unless `xmlSpace="preserve"`. Text is drawn
  with the installed system fonts; an unknown `fontFamily` falls back to the
  default sans-serif.
- **`image`** draws `href` into `x`, `y`, `width` and `height`
  (`preserveAspectRatio` as in a browser). `href` is a `data:` URL, a
  `file://` URL or a file path. Unlike `<img src>`, a `blob:` or `http(s):`
  URL is not loaded: it is dropped with a warning, because the `<svg>`
  rasterises synchronously.

```tsx
<svg viewBox="0 0 24 24" width={24} height={24} style={{ color: '#b4b4b4' }}>
  <g fill="none" stroke="#000" strokeWidth={2} strokeLinecap="round">
    <circle cx={11} cy={11} r={7} />
    <path d="M16 16 L21 21" />
  </g>
</svg>
```

Props are camelCase, as in React DOM, and are written as kebab-case SVG
attributes (`strokeWidth` becomes `stroke-width`); the attribute names themselves (`stroke-width`, `fill-rule`), as Solid and the DOM
write them, are read too (by a transition and an animation as well), and the camelCase prop wins where both are given.
`xlinkHref` and `xlink:href` are written as `href`, which wins when both are set; the `marker` shorthand sets the
markers no `markerStart`/`marker-start` (and the rest) sets. `transform` is an SVG
transform list passed through as a string, and `strokeDasharray` takes a
number, a list or a string. `width` and `height` size the element unless
`style` sets its own; `viewBox` is the coordinate system the children draw in.
When both children and `source` or `src` are given, the children win.

The DOM `pathLength` attribute works as in a browser: it declares the length
that `strokeDasharray` and `strokeDashoffset` are measured in, so
`<path pathLength={1} strokeDasharray="0.5 1" />` strokes half of the outline.
Ghia measures the shape itself and writes absolute dash values, because the
rasteriser does not support the attribute.

`fill` and `stroke` keep their own colours, so animating them with
[`motion.path`](#animate-svg-shapes) changes hue. They take any colour a style
does: `light-dark()`, `color-mix()` and `color()` resolve in the `<svg>`'s colour
context and reach the rasteriser as `rgba()`.

#### Bun

Use Bun's [`text` loader](https://bun.sh/docs/bundler/loaders#text). The import
is a string containing the complete SVG, and `bun build` embeds it in the
bundle.

```tsx
import searchSvg from './assets/icons/search.svg' with { type: 'text' }

<svg
  source={searchSvg}
  style={{ width: 16, height: 16, color: '#b4b4b4' }}
/>
```

The chat example builds every sidebar and composer icon from raw SVG source this
way.

#### Node.js

For supported Node.js releases, read the icon once relative to the module. A
`URL` keeps the path correct across operating systems and avoids `__dirname`.

```tsx
import { readFileSync } from 'node:fs'

const searchSvg = readFileSync(
  new URL('./assets/icons/search.svg', import.meta.url),
  'utf8',
)

<svg
  source={searchSvg}
  style={{ width: 16, height: 16, color: '#b4b4b4' }}
/>
```

Node.js also has [text modules](https://nodejs.org/api/esm.html#text-modules),
but they currently require `--experimental-import-text`. Prefer
[`readFileSync`](https://nodejs.org/api/fs.html#fsreadfilesyncpath-options) until
text imports no longer need a runtime flag.

## `<webview>`

`<webview>` shows a web page inside the window, shaped after Electron's tag. The
page is a system `WKWebView` in a native view that the window composes with the
GPUI content, so it sits in the layout like any box, scrolls with its container,
and has your popovers over it. **macOS only**: elsewhere the element is an empty
box that logs a warning once, and its methods throw.

React:

```tsx
import { useRef, useState } from 'react'
import type { WebviewInstance } from '@ghia/react'

function Browser() {
  const view = useRef<WebviewInstance>(null)
  const [title, setTitle] = useState('')
  return (
    <div style={{ width: 640, display: 'flex', flexDirection: 'column', gap: 8 }}>
      <div style={{ display: 'flex', gap: 12 }}>
        <div onClick={() => view.current!.goBack()}>Back</div>
        <div>{title}</div>
      </div>
      <webview
        ref={view}
        src="https://example.com"
        style={{ width: 640, height: 400, borderRadius: 8 }}
        onPageTitleUpdated={(event) => setTitle(event.title!)}
        onDidFailLoad={(event) => console.error(event.errorCode, event.errorDescription)}
      />
    </div>
  )
}
```

Solid:

```tsx
import { createSignal } from 'solid-js'
import type { HostElement } from '@ghia/solid'

function Browser() {
  let view!: HostElement
  const [title, setTitle] = createSignal('')
  return (
    <div style={{ width: 640, display: 'flex', flexDirection: 'column', gap: 8 }}>
      <div style={{ display: 'flex', gap: 12 }}>
        <div onClick={() => view.goBack()}>Back</div>
        <div>{title()}</div>
      </div>
      <webview
        ref={view}
        src="https://example.com"
        style={{ width: 640, height: 400, borderRadius: 8 }}
        onPageTitleUpdated={(event) => setTitle(event.title!)}
        onDidFailLoad={(event) => console.error(event.errorCode, event.errorDescription)}
      />
    </div>
  )
}
```

### Loading and scripting

`src` is a full URL. Setting it to another value navigates; removing it leaves
the page where it is. The element is **300 by 150** unless `style` sizes it, as
Electron's tag is.

The ref carries Electron's methods:

| Method | Does |
|--------|------|
| `loadURL(url)` | Loads a full URL; throws for one without a scheme. Setting `src` does the same, but reports a bad one as `did-fail-load` |
| `reload()`, `stop()` | |
| `goBack()`, `goForward()` | |
| `canGoBack()`, `canGoForward()` | Read the history now |
| `getURL()`, `getTitle()` | `""` before the first load commits, and for a page with no title |
| `executeJavaScript(code)` | Runs `code` in the page and returns a `Promise` of the value of its last expression |

```ts
const links = await view.current!.executeJavaScript(
  'document.querySelectorAll("a").length',
)
```

`executeJavaScript` resolves with what JSON can carry (numbers, strings,
booleans, `null`, arrays, objects), and with `undefined` for `undefined`. It
rejects with the message of the error the script throws (`ReferenceError: Can't
find variable: nope`) and for a result that is not JSON, such as a function. A
promise it returns is not awaited. Scripts settle in the order they ran.

The page is made when the element is **first painted**, since a native view needs
the window. `loadURL` and `src` before that wait for it; the other methods throw
until it exists. A `<webview>` that is never visible never makes a page.
Unmounting the element destroys the page.

A `file:` URL may read the directory it is in, so a local page's relative
scripts, styles and images load. Any other URL is requested as given.

### Events

| Event | Props | Payload fields |
|-------|-------|----------------|
| `did-start-loading` | `onDidStartLoading` | |
| `did-stop-loading` | `onDidStopLoading` | Also after a failed load |
| `did-navigate` | `onDidNavigate` | `url` — a navigation committed |
| `page-title-updated` | `onPageTitleUpdated` | `title`, `explicitSet` — `true` when the page set it |
| `did-fail-load` | `onDidFailLoad` | `errorCode`, `errorDescription`, `validatedUrl` |

They fire at the `<webview>` only: they do not bubble, cannot be cancelled, and
an ancestor's handler never sees them. **`errorCode` is an `NSURLError` code**,
not a Chromium net error: `-1009` is no connection (Electron: `-106`), `-999` a
load that was cancelled (`-3`), `-1100` a file that does not exist, `-1002` a
`src` that is not a URL.

### Layering, clipping and looks

The page and GPUI content layer by **paint order**. What is painted before the
`<webview>` and overlaps it is drawn under the page; what is painted after it,
and overlaps it, is drawn over the page. So a popover, a tooltip, a dropdown
(`<anchored>`) or a later sibling with `position: absolute` shows over the page,
and a background behind it stays behind. Content that does not overlap the page
does not matter. Any number of pages work, in the same order.

- **Clipping.** An `overflow` ancestor cuts the page to the rectangle of its
  box: a page in a scroll container is cut at the container's edge and moves
  with it in the same frame as the GPUI content beside it. Rounded clips of
  ancestors do not apply.
- **Hidden.** `display: none`, `visibility: hidden`, content that
  `contentVisibility` skips, and a page scrolled wholly out of its container hide
  the view. The page is kept, with its history and state, and shows again when
  the element does.
- **Opacity.** `opacity` on the element and on its ancestors applies to the page.
- **Corners.** A `borderRadius` that is the same circle on all four corners cuts
  the page; any other corners leave it square.

Transforms, filters, masks, `clipPath`, blend modes and non-uniform radii do not
apply to the native view: see [the deviations](./fork/deviations.md#webview-and-window-composition).

### Pointer and wheel

Where the page shows, pointer events go to the page, **and GPUI sees them first**:
hover, `:active`, a click outside a popup, the focus change of a press and the
pointer handlers of the `<webview>` and its ancestors all run, then the page gets
the event (an `<iframe>` would keep them from the parent). Over a popover painted
above the page, the pointer belongs to the popover only.

The wheel over the page is the page's alone: it scrolls the page and does not
scroll the container around it. A wheel over GPUI content above the page is GPUI's,
and goes on to the page below when that content does not use it. The cursor over
the page is WebKit's.

### Focus and the keyboard

A press on the page focuses the `<webview>` element, as a press on an `<iframe>`
does: the focused GPUI element blurs, the `<webview>` gets `focus` and
`focusin`, and the page has the keyboard. `view.focus()` and `view.blur()` do
the same, and focusing any other element, by click, Tab or `.focus()`, takes the
keyboard back.

The `<webview>` is a Tab stop like a text control (`tabIndex={-1}` leaves it out of
the order, and `focus()` still focuses it). Tab from GPUI lands on the first
tabbable element in the page and Shift+Tab on its last. Tab past the last one,
or Shift+Tab before the first, leaves the page for the next element in the
window.

Keys typed into the page are the page's: no `keydown` reaches the `<webview>` or
`window`. It never dims under [`keyboardFocusDim`](#focus-styles), since a page is
content and not a control; `style={{ keyboardFocusDim: true }}` makes it dim.

### Testing a page

The test renderer opens no web engine. A page is scripted: `getWebviewCommands(id)`
lists what the element asked of it, `simulateWebviewNavigate`, `…Title`,
`…StartLoading`, `…StopLoading`, `…Fail` make it report, `settleWebviewScript`
answers a script, and `setWebviewHistory` sets the history. `getWebviewSurface(id)`
reads where the last frame put the page (position, clip, opacity, corner radius,
layer) and `getCompositionLayers()` lists the layers of the frame.

## `<nativeview>`

`<nativeview>` is a `div` with a native layer in it, for a **separate library** that
puts its own AppKit view (a visual-effect view, a map, a Metal view) between the
layers GPUI draws. Ghia does not know what the view is: it places it, clips it and
keeps it in the paint order, and the library never links GPUI. The only thing that
crosses is the address of a content `NSView`. **macOS only**: elsewhere the element
is an empty box that lays out its children and logs a warning once, and `onAttach`
is never called.

```tsx
<nativeview
  style={{ width: 320, height: 200, borderRadius: 16, overflow: 'hidden' }}
  nativeEvents
  onAttach={(view) => library.attach(view)}
  onDetach={() => library.detach()}
>
  <div>Over the native view</div>
</nativeview>
```

It is a `div` in every other respect: sized, laid out, styled, scrolled and
hit-tested like one, and its children are ordinary children.

- **`onAttach(view: bigint)`**: the native surface exists; `view` is the address of
  its content `NSView`, already the size of the element's padding box. The library
  adds its own view to it, filling it (`autoresizingMask` width and height sizable).
  Called once per element, synchronously, inside the frame that makes the surface:
  before that frame is presented, so the view and the content around it appear
  together. Not called at all if the element is gone before its first frame. Like
  `onDetach` it cannot call Ghia (see below); the state it writes in a component is a
  later batch, so children that wait for `onAttach` show one frame after the view:
  render them from the first frame instead.
- **`onDetach()`**: the surface is about to be taken down. Called synchronously, on
  unmount (inside the update that removes the element) and on window close, exactly
  once for every `onAttach`. `display: none` hides the surface and does not detach; a
  keyed reorder does not detach.
- **The library must remove and release its view in `onDetach`.** The pointer is
  valid from `onAttach` until `onDetach` returns; using it afterwards is undefined
  and can crash. Ghia calls from inside `onAttach` or `onDetach` fail ("A renderer
  call cannot be nested…"): touch only your view.
- **`nativeEvents`** (default off): see Pointer below.

### Layers and geometry

The element's own paint (background, border, outline and every `boxShadow`, as a
`div` paints them, the outer shadow and the outline not cut by its own `overflow`) is
painted first, then the native view, then its children, then later siblings, as DOM
paints a first child. An inset `boxShadow` is under the view, which covers it. The view fills
the element's padding box (the border stays visible around it) and follows the box
through scroll, resize, `translate` / `scale` transforms and `opacity`;
`display: none`, `visibility: hidden` and skipped `contentVisibility` hide it.
An ancestor's `opacity` (held or animating) fades the view with the rest of its subtree
and the children stay above it; the opacities of all the ancestors multiply, and a
`filter`, `mask` or `clip-path` ancestor applies to the content around the view, not
to the view (see [the deviations](./fork/deviations.md#nativeview)).

### Clipping follows `overflow`

With the default `overflow: visible` the element's box and radius do **not** cut the
view, so it can draw outside its box (an outer shadow, edge highlights) up to the
clips of its ancestors. `overflow: hidden` (or `clip`) cuts it to the padding box
and to the inner `borderRadius` (all four corners the same circle; otherwise square).
Ancestor `overflow` clips always apply, as rectangles: a rounded ancestor clip does
not round the view. See [the deviations](./fork/deviations.md#nativeview).

### Pointer

By default the view takes no pointer events: `onClick`, hover and the rest on the
`<nativeview>` and its children work as on a `div`, whatever the library's view
answers to `hitTest:`. With `nativeEvents`, a point where GPUI has nothing above the
view goes to the library view's own `hitTest:` (a plain `NSView` returns itself, so
return `nil` for the points you want to leave to GPUI), and a `nil` falls back to
GPUI. GPUI content above the view (children, popovers painted later) always wins,
and GPUI sees a press first, then the library view; `stopPropagation()` on
`pointerdown` withholds it. `pointerEvents: 'none'` turns `nativeEvents` off.

Focus stays with GPUI unless the library makes its view first responder itself; a
click on a GPUI element takes the keyboard back. The element is not a tab stop.

The details for a library author, with a minimal addon, are in
[docs/fork/nativeview.md](./fork/nativeview.md).

## Supported Events

| Event | Props | Payload fields |
|-------|-------|----------------|
| Click | `onClick` | the mouse fields below, `detail` — primary button only. Fires on the nearest common ancestor of the press and release targets |
| Aux click | `onAuxClick` | as `onClick` — non-primary buttons |
| Double click | `onDoubleClick` | as `onClick`, after the click whose `detail` is 2 |
| Context menu | `onContextMenu` | as `onClick`, on the secondary button **press**, and on macOS on a ctrl+primary press (`button` 0) |
| Mouse down / up | `onMouseDown`, `onMouseUp` | the mouse fields below, `button`, `detail` — not fired for a press whose `pointerdown` was cancelled |
| Mouse move | `onMouseMove` | the mouse fields below, `pressedButton`; `movementX` and `movementY` carry the motion. Not fired while a press whose `pointerdown` was cancelled is held |
| Mouse enter / leave | `onMouseEnter`, `onMouseLeave` | `relatedTarget` — do not bubble, fire per element in DOM order |
| Mouse over / out | `onMouseOver`, `onMouseOut` | `relatedTarget` — bubble |
| Pointer events | `onPointerDown`, `onPointerMove`, `onPointerUp`, `onPointerEnter`, `onPointerLeave`, `onPointerOver`, `onPointerOut` | the mouse fields, plus `pointerId` (1) and `pointerType` (`"mouse"`); `onPointerMove` carries the motion in `movementX` and `movementY`, which are `0` on every other mouse and pointer event. `onPointerCancel` fires on the press target when a `draggable` drag starts. As in the DOM, `pointerdown` fires when the first button goes down and `pointerup` when the last comes up; a button pressed or released in between is a `pointermove` with that `button` and the updated `buttons` (the mouse events still fire for every button). Boundary events come as all four pointer ones, then all four mouse ones |
| Drag target | `onDragEnter`, `onDragOver`, `onDragLeave`, `onDrop` | the mouse fields, `dataTransfer` — for files dragged in from the OS and for `draggable` elements; `relatedTarget` on enter and leave. All bubble |
| Drag source | `onDragStart`, `onDrag`, `onDragEnd` | the mouse fields, `dataTransfer` — on a `draggable` element. All bubble |
| Click outside | `onMouseDownOutside` | the mouse fields below, `button` — `target` is the pressed element, `currentTarget` the listening one |
| Key down | `onKeyDown`, `onKeyDownCapture` | `key`, `code`, `keyChar`, `repeat`, `isComposing`, `shiftKey`, `ctrlKey`, `altKey`, `metaKey`, `modifiers` |
| Key up | `onKeyUp`, `onKeyUpCapture` | `key`, `code`, `keyChar`, `repeat`, `isComposing`, `shiftKey`, `ctrlKey`, `altKey`, `metaKey`, `modifiers` |
| Composition | `onCompositionStart`, `onCompositionUpdate`, `onCompositionEnd` | `data` — bubble from the `<input>` or `<textarea>` being composed in, not cancelable. See [Input method composition](#input-method-composition) |
| Clipboard | `onCopy`, `onCut`, `onPaste`, with `on…Capture` twins | `clipboardData`, a `DataTransfer`. Bubble from the focused element, cancelable. See [Clipboard events](#clipboard-events) |
| Focus | `onFocus`, `onFocusCapture` | `focusVisible`, `relatedTarget`. See [Focus events](#focus-events) |
| Blur | `onBlur`, `onBlurCapture` | `focusVisible`, `relatedTarget` |
| Focus in | `onFocusIn`, `onFocusInCapture` (Solid; React's `onFocus`, `onFocusCapture`) | `focusVisible`, `relatedTarget`. Bubbles |
| Focus out | `onFocusOut`, `onFocusOutCapture` (Solid; React's `onBlur`, `onBlurCapture`) | `focusVisible`, `relatedTarget`. Bubbles |
| Wheel | `onWheel`, `onWheelCapture` | `deltaX`, `deltaY`, `deltaMode`, `clientX`, `clientY`, `offsetX`, `offsetY`, `buttons`, `precise`, `touchPhase`, `modifiers`. Bubbles, cancelable. See [The wheel](#the-wheel) |
| Scroll | `onScroll` | `scrollTop`, `scrollLeft` — scroll containers, not `<virtual-list>` |
| Content visibility | `onContentVisibilityAutoStateChange` | `skipped` — an element with `contentVisibility: "auto"` began or stopped skipping its content. Bubbles, cancelable, has an `…Capture` twin. See [Skipping content with `contentVisibility`](#skipping-content-with-contentvisibility) |
| Layout | `onLayout` | `width`, `height`, `x`, `y` — any element a `ResizeObserver` works on (`<div>`, `<span>`, `<input>`, `<img>`, `<svg>` and the other built-in elements). See also `ResizeObserver` and `IntersectionObserver` under [Measure an element](#measure-an-element) |
| Input | `onInput` (React: also `onChange` of a text control) | `value`, `inputType`, `data`, `isComposing` — once per edit of an `<input>` or `<textarea>`, once per toggle of a checkbox or radio, and once per key that moves a range. Bubbles, not cancelable. See [The input and change events](#the-input-and-change-events) |
| Change | `onChange` (React: of a checkbox or radio) | `value` — an `<input>` or `<textarea>` whose value the user committed on blur or Enter, a checkbox or radio that was toggled, or a range a key moved. Bubbles, not cancelable. See [The input and change events](#the-input-and-change-events) |
| Submit | `onSubmit` | `formData`, `submitter` — `<form>`, bubbling. See [Forms](#forms) |
| Webview | `onDidStartLoading`, `onDidStopLoading`, `onDidNavigate`, `onPageTitleUpdated`, `onDidFailLoad` | `url`, `title`, `explicitSet`, `errorCode`, `errorDescription`, `validatedUrl` — `<webview>` only, at the element, not bubbling. See [`<webview>`](#webview) |
| Native view | `onAttach`, `onDetach` | `nativeHandle` (decimal digits) — `<nativeview>` only, at the element, not bubbling; the handlers get the `bigint` and no event. See [`<nativeview>`](#nativeview) |
| Toggle file | `onToggleFile` | `value` (file path) — `<diff>` only |
| Show more | `onShowMore` | `value` (hidden line count) — `<diff>` only |
| Line click | `onLineClick` | `value`, `oldLine`, `newLine` — `<diff>` only |
| Link click | `onLinkClick` | `value` (URL) — `<markdown>` only |
| Selection change | `onSelectionChange` | `value` (joined selected text) — window-level on `render()` |
| Appearance change | `onAppearanceChange` | `value` (`"light"` or `"dark"`) — window-level on `render()` |

Every pointer, mouse, drag and composition handler also has a capture-phase twin:
`onClickCapture`, `onPointerDownCapture`, `onDropCapture`, and so on.
`onMouseDownOutside` is Ghia's own event and has none.

`onMouseDownOutside` fires after `pointerdown` and `mousedown` of a press, for any button, on every element
that listens for it and does not contain the pressed element. A press that hits no element at all is outside
every listener, the root's included, and its `target` is the root. "Contain" follows the logical tree, so a press
inside an `<anchored>` popup declared under an element is inside that element, and a press on an overlay that
only paints above it is outside. The handler runs at the listening element alone: it does not bubble, and
`target` is the element that was pressed. A press the dispatcher retargets, such as one on a pointer-captured
element, reports the captured element.

Events are DOM-shaped and propagate like the DOM. A handler receives
`target`, `currentTarget` and `relatedTarget`, `composedPath()`, `eventPhase`,
`bubbles`, `cancelable`, `defaultPrevented`, `stopPropagation()`,
`stopImmediatePropagation()` and `preventDefault()`, plus `clientX`/`clientY`,
`offsetX`/`offsetY`, `button`, `buttons`, `detail`, `pointerId`, `pointerType`
and `modifiers` where the event has them.

`target`, `currentTarget` and `relatedTarget` are **elements**, for every
event: the same object a `ref` gives in that adapter (React's host instance,
Solid's element), so they compare with `===` and a handler can call
`event.target.getBoundingClientRect()`. During the `window` and `document`
phases `currentTarget` is that object. `target` is `null` only for an event
aimed at the window alone (a key sent before the first root has mounted its `body`), and `relatedTarget` is `null` when there is no other element. A native
element id is still there as `event.elementId`, for the renderer methods that
take one (`renderer.scrollTo(elementId, ...)`). `composedPath()` lists the
elements the event travels through, target first and `html` last, without
`window` and `document`.
`x`/`y` are the same as `clientX`/`clientY`. `offsetX`/`offsetY` are relative
to the target's padding edge, read from its laid-out border. Native only produces an event type when the
target or one of its ancestors listens for it (the drag events below are the exception, except `drag`). Capture
handlers run from the root down to the target, then the target's handlers,
then bubble handlers back up. `mouseenter`, `mouseleave`, `pointerenter` and
`pointerleave` do not bubble. Event types are the lowercase DOM names
(`event.type === "pointerdown"`), and so are the keyboard and focus events
(`keydown`, `keyup`, `focus`, `blur`, `focusin`, `focusout`).

**`onFileDrop` is removed.** Files dragged in from Finder or the OS are DOM
drag events, delivered along the path under the pointer:

- `dragenter` goes to the element the files moved onto, then `dragleave` to the
  one they left (`relatedTarget` is the other element). `dragover` follows on
  every move. When the files leave the window, `dragleave` goes to the last
  target with no `relatedTarget`.
- A drop on the window outside every element targets the root.
- A drag fires no pointer or mouse event, as in a browser: no `pointermove`,
  `mouseover`, `mouseup` or `click`, and nothing is hovered.
- `drop` is delivered only if the last `dragover` was cancelled with
  `event.preventDefault()` and left `dataTransfer.dropEffect` other than
  `"none"`. Otherwise the target gets `dragleave` instead, as in the DOM.
  Every `dragover` handler on the path decides, so accept the drop where the
  files should land:

```tsx
<div
  onDragOver={(event) => event.preventDefault()}
  onDrop={(event) => {
    for (const file of event.dataTransfer?.files ?? []) {
      console.log(file.path, file.name, file.size, file.type, file.lastModified)
    }
  }}
/>
```

`event.dataTransfer` is one [`DataTransfer`](#datatransfer) for the whole drag. `files` entries carry
`path` (absolute), `name`, `size` in bytes, `type` and `lastModified` in
milliseconds since the epoch. `type` is a MIME type guessed from the extension,
or `""`. A file that is not valid UTF-8 or cannot be read is left out, and a
drag with no readable file fires no event. `types` is `["Files"]`; `getData`
returns `""` and `setData` does nothing, as in a browser while a drag is
protected. `dropEffect` starts as `"copy"` on each `dragenter` and `dragover`
and can be set to `"none"`, `"move"` or `"link"`. On macOS the `dragover` also
answers the app the files come from: the drag cursor shows the `dropEffect` of a
cancelled `dragover`, and a drop the page would not take (not cancelled, or
`"none"`) is refused at the OS, so the files slide back. The effect is limited
to what the source allows (holding a modifier narrows it), and a drag with no
readable file is refused. Unlike other pointer events, these four are sent to
JS whether or not something listens, since JS needs every `dragover` to know
whether the drop was accepted. They are also delivered synchronously on macOS,
where the handler runs inside the OS drag callback; a handler that takes long
holds up the drag cursor.

**Dragging an element.** `draggable` makes an element a drag source, like the DOM attribute (a boolean, or the DOM's
text: `"true"` is on and `"false"` is off). A primary press
on it, or on anything inside it that is not itself `draggable`, followed by a move of
more than 4px (logical pixels, from the press) starts a drag:

```tsx
<div
  draggable
  onDragStart={(event) => {
    event.dataTransfer?.setData('text/plain', 'clip-7')
    event.dataTransfer!.effectAllowed = 'move'
  }}
  onDragEnd={(event) => console.log(event.dataTransfer?.dropEffect)}
/>
<div
  onDragOver={(event) => event.preventDefault()}
  onDrop={(event) => move(event.dataTransfer?.getData('text/plain'))}
/>
```

- The press target gets `pointercancel` and the pointer leaves it
  (`pointerout`, `pointerleave`, `mouseout`, `mouseleave`). `dragstart` follows
  at the source, the nearest `draggable` element from the press target up. From then
  until the drag ends no pointer or mouse event fires, nothing is hovered, and
  the release is not a click.
- Each move sends `drag` to the source, then the target events of a file drag
  to what is under the pointer: `dragenter`, `dragleave` (`relatedTarget`
  is the other element) and `dragover`. Dropping on the window outside every element targets the root.
- The release sends `drop` to the target, then `dragend` to the source. `drop`
  is delivered under the rules of a file drag: only if the last `dragover` was
  cancelled with `preventDefault()` and `dropEffect` is not `"none"` and is allowed by
  `effectAllowed`; otherwise the target gets `dragleave` instead. `dragend` reports
  `dropEffect`: the effect the drop took, or `"none"` if nothing was dropped.
- Escape cancels the drag: `dragleave` at the target, then `dragend` at the source with
  `dropEffect` `"none"`. As in Chrome the key is swallowed: no `keydown` for that Escape reaches
  an element, `window` or `document` listener, and no layer (a dialog) closes on it. Escape
  with no drag in progress is an ordinary key.
- `event.preventDefault()` in `onDragStart` cancels the drag. The drag has
  already started when JS runs, so a move or two may already have been
  sent; JS drops them, and pointer events carry on from the next input.
- A drag does not start while another element holds pointer capture. If the source itself
  holds it, it is released (`lostpointercapture`) as the drag starts.

`event.dataTransfer` is one [`DataTransfer`](#datatransfer) for the whole drag, in DOM protected mode:
`setData`, `getData`, `clearData`, `types`, `effectAllowed` and `dropEffect`.
`setData` and `effectAllowed` work in `dragstart` only. `getData` works in
`dragstart` and `drop` and returns `""` in every other event, `dragover` included.
`setDragImage` is accepted and does nothing: Ghia does not draw a drag image, so
nothing follows the pointer. The drag stays inside the window: it cannot drop on
another app, and a drag from another app is a file drag. What a drag image would take is in
[deviations](./fork/deviations.md#events-and-input).

**`onWheel`** reports wheel input: the delta, before any scroller has applied it,
signed like the DOM (`deltaY` is positive for down). **`onScroll`** reports the
result, after any cause: the wheel, a scrollbar drag, the keyboard, `scrollTo`,
`scrollIntoView`, a smooth animation, or content that shrank under the offset.
`scrollTop` and `scrollLeft` are pixels from the start, as on the DOM element. The
offset at the first paint is the baseline and is not reported. Use
`onVisibleRange` on a `<virtual-list>`. See [Scrolling](#scrolling).

```tsx
<div
  style={{ height: 300, overflow: 'scroll' }}
  onScroll={(event) => setStuck(event.scrollTop > 80)}
>
  {rows}
</div>
```

**`onLayout`** is `ResizeObserver` for an element, so it works on every element a
`ResizeObserver` does, built-in ones such as `<input>` and `<img>` included. It fires after the first paint
that has the listener and again each time the element's **size** changes, with
its border box: `width` and `height`, and `x` and `y` in window pixels. Moving
without resizing, as a row does when a list scrolls, fires nothing. Removing the
listener and adding it back reports the size again. An element with
`display: "none"` has no box, so it reports nothing until it is shown. One with
`visibility: "hidden"` keeps its box and reports it.

```tsx
<div onLayout={(event) => setWidth(event.width ?? 0)} style={{ flex: 1 }} />
```

The event arrives after the frame that laid the element out, so a handler that
sets state paints the new size one frame later. Read it for decisions such as
which layout to render, not to position something against the element in the
same frame.

Only a focusable element holds a GPUI `FocusHandle`: an enabled input or
textarea, or an element with a `tabIndex`. A key or focus listener alone does not
make a `div` focusable; add `tabIndex` (see
[What is focusable](#what-is-focusable)).

`onMouseLeave` also fires when the pointer leaves the **window** without a final
move over the element, and the element's `hover` style ends with it.

### Click without a pointer

The VoiceOver Press and Enter or Space on a `<button>`, or on a `Button` (`buttonProps`), deliver a
`click` like `HTMLElement.click()` does: `detail` 0, `pointerId` -1, `pointerType`
`""`, `buttons` 0, no position, and a `target` and `path`, so it bubbles to the
ancestors' `onClick`. A host ref has the same `click()`, and
`renderer.clickElement(elementId)` is the same call on the renderer. In your own
`onKeyDown` or `onKeyUp`, call `click()` on the ref of the element that listens.
`click()` and the VoiceOver Press do nothing on a `button`, `input`, `textarea` or
`select` that is `disabled`, or on an element inside one, as in HTML (a `<fieldset disabled>` does not count: see [Form control state](#form-control-state-disabled-enabled)). A disabled
`Button` or `SelectTrigger` is one too (see [Form control state](#form-control-state-disabled-enabled)).
Every mouse and pointer event type has `pointerId` and `pointerType` as required
fields: `1` and `"mouse"` for the mouse. A pointer event (`pointerdown`, `pointermove`,
`pointerup`, `pointercancel`, `pointerover`, `pointerout`, `pointerenter`, `pointerleave`,
`gotpointercapture`, `lostpointercapture`, and `click`, `auxclick` and `contextmenu`, which are
PointerEvents in Chrome) also has `isPrimary`: `true`, because Ghia has one pointer, except on a
`click`, `auxclick` or `contextmenu` that no pointer made (`pointerId` `-1`: Enter or Space on a
button, the VoiceOver Press, `el.click()`), where it is `false`. Every event has `nativeEvent`, the event itself, which is what a library that wraps
events reads the DOM event from (a React synthetic event has the same member).

### Event classes

Every event Ghia delivers is an instance of the DOM class of its type, and of `Event`: a `click`, `auxclick`, `contextmenu` and every `pointer*` type is a `PointerEvent`; the other mouse types a `MouseEvent`; `wheel` a `WheelEvent`; the drag types a `DragEvent`; `keydown` and `keyup` a `KeyboardEvent`; `focus`, `blur`, `focusin` and `focusout` a `FocusEvent`; `input` and `beforeinput` an `InputEvent`; the composition types a `CompositionEvent`; `copy`, `cut` and `paste` a `ClipboardEvent`; the transition types a `TransitionEvent` and the animation types an `AnimationEvent`. Any other type is a plain `Event`. The classes are exported by `@ghia/native/host` and installed as globals where the runtime has none (`UIEvent`, `MouseEvent`, `PointerEvent`, `WheelEvent`, `DragEvent`, `KeyboardEvent`, `FocusEvent`, `InputEvent`, `CompositionEvent`, `ClipboardEvent`, `TransitionEvent`, `AnimationEvent`), so `event instanceof PointerEvent` and `new (element.ownerDocument.defaultView.PointerEvent)('click', { bubbles: true, shiftKey: true })` work as they do in a browser. Each takes the DOM's constructor arguments (the type and an init dictionary with the DOM's defaults: `new MouseEvent('click')` has `clientX` 0 and `relatedTarget` `null`), and is a subclass of the runtime's own `Event`, so `Event`, `CustomEvent` and `EventTarget` are untouched. Pass one to [`dispatchEvent`](#listeners-and-dom-members-on-an-element) to send it through the tree.

`getModifierState(key)` is on `MouseEvent` (so on pointer, wheel and drag events) and `KeyboardEvent`: `"Shift"`, `"Control"`, `"Alt"` and `"Meta"` read the four modifier fields (`shiftKey`, `ctrlKey`, `altKey`, `metaKey`, which every mouse and key event has), and any other key (`"CapsLock"`, `"NumLock"`) is `false` on a delivered event, since no platform reports them to Ghia. A constructed event answers for the `modifier*` members of its init (`new KeyboardEvent('keydown', { modifierCapsLock: true })`).

`isTrusted` is `true` on an event Ghia delivered from input and `false` on one an app dispatched. `returnValue` and `cancelBubble` read and write the same flags as `defaultPrevented` and `stopPropagation()`, and `srcElement` is `target`. A delivered event is built from the prototype of its class and not with the runtime's constructor, which is why it is cheap; [what that costs](fork/deviations.md#events-and-input) is that its inherited native methods (`initEvent`) throw, and that it cannot be given to a runtime `EventTarget`'s `dispatchEvent`.

### Pointer capture

Nothing captures the pointer on its own. Listening for `onMouseDown` and
`onMouseMove` on one element does not keep the moves coming once the pointer
leaves it: that element hears only what happens over it, as in the DOM. To keep
a gesture alive past the element's edge, past its parent, and past the window,
capture the pointer on the press with `setPointerCapture`, like HTML
[`setPointerCapture`](https://developer.mozilla.org/en-US/docs/Web/API/Element/setPointerCapture):

```tsx
const handle = useRef<PublicInstance>(null)

<div
  ref={handle}
  style={{ cursor: 'grab', active: { cursor: 'grabbing' } }}
  onPointerDown={(e) => handle.current?.setPointerCapture?.(e.pointerId)}
  onPointerMove={moveDrag}
  onPointerUp={endDrag}
/>
```

`onMouseDown` works the same way; its event carries `pointerId` too. A full-window
overlay mounted on the press cannot replace the capture: the overlay does not
exist yet when the press happens, and a release past the window edge is lost.
Only the capturing element receives moves while the gesture runs, and only the
hovered element receives them otherwise, so the cost is one event per pointer
move. A press on a child is still a click on that child: listening for
`onMouseDown` and `onMouseMove` swallows nothing.

A host ref has `setPointerCapture(pointerId)`, `releasePointerCapture(pointerId)`
and `hasPointerCapture(pointerId)`, as DOM elements do. The mouse is pointer
`1`; any other `pointerId` throws for all three. `setPointerCapture` also throws
for an element that is not in the tree, while `releasePointerCapture` on one does
nothing and `hasPointerCapture` returns `false`.

While an element holds the capture, pointer and mouse events target it, with the
event path built from it, wherever the pointer is. `:hover` and the boundary
events follow, as in Chrome: the chain the pointer was in gets `pointerout` and
`pointerleave`, the capturing element gets `pointerover` and `pointerenter`.
`gotpointercapture` fires before the first event the capture changes. The capture
ends once the last button is up, in the Pointer Events order: `pointerup`, then
`lostpointercapture`, then `mouseup`, then `click`. Removing the element ends the
capture with no event.

The call is in force when it returns: `hasPointerCapture` is `true` right after
`setPointerCapture`, and the next native pointer input is already aimed at the
element. `gotpointercapture` (and `lostpointercapture` after a release) fires
with that input, before its other events, which is when the DOM fires it. On
Windows and Linux a `pointerdown` handler runs after native has moved on, so a
move that arrives before it is not captured. Calling `setPointerCapture` with no
button down does nothing, as in Chrome. `renderer.setPointerCapture(elementId, pointerId)`,
`releasePointerCapture` and `hasPointerCapture` are the same calls on the
renderer.

### Pointer lock

`requestPointerLock()` on a host ref hides the cursor and freezes it, so a
drag-to-adjust number, a camera or a canvas pan can keep turning however far
the mouse travels, like HTML
[`requestPointerLock`](https://developer.mozilla.org/en-US/docs/Web/API/Element/requestPointerLock):

```tsx
const dial = useRef<PublicInstance>(null)

<div
  ref={dial}
  onMouseDown={() => dial.current?.requestPointerLock?.()}
  onMouseMove={(e) => turn(e.movementX)}
/>

document.addEventListener('pointerlockchange', () => {
  setLocked(document.pointerLockElement !== null) // the locked element, null once released
})
document.addEventListener('pointerlockerror', () => {
  console.warn('could not lock')
})
```

While the lock is held, pointer and mouse events target the lock element, as
with capture, wherever the mouse is, and `clientX`/`clientY` stay at the
position the pointer had when the lock began. The motion is in `movementX` and
`movementY`. `renderer.exitPointerLock()` releases it, and
`renderer.pointerLockElement()` returns the locked element's id or `null`.
`renderer.requestPointerLock(elementId)` is the same call as the ref's.

On macOS the lock is taken inside the call, from an input handler too:
`renderer.pointerLockElement()` and `document.pointerLockElement` are the
element as soon as `requestPointerLock()` returns, and the next pointer event is
already aimed at it. (The DOM sets `pointerLockElement` a task later.) The
outcome arrives afterwards, as events, so a handler never hears it inside the
call that asked. Elsewhere the next frame applies the request.

`pointerlockchange` and `pointerlockerror` are DOM events at `document`: listen
with `document.addEventListener('pointerlockchange', ...)`, the `document` and
`window` objects `@ghia/react` and `@ghia/solid` export. `event.target` is
`document`, as in the DOM, and they run the window propagation (window capture,
document capture, document bubble, window bubble), bubble and cannot be
cancelled. The element is `document.pointerLockElement`, like
`document.activeElement`; an error names none.

- `pointerlockchange` fires when the lock element changes: the lock was
  granted, moved to another element, or ended. `document.pointerLockElement` is
  the new lock element, `null` once the lock is gone. A lock ends by
  `exitPointerLock()`, when the window loses focus (the platform releases it),
  and when the locked element leaves the tree.
- `pointerlockerror` fires when a request fails: the element is not in the
  tree, or the platform refused.

Asking again for the element that already holds the lock does nothing. Asking
for another one moves the lock without releasing the cursor.

Only macOS can lock the pointer (`CGAssociateMouseAndMouseCursorPosition`), and
only for the active window. On Windows and Linux every request fails with
`pointerlockerror`.

`movementX` and `movementY` are on every pointer, mouse, wheel and drag event.
On `pointermove` and `mousemove`, locked or not, they are how far the pointer
moved since the previous move, in logical pixels, from the platform's own
relative motion; on every other event they are `0`, as in the DOM. They are
`0` on a move too where the platform reports no relative motion (everything but
macOS). They are required fields of `HostMouseEvent`.

Under test the offscreen window is never active, so a real lock is always
refused. `TestRenderer` runs a simulated platform instead: `requestPointerLock`
and `exitPointerLock` take the lock in the call, from a handler too, and deliver the events,
`simulatePointerLockGranting(false)` makes the platform refuse, and
`simulatePointerLockLost()` drops the lock as a deactivation does. The
simulated platform reports no motion unless a move says so:
`nativeSimulateMouseMove(x, y, modifiers, { x: 4, y: -3 })`.

`onClick` fires on primary-button mouse-up. Use **`onAuxClick`** for the others,
and read `event.isRightClick`. `onMouseDown` and `onMouseUp` see every
button through `event.button` (`0` left, `1` middle, `2` right).

## Supported Styles

CSS-like styling via the `style` prop:

```tsx
<div style={{
  display: 'flex',
  flexDirection: 'column',
  gap: 8,
  padding: 16,
  backgroundColor: '#3b82f6',
  borderRadius: 8,
}}>
  <div style={{ color: '#ffffff', fontSize: 18 }}>
    Hello GPUI!
  </div>
</div>
```

In Solid, a `style` object's keys may also be CSS property names, as on the web where Solid writes
each key with `style.setProperty`: `style={{ 'white-space': 'nowrap', 'z-index': 1, '--gap': '4px' }}`
is `whiteSpace`, `zIndex` and the custom property `--gap`. The camelCase keys keep working, a custom
property keeps its name, a motion value is bound under either spelling, and where two keys name one
property the later one wins. The vendor-prefixed names a style key is also known by work in a Solid key and in
`style.setProperty`: `-webkit-app-region` (Electron's name for `appRegion`), `-webkit-line-clamp` and
`-webkit-user-select`. A number under a hyphenated key is px, as under a camelCase one, where in a browser
`style.setProperty('padding-top', 7)` is ignored (a length needs its unit there); a state block (`hover`,
`focusVisible`, ...) takes camelCase keys only.

solid-js types `style` as `CSSProperties | string`, and a string is CSS text, as on the web where Solid
writes it with `style.cssText`: `style="color: red; padding-top: 4px"` is the declarations of the text
(a part that is no declaration is dropped, `!important` is kept) and nothing else, so it replaces the
previous style, string or object, and `""` or `undefined` leaves no `style` attribute. What code wrote
through `element.style` stays, as it does when the object changes. 
A style typed as solid-js's `JSX.CSSProperties` (csstype's `0 | string` lengths) is assignable to
`style`: the widening covers `mask`, `border`, `outline`, `translate`, `background` and `animation`,
which take a number (written as React DOM writes it: `0` is `0`, any other number is `npx`; that is
a valid `border`, `outline`, `translate` or `background`, and for `animation` it is an invalid value,
dropped), `opacity` and `order` (a numeric string), `direction` and `cursor` (any string; one that is not a
supported keyword is ignored, so a `url()` list takes no effect). React takes camelCase keys only: a
hyphenated key in a React `style` is ignored, where React DOM, which assigns `style[name] = value`,
also takes a dashed name in a browser (with a dev warning). See [deviations](./fork/deviations.md#dom-attributes).

> [!IMPORTANT]
> **Ghia styles look like CSS but are not CSS.** A few differences trip
> everyone up on the first project:
>
> - **`div` is block, not flex.** Set `display: "flex"` before using
>   `flexDirection`, `gap`, `alignItems`, or `alignSelf`. Without it those
>   props are silently ignored.
> - **A flex child that must shrink needs `minWidth: 0`.** Same rule as CSS,
>   but easier to miss because there is no browser DevTools to inspect.
> - **`position` is `static` unless you set it**, as in CSS. `top`/`left` do
>   nothing on a static box, and a static box is not the reference for
>   `position: "absolute"` children: they resolve against the nearest
>   `relative`, `absolute` or `fixed` ancestor. Put `position: "relative"` on
>   the parent of anything you place with `top`/`right`/`bottom`/`left`.
> - **Of a shorthand and a longhand it covers, the key written later wins**, as in
>   CSS and React DOM. `{ paddingLeft: 4, padding: 8 }` pads the left by 8 and
>   `{ padding: 8, paddingLeft: 4 }` by 4. See [Shorthands](#shorthands).
> - **`boxShadow` takes the CSS string or a structured object.** See below.
> - **Tags come with Chrome's default style.** `<p>`, `<h1>`, `<ul>`, `<button>` and
>   the other [HTML tags](#html-tags) start from the user agent style of Chrome
>   (margins, sizes, `display`); a `div` and a `span` start from nothing.
> - **There is no `<text>` element.** A string is a text node in any element,
>   and `<text>` is valid only inside an `<svg>`, where it is SVG text. Consecutive
>   strings and `<span>`s are one line, as in the DOM; a `<div>` between them
>   starts a new one.
> - **`<input>` has no default inner padding.** Set `padding` on the input
>   style, or pad the parent wrapper. The input clips to its own
>   `borderRadius` automatically.

**Layout:** `display` (`"flex"` | `"grid"` | `"block"` | `"flow-root"` | `"inline-block"` | `"inline-flex"` | `"inline-grid"` | `"none"` | `"contents"` | the [table](#tables) values, `"inline-table"` among them; the `inline-*` values are [atomic inlines](#inline-block-inline-flex-inline-grid-and-inline-table)), `verticalAlign` (`"baseline"` | `"sub"` | `"super"` | `"text-top"` | `"text-bottom"` | `"middle"` | `"top"` | `"bottom"` | a length | a percentage of the line height; see [Vertical alignment](#vertical-alignment)), `flex`, `flexFlow`, `flexDirection` (`"row"` | `"row-reverse"` | `"column"` | `"column-reverse"`), `flexWrap` (`"nowrap"` | `"wrap"` | `"wrap-reverse"`), `flexGrow`, `flexShrink`, `flexBasis`, `order`, `alignItems` (`"start"` | `"center"` | `"end"` | `"stretch"` | `"baseline"`), `alignSelf`, `alignContent`, `justifyContent` (adds `"space-between"`, `"space-around"` and `"space-evenly"`), `justifyItems`, `justifySelf`, `placeItems`, `placeContent`, `placeSelf`, `gap` (one or two lengths), `rowGap`, `columnGap`. Grid: see [Grid](#grid). The shorthands are in [Shorthands](#shorthands)

**Sizing:** `width`, `height`, `minWidth`, `minHeight`, `maxWidth`, `maxHeight` — accepts pixels (number), any [length](#lengths) or `calc()` (string like `"100%"`, `"20rem"`, `"calc(100% - 2em)"`) or `"auto"`. `width`, `minWidth`, `maxWidth` and `flexBasis` also take the [intrinsic keywords](#intrinsic-widths) `min-content`, `max-content` and `fit-content`, and `flexBasis` `content`. `aspectRatio` is a number or a CSS ratio (`"16 / 9"`, `"1"`) and sizes whichever axis has no definite size

**Spacing:** `padding`, `paddingBlock`, `paddingInline`, `paddingTop/Right/Bottom/Left`, `margin`, `marginBlock`, `marginInline`, `marginTop/Right/Bottom/Left` — pixels or any [length](#lengths); `padding` and `margin` take one to four values (`"0 auto"`, see [Shorthands](#shorthands)). A percentage is of the containing block's width, and margins also take `"auto"` (which absorbs free space in flex layouts, so `marginLeft: "auto"` pushes an item to the end)

**Position:** `position` (`"static"` (default) | `"relative"` | `"absolute"` | `"fixed"` | `"sticky"`), `top`, `right`, `bottom`, `left` (pixels, any [length](#lengths) or `"auto"`), and `inset`, `insetBlock` and `insetInline` for them (`inset: 0` fills the containing block). An absolute box resolves its insets, percentage sizes and margins against the padding box of its nearest non-static ancestor (the window if there is none; a sticky ancestor counts) and keeps its static position on an `auto` axis. `"fixed"` resolves against the window, or against the nearest ancestor with `contentVisibility` other than `"visible"` (layout containment). `zIndex` (an integer) orders a positioned element, or a flex or grid item, in its stacking context; it does nothing on another static box, and a sticky element is positioned. See [Paint order and stacking contexts](#layout-like-css) and [Sticky positioning](#sticky-positioning) for `"sticky"`

**Visual:** `background`, `backgroundColor`, `backgroundImage`, `backgroundSize`, `backgroundPosition`, `backgroundRepeat`, `backgroundOrigin`, `backgroundClip`, `color`, `colorScheme`, `opacity`, `cursor`, `pointerEvents`, `appRegion` (`"drag"` | `"no-drag"`, see [Window drag regions](#window-drag-regions)), `borderRadius`, `borderTopLeftRadius`, `borderTopRightRadius`, `borderBottomLeftRadius`, `borderBottomRightRadius`, `borderWidth` (one to four values), `borderTopWidth`, `borderRightWidth`, `borderBottomWidth`, `borderLeftWidth`, `borderColor`, `borderTopColor`, `borderRightColor`, `borderBottomColor`, `borderLeftColor`, `borderStyle`, `borderTopStyle`, `borderRightStyle`, `borderBottomStyle`, `borderLeftStyle`, `border`, `borderBlock`, `borderInline`, `borderTop`, `borderRight`, `borderBottom`, `borderLeft`, `boxShadow`, `filter`, `backdropFilter`, `mask`, `maskImage`, `maskSize`, `maskPosition`, `maskRepeat`, `maskOrigin`, `maskClip`, `maskMode`, `maskComposite`, `maskBorder`, `maskBorderSource`, `maskBorderSlice`, `maskBorderWidth`, `maskBorderOutset`, `maskBorderRepeat`, `maskBorderMode`, `clipPath`, `outline`, `outlineWidth`, `outlineStyle`, `outlineColor`, `outlineOffset` (see [Outline](#outline))

**Transform:** `transform`, `translate`, `rotate`, `scale`, `transformOrigin`, `perspective`, `perspectiveOrigin`, `transformStyle` (`"flat"` | `"preserve-3d"`) and `backfaceVisibility` (`"visible"` | `"hidden"`); see [Transforms](#transforms) and [Three dimensions](#three-dimensions)

### Invalid values

A value that does not parse drops its own declaration and nothing else, as in CSS: the element keeps every other property
of the style, and nothing throws. `{ border: 0, height: "inherit", width: "wide", backgroundColor: "red" }`
paints the red background, with no `height` or `width`. Native reads the declarations in written order, so a shorthand
still drops the longhands written before it.

- A number a property does not take is read as React DOM writes it: `0` is `"0"`, a unitless property (`opacity`,
  `zIndex`, `flexGrow`, `fontWeight`, `lineHeight`, `order`, ...) is the number as text, and any other is `<n>px`.
  `border: 0` is `border: "0"`. A number that is still invalid is dropped.
- A CSS-wide keyword at the top level of a style (`initial`, `unset`, and `inherit` on a property that inherits) takes back
  what the layers under the element's own style set, as an author declaration beats the user agent style in CSS:
  `margin: 'unset'` on a `<p>` or an open `popover` has no margin, `right: 'unset'` has no `right`, `display: 'unset'` (or `'initial'`) is `inline` on any element, a `<div>` included, and `fontWeight: 'inherit'`
  on an `<h1>` is not bold. It also beats the universal style. `revert` and `revert-layer` take back the element's own earlier
  declaration of the property and leave the layers under it (the user agent style). In a state style (`hover`, `focus`, `focusVisible`, ..., and a
  rule under `:hover`, `:active`, `:focus`, `:focus-visible` or `:focus-within`) a keyword takes back the base value while
  the state applies: `hover: { width: 'unset' }` over `width: 50` is `auto` while hovered, `hover: { color: 'initial' }`
  drops the element's own colour (it follows the parent's, as `color` inherits), and `hover: { margin: 'revert' }` on a
  `<p>` has the user agent margin while hovered (a declaration after the `revert` keeps its own value, and a side longhand such as `padding-left` takes its part of a user agent shorthand). An `@container` block drops a keyword, so the value below it stays.
  `inherit` on a property that does not inherit (`margin`, `width`) is dropped, in a state style too. See
  [deviations](fork/deviations.md#layout).
- A state style (`hover`, ...) and an `@container` block are recovered the same way inside, one declaration at a time.
- A dropped declaration is silent, as in a browser. `RUST_LOG=warn` lists each one, once, by its property and value.
- A style that is not a JSON object, or is not JSON, still rejects the `setStyle`.

### Lengths

Every length-typed style field takes a number (pixels) or a CSS string: `px`,
`in`, `cm`, `mm`, `q`, `pt`, `pc`, `%`, `em`, `rem`, `vw`, `vh`, `vmin`, `vmax`, or
a `calc()` that adds and subtracts any of them and multiplies or divides by a
number. A length and a `%` mixed in one `calc()` works wherever the property has a
basis to resolve the percentage against. An invalid string is dropped like any
other [invalid value](#invalid-values). A bare number written as a string (`"12"`) is
accepted only on the sizes (`width`, `height`, `min*`, `max*`) and, like them, the
margins and insets; every other field needs a unit or a JS number.

```tsx
<div style={{ width: 'calc(100% - 2rem)', padding: '0.5em', gap: '1vw', fontSize: '1.25rem' }} />
```

The fields:

- Sizes and offsets: `width`, `height`, `minWidth`, `minHeight`, `maxWidth`,
  `maxHeight`, the margins, `top`, `right`, `bottom`, `left`, the paddings, `gap`,
  `rowGap`, `columnGap`, and `flexBasis` (which also takes `auto` and `content`)
- Lines: `borderWidth` and the four side widths (no `%`; `thin`, `medium` and
  `thick` work), `outlineWidth` and `outlineOffset` (no `%`), and the widths in
  the `border` and `outline` shorthands
- Text: `fontSize` and `lineHeight`
- Paint: `boxShadow` offsets, blur and spread (no `%`), the lengths inside
  `filter`, gradients, `backgroundPosition` and `backgroundSize`, `mask*` and the
  `clipPath` shapes
- Grid: the track sizes of `gridTemplateColumns`, `gridTemplateRows`,
  `gridAutoColumns` and `gridAutoRows`
- Tables: `borderSpacing` (one or two lengths, no `%`, nothing negative)

`borderRadius` and the corner radii are not in this list.

What a unit is relative to:

- **`em`** is the element's own computed font size. In `fontSize` itself it is the
  parent's, and so is a `%` there.
- **`rem`** is the root element's computed font size, 16px unless the root sets
  `fontSize`. The root's own `rem` is the initial size.
- **`vw`, `vh`, `vmin`, `vmax`** are the window's size, and are resolved again on
  resize.
- **`cqw`, `cqh`, `cqi`, `cqb`, `cqmin`, `cqmax`** are fractions of the content box of
  the nearest ancestor [query container](#container-queries), and follow it when it
  resizes. With no such container they are the window's size, like `vw` and `vh`.
- A `hover`, `active`, `focus`, `focusVisible`, `focusWithin` or group `fontSize`
  changes the element's own `em`, and so its `em` lengths and its children's.
- Two nested `display: contents` ancestors that set `fontSize` in `em` do not
  compound.

`lineHeight` is CSS `line-height`. A number is a unitless multiplier of the
element's font size (`1.5`), a string is a length, a percentage of the font size
or a `calc()` (`"24px"`, `"150%"`, `"1.5em"`), and `"normal"` is the font's
default leading. A multiplier inherits as a multiplier, so each child gets its own
multiple, and a length inherits as pixels.

Limits: a `calc()` that comes out negative clamps to 0 for `fontSize` and for grid
track sizes. A repeating gradient whose stop position is a `calc()` of a length and
a `%` skips the special case for a zero-length repeat ([deviations](./fork/deviations.md#layout)).

### Shorthands

A shorthand is its own style field. Of a shorthand and a longhand it covers the key
written later wins, as in CSS. The ones below take CSS's several-value syntax.

```tsx
<div style={{ display: 'flex', flex: '1 0 200px', padding: '8px 12px', margin: '0 auto', gap: '4px 8px' }} />
```

| Shorthand | Takes |
|---|---|
| `padding`, `margin`, `inset`, `borderWidth` | One to four values in CSS order: `"8px"` is all sides, `"8px 12px"` top and bottom then left and right, `"1px 2px 3px"` top, left and right, bottom, `"1px 2px 3px 4px"` top, right, bottom, left. `margin` and `inset` take `auto` too. `borderWidth` takes `thin`, `medium` and `thick` and no `%` |
| `gap` | One or two lengths: `"4px 8px"` is the gap between rows, then between columns |
| `paddingBlock`, `paddingInline`, `marginBlock`, `marginInline`, `insetBlock`, `insetInline` | One value for both ends or `"<start> <end>"`. Block is top and bottom, inline is left and right: Ghia only lays out horizontally. The start of an inline pair is the left, and the right where the element's `direction` is `rtl` |
| `borderBlock`, `borderInline` | Written like `border` (`"1px solid red"`), for top and bottom or left and right (both sides get the one value, so `direction` does not matter) |
| `flex` | A number `n` is `n 1 0%`. `none` is `0 0 auto`, `auto` is `1 1 auto`, `initial` is `0 1 auto`. Otherwise `<grow> <shrink>? \|\| <basis>`: `"2 3"`, `"2 100px"`, `"100px 2"`, and a lone basis (`"100px"`, `"50%"`, `"fit-content"`) is `1 1 <basis>`. The basis is what `flexBasis` takes: `"1 1 content"` is a basis of the content size |
| `flexFlow` | `"<direction> \|\| <wrap>"` in either order (`"column wrap"`); a part left out is `row` or `nowrap` |
| `placeItems`, `placeContent`, `placeSelf` | `"<align> <justify>"`; one value is both (`"center"`, `"center end"`). Each value is one the longhand takes, so `placeItems: "left"` is dropped as in CSS |
| `outline` | See [Outline](#outline) |

- **The later key wins.** `{ paddingLeft: 4, padding: 8 }` pads the left by 8 and
  `{ padding: 8, paddingLeft: 4 }` by 4, whatever the shorthand covers: `paddingBlock`
  and `paddingInline` between `padding` and the sides, `border` over `borderBlock`, the
  side shorthands and `borderWidth`, and so on for every shorthand in this page. The
  same holds in each state style, in the keys a `UniversalStyle` layer sets again, and
  in the `animate`, `initial`, `exit`, variant and `transition` maps of `motion`.
- **In a state style** (`hover`, `focusVisible`, ...) a shorthand replaces the base
  style's longhands it covers: `hover: { padding: 12 }` over a base `paddingLeft: 4`
  pads 12 on the left. A state's longhand only changes its own side.
- **Numbers.** A JS number is px. A bare number written inside a string reads as px
  only in `margin` and `inset` (`margin: "0 8"`), like their longhands; elsewhere
  it needs a unit, except `0`. A `calc()` is one value however many spaces it holds.
  A bad count, a bad value, or `auto` where the property takes none drops the
  declaration. A numeric `border: 1` is read as React DOM writes it, `border: "1px"`, so
  it is a 1px border with the default style (`none`) and draws nothing: write `"1px solid"`.
- **Percentages** in `padding` and `margin` are of the containing block's width on
  every side, as in CSS.
- **`flex` and the longhands.** `flexGrow`, `flexShrink` and `flexBasis` win over
  `flex`.
- **Animation.** The multi-value shorthands animate, each side, axis or corner on
  its own (see [Targets and timing](#targets-and-timing)). `flex` is not a `motion`
  target: animate `flexGrow`, `flexShrink` and `flexBasis`, which `transition: flex`
  covers.

### Intrinsic widths

`width`, `minWidth`, `maxWidth` and `flexBasis` take `min-content`, `max-content`,
`fit-content` and `fit-content(<length-percentage>)`, with the CSS Sizing
meaning. `minWidth: "fit-content"` is `min-content` and `maxWidth: "fit-content"`
is `max-content`. Text wraps at its widest unbreakable stretch for `min-content`, found by the
rules the text breaks lines by: its longest word, without the spaces that hang
after it, or one letter with `overflowWrap: 'anywhere'` or `wordBreak: 'break-all'`
(`overflowWrap: 'break-word'` does not shrink it, as in CSS), and the tab stops
and the space of the inline boxes in it count. A text in a flex item therefore
does not shrink below its longest word without `minWidth: 0`.

```tsx
<div style={{ display: 'flex' }}>
  <div style={{ width: 'fit-content', maxWidth: '50%' }}>a label that wraps</div>
</div>
```

`fit-content` is the preferred width `min(max-content, max(min-content, available width))`
(in a flex column, the container's content width less the margins of an item that stretches, whatever
margin the container itself has; an item aligned to a side is not narrowed by its own margin), and then `minWidth` and `maxWidth` apply to it, `minWidth` winning, as in CSS. A
`maxWidth` under the min-content width is therefore the width (the content overflows), and a
`maxWidth` in `%` over the max-content width does not widen the box: it hugs its content.
A child with `width: '100%'` does not count in the box's content sizes (a percentage of a
width that depends on the child is `auto` there), and gets the final width of the box
afterwards, so a `100%` child of a box that hugs its other content is as wide as they are.

A layout pre-pass measures the width keywords (and `fit-content(<limit>)` as a `flexBasis`), so each node
with one costs extra layouts of its subtree every frame, and nesting multiplies it. Use them where the content
decides the width, not on every box of a long list. The `flexBasis` keywords are read by the flex layout itself
and cost no pre-pass. A `height` keyword behaves as
`auto`, since the block axis of CSS Sizing has no intrinsic size to ask for.
The margins and the insets do not take the keywords.

`flexBasis` takes the same keywords, and `content`, and they win over `width` (and over a basis
length set next to them). They size the flex item from its content, as in Chrome:

- In a `row` or `row-reverse` container, where the main axis is the inline one, `max-content` and
  `min-content` are those content sizes, `content` is `max-content` whatever the item's `width` is (it
  still counts as the item's automatic minimum size and for sizing a container that hugs its
  items), and `fit-content` is `min(max-content, max(min-content, the container's content width less
  the item's margins))`. `minWidth` and `maxWidth` then clamp the basis as they clamp any other.
  An item with `flexShrink: 0` is therefore as wide as the container at most. In a container that is
  sized by its items, with no width to fit, `fit-content` is `max-content` (or `min-content` when the
  container is sized under that).
- A `width: "fit-content"` on a row item with no `flexBasis` of its own is that same size as the
  basis, and no limit: the item still grows and shrinks from it.
- In a `column` container the main axis is the block one, and every keyword is `content`: the height
  of the item's content at the width it gets, not its `height`. In a parent that is not a flex
  container the keywords do nothing.

```tsx
<div style={{ display: 'flex', width: 300 }}>
  {/* 300px wide at most, the text's own width below that */}
  <div style={{ flexBasis: 'fit-content', flexShrink: 0 }}>some text that can wrap</div>
</div>
```

A later `auto` or definite value in a `hover` or focus style replaces a keyword,
and `width: "auto"` in a state style replaces the base `width`, as in CSS.

### Borders

Widths, colours and corners can differ per side:

```tsx
<div style={{ borderBottomWidth: 2, borderBottomStyle: 'solid', borderBottomColor: '#89b4fa' }} />
<div style={{ borderWidth: 4, borderStyle: 'solid', borderColor: 'red blue' }} />   {/* top/bottom red, left/right blue */}
<div style={{ border: '1px solid rgba(0,0,0,.2)', borderTop: '2px dashed currentColor' }} />
```

`borderColor` and `borderStyle` take one to four values with the CSS meaning
(`"dotted dashed"` is dotted top and bottom, dashed left and right), and
`borderTopStyle`, `borderRightStyle`, `borderBottomStyle` and `borderLeftStyle`
set one side. `border` and `borderTop` / `borderRight` / `borderBottom` /
`borderLeft` take `<width> <style> <color>` in any order, and `borderBlock` and
`borderInline` the same for the top and bottom or the left and right. A missing colour is
`currentColor`, and a missing width is 3px (`medium`; `thin` is 1px and `thick`
5px). A width is any [length](#lengths) without a `%`, so `border: '0.1em solid red'`
works. `border` is applied first, then `borderBlock` and `borderInline`, then the side shorthands, then `borderStyle`,
then the longhands (`borderWidth`, `borderTopColor`, `borderTopStyle`, ...). An
invalid value, such as a style that is not in the list below, is ignored.

As in CSS, a side's style starts as `none`, and a `none` or `hidden` side has no
width: nothing is drawn and no space is taken. So a border needs a style, from
`borderStyle`, a side's `borderTopStyle` or a shorthand: `{ borderWidth: 1,
borderColor: 'red' }` and `{ border: '1px red' }` draw nothing, and `{ borderWidth:
1, borderStyle: 'solid', borderColor: 'red' }` does. The other way round, a side
with a visible style and no width is `medium` (3px). Only the sides that name a
style have a border, so `{ borderBottomWidth: 2, borderBottomStyle: 'solid' }` is a
bottom border and the other sides stay at 0. A border on one side of a box with no
content on that axis, such as a `borderTop` hairline on an empty `div`, paints its
whole width. A motion animation or a
[CSS transition](#css-transitions) of a border width shows the width a side has,
so a side with no style stays at 0.

The line styles are drawn like Chrome draws them, each side with its own:

- `solid`, and `dashed` (dashes two widths long with a gap of one, spread to
  fit the side).
- `dotted`: round dots one width across and two apart. They are laid out along
  each side and, on a rounded corner, round it.
- `double`: two lines with a gap between them, a third of the width each,
  rounded to whole device pixels with the rest as the gap. A border under three
  device pixels wide is drawn solid.
- `groove` and `ridge`: the border is split along its middle into two halves
  that are shaded in opposite tones, the outer half like `inset` and the inner
  half like `outset` for a `groove`, and the other way round for a `ridge`.
- `inset` and `outset`: the colour is darkened on two sides and lightened on the
  other two, with Blink's formula, so `outset` has the colour at the top and left
  and a darker shade at the bottom and right, and `inset` the reverse. A colour
  that is already as dark as it gets is not darkened, and black and white take
  Chrome's fixed greys. The transparency of the colour is kept.
- `none` and `hidden` take the side's width, whatever `borderWidth` says: it is
  0 and nothing is drawn. A side no declaration gives a style is `none` too, and
  so is `border: "2px red"`.

Where two sides with different styles meet at a corner, each style is drawn up
to the line that already separates their colours. The pattern of a dotted or
dashed side follows the border's width on that side.

#### Rounded corners

`borderRadius` takes a number (px) or the CSS string: one to four [lengths](#lengths)
or percentages for top-left, top-right, bottom-right and bottom-left (the `margin`
expansion), then optionally `/` and one to four vertical radii. The four corner
longhands (`borderTopLeftRadius` ...) take a number or `"<horizontal>
[<vertical>]"` and win over the shorthand when written after it.

```tsx
<div style={{ borderRadius: 8 }} />
<div style={{ borderRadius: '10px 20px 30px 40px' }} />
<div style={{ borderRadius: '50%' }} />                    {/* an ellipse on a wide box */}
<div style={{ borderRadius: '10px 20px / 5px' }} />
<div style={{ borderRadius: '50% / 10px 20px' }} />
<div style={{ borderTopLeftRadius: '50% 20px' }} />
<div style={{ borderRadius: '0.5em' }} />                   {/* em, rem, vw, vh, vmin and vmax work */}
<div style={{ borderRadius: 'calc(1em + 10%)' }} />         {/* a length and a percentage in one */}
```

A percentage is of the border box, the width for a horizontal radius and the
height for a vertical one, and is resolved when the box is laid out. A single
percentage rounds both axes by it, so `"50%"` on a 200x100 box is an ellipse;
`"50px"` is a circle. A zero in either radius makes the corner square, and radii
that add up to more than a side are scaled down together (CSS Backgrounds 3
section 5.5). Lengths are any [length](#lengths), including a `calc()` that mixes a
length and a percentage: the length part resolves against the element's font size,
the root's and the window when the style is applied, and the percentage stays per
axis. A radius that is negative whatever the units are, or invalid, in a state style
too, is dropped; one that only comes out negative
(`calc(1em - 20px)`) is zero. The radius cuts the background,
the border, the shadow, the `overflow` clip and the hit area. The `round` of
`clipPath` `inset()`, `rect()` and `xywh()` takes the same `a / b` form.

A radius in `motion` is still a number: it animates a circular radius in px, and
a style that sets a percentage or elliptical corner has no number to start from,
so that animation starts at `0`.

### Layout like CSS

- **Text nodes.** An empty text node produces no box, and neither does a
  white-space-only one that sits directly in a `div`, so `{" "}` and the empty
  placeholders Solid creates for `<Show>` and `<For>` no longer add a flex or
  grid item (and a `gap`). White space inside text is processed as in CSS, see
  [White space](#white-space).
- **`display: "none"`** builds no box for the element or its descendants, and
  leaves no gap. **`display: "contents"`** also builds no box: its children are
  spliced, recursively, into the parent's child list, so they are the parent's
  flex or grid items (and are sorted by `order` with them). The element's own box
  styles (size, padding, background, border) do not apply, its inheritable text
  style (`color`, `fontSize`, `fontFamily`, `fontWeight`, `textAlign`,
  `lineHeight`, `whiteSpace`, `tabSize`, `cursor`, `visibility`, `userSelect`) passes to the
  children, as it shows in each frame: a `motion`, a CSS transition or a keyframes
  animation of one of those on the element moves the children's text, and one of a
  property that needs a box (`opacity`, `backgroundColor`, a size) does nothing. So
  `opacity: 0` on it hides nothing, as in Chrome, since there is no box to fade and
  `opacity` does not inherit; `visibility: "hidden"` on it hides its children, which
  can show themselves again with `visibility: "visible"`. To fade a group of children,
  give them a wrapper with a box. `getElementBounds` returns `null` for it. As a root, or as a
  `<virtual-list>` row (a list lays out one measured item per row), it has no
  parent to splice into, so its children lay out in an anonymous block in its
  place. Its own listeners still hear every event that passes through it, with
  `currentTarget` set to it: a click on a child, the pointer entering or leaving
  any of its descendants (`mouseenter` and `pointerenter` fire once for the
  whole group), keys and focus inside it, and `click()` on it. It is never the
  target of a pointer event, as it has no box to hit, and it is not focusable
  (Chrome skips it too, `tabIndex` or not; its children keep their own Tab
  stops). `getBoundingClientRect()` is a zero rect and an `IntersectionObserver`
  reports it as not intersecting with a zero rect, as in Chrome. As a root or a
  `<virtual-list>` row it keeps its `role` and `aria-*` in the accessibility tree
  around its children, and `aria-hidden` hides them; spliced into a parent it has
  no element to carry a node, so they are ignored there (Chrome keeps the node).
  `inline-block`, `inline-flex`
  and `inline-grid` are [atomic inlines](#inline-block-inline-flex-inline-grid-and-inline-table);
  `inline-table` is an atomic inline whose inside is a `table` (see [Tables](#tables)).
- **`visibility: "hidden"`** keeps the layout box and every report of it
  (`getBoundingClientRect`, `onLayout`, `ResizeObserver`, `IntersectionObserver`),
  and paints nothing of its own: no background, border, shadow, outline or text.
  The value inherits, so the descendants are hidden too until one sets
  `visibility: "visible"`, which paints on its own box. A hidden element is never
  the target of the pointer (events go to what lies under it, with no hover), cannot
  be focused (Tab skips it, `focus()` is ignored and a focused element blurs when it
  hides), has no accessibility node, and is left out of `getElementsAt`.
  A `visible` descendant is all of those again, and an event on it still bubbles
  through the hidden ancestors.
- **Static position.** An unpositioned box ignores `top`/`left` and is not a
  containing block. As in CSS, an `absolute` box is clipped and scrolled only by
  the ancestors at or inside its containing block, so a static
  `overflow: "hidden"` card or scroller between them does neither, and a `fixed`
  box is clipped by the window alone and scrolls with nothing. Give the card a
  `position` to make it the containing block and clip its dropdown. A
  `position` that only a state style sets (`hover`, `active`, `focusVisible`,
  `focusWithin`, the group variants) escapes the same way while the state
  applies, and a state that sets it back to `static` puts the clip back.
  `getElementsAt`, `scrollIntoView` and `IntersectionObserver` follow the position as painted,
  which includes one an `@container` block, a transition or a motion value sets. An `opacity`,
  `filter`, `mask` or `clipPath` group composites an escaped box with the rest
  of the group, so a card with `opacity` on a clipped scroller no longer cuts
  its dropdown at the scroller's edge. Known difference: a `filter` also lets
  what it spreads of the card past that edge.
- **`<img>`** is a replaced element. A missing dimension comes from the other
  one and the image's intrinsic ratio (or `aspectRatio`), a percentage of an
  indefinite parent counts as `auto`, and with neither set it takes its
  intrinsic size. `maxWidth` keeps the proportions.
- **Paint order and stacking contexts.** A stacking context paints its own
  background, then the lifted descendants with a negative `zIndex`, then its
  in-flow content in tree order, then the other lifted descendants by
  `zIndex` (`auto` is 0) and tree order. A lifted element belongs to the nearest
  stacking context around it, whatever static boxes sit between, so a `zIndex`
  on a card's descendant can reach over the next sibling of the card. Hit
  testing follows paint order, and tab order stays in document order. Lifted
  are: a positioned element (any `position` but `static`); a flex or grid item
  with a `zIndex`, whatever its `position` (`zIndex` applies to an item without
  one, but not to any other static box, and `auto` leaves it in tree order);
  and an element composited as a whole (`opacity` below 1, `filter`,
  `backdropFilter`, `maskImage`, `clipPath`) or with a [transform](#transforms) (a `perspective` and `transformStyle: "preserve-3d"` count), which paints in the 0 layer with
  the positioned `auto` and 0 elements, in tree order, though it is not
  positioned (it takes its `zIndex` where one applies). Layout is unaffected.
  These form a context: the window root, a positioned element with a `zIndex`
  (not `auto`), `position: fixed` and `sticky`, a flex or grid item with a
  `zIndex` (not `auto`), anything composited as a whole, and an element with a transform, a `perspective` or `preserve-3d`. A `zIndex` inside
  one cannot rise above what is outside it. An `<anchored>` layer and each row
  of a `<virtual-list>` is a context of its own too, and nothing is lifted out
  of a row: a row's content never rises above the next row. The children of a
  `display: contents` element are items of the container around it, and so are
  the children of an `<anchored>` (see [Overlay menus](#overlay-menus)). The
  other custom elements (`<input>`, `<textarea>`, `<img>`, `<svg>`, `<code-block>`,
  `<diff>`, `<markdown>`, `<virtual-list>`) draw themselves and do not lay
  their children out as a flex or grid container, so a child of one is no item
  and takes no `zIndex` without a `position`.
  `getElementsAt` and the stacking contexts it models
  read the style an element was last painted with, so an `opacity`, `zIndex`,
  `visibility`, `pointerEvents`, `overflow` or `position` that comes from a
  state style, an `@container` block, a transition, a CSS animation or a motion
  value moves the element between layers there, as in a browser. An element
  that was never painted (a virtual list row outside the window) has its declared
  style. As in Chrome, an element has a stacking context, and paints as a group, for as
  long as an `opacity` animation or transition (a CSS animation or transition, `motion`,
  a motion value that is moving) is current on it, whatever `opacity` it samples:
  at the instants it is 1 it is still in the layer above its in-flow siblings, and
  at 0 it still paints (nothing shows). When the run ends it goes back to what its
  own `opacity` says.
- **`order`** stable-sorts the children of a flex or grid container. Layout and
  paint follow it; tab order stays in document order.
- **Baselines.** Text has a first baseline: that of its first line. A flex or grid
  item with `alignItems` or `alignSelf: "baseline"`, a `baseline`-aligned
  [table cell](#tables) and an [`inline-flex`, `inline-grid` or `inline-table`](#inline-block-inline-flex-inline-grid-and-inline-table)
  on its line all line up by their text, as in a browser, and a box with no text
  uses the bottom of its border box. A flex or grid container's own baseline is its
  first item's.

#### Grid

`gridTemplateColumns` and `gridTemplateRows` take a CSS track list: any
[length](#lengths) (`px`, `%`, `em`, `rem`, `vw`, `calc()`, ...), `fr` units, `auto`, `min-content`, `max-content`, `minmax()`,
`fit-content()`, `repeat(n | auto-fill | auto-fit, ...)`, `[line names]` and
`none`. `fit-content()` takes a length or a `%`, not a `calc()` that mixes the
two. `gridAutoColumns` and `gridAutoRows` take the same track sizes. A bare number `n` still means `repeat(n, minmax(0, 1fr))` (with
`gridColumnMin` / `gridRowMin` to pick the minimum). A track list that does not
parse is dropped, like any other [invalid value](#invalid-values).

```tsx
<div style={{
  display: 'grid',
  gridTemplateColumns: '[sidebar] 240px [main] repeat(auto-fill, minmax(120px, 1fr))',
  gridTemplateAreas: '"head head" "side main"',
  gridAutoRows: 'minmax(40px, auto)',
}}>
  <div style={{ gridArea: 'head' }} />
  <div style={{ gridColumn: 'sidebar / span 2', gridRow: '2' }} />
</div>
```

Also: `gridAutoColumns`, `gridAutoRows`, `gridAutoFlow` (`"row"`, `"column"`,
`"dense"`), `gridTemplateAreas` (quoted rows, `.` for an empty cell),
`gridArea`, `gridColumn`, `gridRow`, `gridColumnStart/End`, `gridRowStart/End`
(a line number, negative counted from the end, `"span n"`, a line or area name),
`justifyItems` and `justifySelf`.

#### Tables

`display` takes the CSS table values: `table`, `table-row-group`,
`table-header-group`, `table-footer-group`, `table-row`, `table-cell`,
`table-caption`, `table-column` and `table-column-group`. They are the layout of
CSS Tables 3 as Chrome draws it, on any `div` or `span`:

```tsx
<div style={{ display: 'table', borderSpacing: 4 }}>
  <div style={{ display: 'table-caption' }}>Totals</div>
  <div style={{ display: 'table-row' }}>
    <div style={{ display: 'table-cell' }}>Rent</div>
    <div style={{ display: 'table-cell', verticalAlign: 'top' }} rowSpan={2}>
      1,200
    </div>
  </div>
  <div style={{ display: 'table-row' }}>
    <div style={{ display: 'table-cell' }}>Food</div>
  </div>
</div>
```

- **`inline-table`.** `display: 'inline-table'` is a table that sits on a line of text as one unit, as an
  [atomic inline](#inline-block-inline-flex-inline-grid-and-inline-table) does: it shrinks to fit (a `width` in `%` is
  of the paragraph, and it is never narrower than its columns' least widths), wraps with the text around it and
  sits on the baseline of its first row. Where the parent lays out items it is a `table`.
- **Props.** `colSpan` and `rowSpan` on a `table-cell`, `span` on a `table-column`
  or `table-column-group`, as the DOM names them. A number or a string of digits;
  `colSpan` and `span` are at least 1 and at most 1000, a `rowSpan` of `0` reaches
  the end of its row group and the most is 65534. Anything else is `1`.
- **Styles.** `borderSpacing` is one length for both axes or two, horizontal then
  vertical (`"4px 8px"`, `2`, `"1em"`; any [length](#lengths) but a `%`, and
  nothing negative; the fraction of a length is cut off in device pixels, as Chrome does: `2.5` is 2px on a display of
  scale 1 and 2.5px on one of scale 2). `tableLayout` is `"auto"` or `"fixed"`: a fixed table takes its
  columns from its `table-column`s and the cells of its first row, and needs a
  `width`, else it is auto. `captionSide` is `"top"` or `"bottom"`. `emptyCells`
  `"hide"` leaves a cell with nothing in it, or only white space and `display:
  none`, without its background, border and shadow. `borderSpacing`, `captionSide`,
  `borderCollapse` and `emptyCells` inherit as in CSS (a table inside a cell has
  the spacing of the table around it), `tableLayout` does not. `verticalAlign` on
  a `table-cell` is `"top"`, `"middle"`, `"bottom"` or `"baseline"` (the default);
  any other value is `"baseline"` there. An invalid value is dropped. A cell on the baseline lines up by the first line
  of its text, or by the bottom of its content when it has children but no text (a box, an image, an empty block);
  a cell with nothing in it (white space only counts as nothing) is not on the baseline.
- **Layout.** The table is shrink-to-fit, or `max(width, least width of the
  columns)` with a `width`. Column widths come from the cells' content, their
  `width` (px or `%`) and the `table-column`s'; columns no cell starts in take no
  width; a spanning cell's extra width is shared out as Chrome does. Rows are as
  tall as their tallest cell, a spanning cell's extra height is shared between its
  rows, and a table with a `height` grows its body rows, not the header and footer
  groups. A `table-header-group` goes before the other row groups and a
  `table-footer-group` after them, wherever they are in the source (focus and
  selection keep the source order). `table-caption`s go above or below the grid and
  are as wide as the table. `border` and `padding` of the table wrap the grid
  alone, and the cell spacing goes around and between the cells. A table is a
  block-level box in flex and grid as it is in CSS.
- **Painting.** The table's background, border, `boxShadow` and `outline` surround
  its grid, not its captions, and `getBoundingClientRect` of the table includes
  them (Chrome draws and measures it the same). `opacity`, `filter`, `mask` and
  `clipPath` apply to the whole box.
- **Anonymous cells.** Consecutive children of a table, a row group or a row that
  are not table parts (a block, a `span`, text that is not white space only) are
  wrapped in one anonymous cell, as in CSS 2.1 section 17.2.1, so they stack in one
  cell. The cell has no element, no style and no id: it inherits the text style,
  and an event on its content bubbles to the row or table. Cells directly in a
  table or a row group form an implicit row. White space between parts makes
  nothing, and neither does a `position: absolute` or `fixed` child, which the
  table places by its insets. Children of a `table-column` are not built, and a
  `table-column-group` builds only its `table-column` children.
- **Anonymous tables.** A row, row group, cell, caption, column or column group whose
  parent is not a table (a plain `div`, a `table-cell`) gets an anonymous table around
  it, one for each run of consecutive ones, as in CSS 2.1 section 17.2.1: bare cells
  form a row, the table shrinks to its content, and white space between the parts
  makes nothing. Text or a block ends the run. The table has no element or style of its
  own and inherits `borderSpacing` and `borderCollapse` from its parent. In a `flex` or
  `grid` container, or with `position: absolute` or `fixed`, a part is a plain item and
  is not wrapped.
- **Collapsed borders.** With `borderCollapse: "collapse"` (inherited) the borders of
  the table, its cells, rows, row groups, columns and column groups share the edges of
  the grid, and each edge has one: `hidden` removes it, otherwise the wider wins, then
  the more elaborate style (`double`, `solid`, `dashed`, `dotted`, `ridge`, `outset`,
  `groove`, `inset`; `none` loses to any), then the closer box (cell, row, row group,
  column, column group, table), then the one on the left or above (CSS 2.1 section
  17.6.2.1; the one on the right in a `direction: rtl` table, where the first column is
  the rightmost). A border is centred on its grid line: each cell and the table get half of
  the widest border along each side as their border width, exactly (a 3px border leaves
  1.5px on each side, as in Chrome), so the table's border box holds the outer half of
  its outer borders, and `borderSpacing`, the table's `padding` and `borderRadius`, and
  `emptyCells` do nothing. Cells, rows, groups and the table paint none of their own
  borders; the table paints each edge once, after its cells, so a border covers their
  backgrounds, in the border's colour and style, and where borders cross the strongest
  covers the others and the others run under it. Rows, groups and columns paint no
  border at all when the borders are separate. A part's border is the one it is painted with, so a
  transition, a CSS animation, `motion` or a state style on the border of a cell, row, group or column
  moves its neighbours' share of the edge every frame. The parts are built after the table. Which
  border wins an edge and how wide it is are settled when the table is built, and the colour of an
  edge is the one its owner is painted with in the frame, so a `border-color` transition on a part
  is drawn in step, builds nothing else (the table's siblings are replayed) and is a patched tick
  with the table as its unit. A table that finds a part painted with another width or style than it
  shared the edges by is built again before the frame is presented.
- **Copying.** A selection across cells copies as `getSelection().toString()` does in Chrome:
  a tab between the cells of a row and a line break between rows and between the blocks of
  one cell (the cells of an anonymous table and the anonymous cells included).
- **Parts are elements.** Cells, rows, groups and captions take events, `hover`
  and `active` styles, focus (`tabIndex`), `overflow`, `zIndex`, transitions and
  motion, `ResizeObserver`, `getBoundingClientRect`, selection and search like any
  box. A row or group paints its own background below its cells'.

Differences from Chrome:

- A column no cell starts in joins the one before it in the layout, and the collapsed borders
  predict that: a table with `tableLayout: "fixed"` and a `width` keeps them, so one whose
  `width` is a percentage of a parent with no width draws no collapsed borders.
- A table that is a flex item narrower than its least width reports that least width but is
  positioned for the width it asked for; the maximum width of a table with columns that add up
  to 100% next to columns without a percentage is what the columns ask for, where Chrome
  makes it unbounded.
- An absolutely positioned child of a table is placed by its insets: `margin: auto` does
  not centre it.
- The widths of the columns are shared out in floats, where Chrome counts in 1/64 of a pixel (a percentage is cut
  to it, a share is not), so they can differ in the second decimal; the heights of rows and row groups are shared
  in 1/64 as Chrome does. The painted box is snapped to the device pixel.
- `mask` and `clipPath` reference the whole box, with the captions.
- An element that paints nothing (`visibility: hidden`) counts as content in a cell for
  `emptyCells`.
- Copying a selection across cells puts a tab between the cells of a row and a line break
  between rows, as Chrome does, but after a cell that ends in a block (a `div` of its own,
  not text) Chrome drops the tab and this does not.
- The table styles are not animatable by `motion` or a keyframe, which take no discrete property.
  `borderSpacing`, `borderCollapse`, `captionSide` and `emptyCells` that an element leaves unset start
  from the value it inherits, in a CSS transition as in Chrome.
- A `table-*` display on a custom element (`<img>`, `<input>`, `<svg>`, ...) lays out as a
  block with no table role.

#### Direction

`direction: 'rtl'` (inherited, `'ltr'` by default) makes the inline axis run right to left, as in CSS.
Everything that lays out along it mirrors: the main axis of a `row` flex container (and what
`justifyContent`, `alignItems` and `marginLeft: 'auto'` do on it), the columns of a grid and where an item
sits in its area, the columns of a table (the first column is the rightmost, a cell that spans columns is where
they are, the border of a `collapse` table that is on the end of a cell is its left one), a block narrower than
its parent, which sits at the right edge, a `position: absolute` box with no `left` or `right`, and the side a
vertical scrollbar takes. Physical properties do not swap: `paddingLeft`, `borderRight`, `left` stay where they
say. The logical ones follow the direction: the start of `marginInline`, `paddingInline` and `insetInline` is the
right in an rtl element (the left in one that goes back to `ltr`), also for a `<span>`, which takes the
direction of its paragraph's container.

```tsx
<div style={{ direction: 'rtl', width: 300 }}>
  <div style={{ display: 'flex' }}>
    <div style={{ width: 50 }}>first, at the right edge</div>
    <div style={{ width: 60 }}>second, to its left</div>
  </div>
  <div style={{ textAlign: 'start' }}>starts at the right</div>
</div>
```

`textAlign`'s `start` (the default) and `end` are the right and the left of the element's own `direction`, and a
child that declares another `direction` gets its own side, as it does in CSS. A row wider than its box starts at the start
edge of the box's direction whatever its `textAlign` (the left edge in `ltr`, the right edge in `rtl`), as
CSS Text 3 §7.1 says. Positions and hit tests of text,
which the selection, the highlights and the bounds of a `<span>` are made of, follow `textAlign`
(`'center'` and `'right'` included).

Differences from Chrome:

- The writing direction of a paragraph is the one CoreText finds in its text (the first strong character), not
  the `direction` of the element, so a Latin sentence in an rtl block puts its punctuation as it does in an ltr
  one, and the order of mixed-direction text is CoreText's. Wrapping and hit tests inside a right-to-left run are
  approximate.
- `direction` is not animatable.

### Transforms

`transform` moves, scales, rotates and skews an element and everything in it, around `transformOrigin`, without touching
layout: the box keeps its place in the flow and its neighbours do not move. It is the cheap way to animate a position or a
size, since a moving transform lays nothing out.

```tsx
<div style={{ transform: 'translate(8px, -4px) rotate(15deg) scale(1.1)', transformOrigin: 'top left' }} />
<div style={{ translate: '50% 0', rotate: '45deg', scale: 1.5 }} />
```

- **`transform`** is `none` or a list of `translate()`, `translateX()`, `translateY()`, `scale()`, `scaleX()`, `scaleY()`,
  `rotate()`, `skew()`, `skewX()`, `skewY()` and `matrix()`, and the 3D functions `translate3d()`, `translateZ()`,
  `scale3d()`, `scaleZ()`, `rotateX()`, `rotateY()`, `rotate3d()`, `perspective()` and `matrix3d()` (`rotateZ()` is `rotate()`).
  Translations take any [length](#lengths), and a `%` is of the
  element's own border box (not along z). Angles are `deg`, `rad`, `grad` or `turn`, or a bare `0`, and `calc()` sums angles and scales
  them by numbers (`rotate(calc(45deg + 0.125turn))`, `skewX(calc(1turn / 4))`). A string that does not parse is
  ignored as a whole, as in CSS.
- **`var()`** works in `transform`, `translate`, `rotate`, `scale`, `transformOrigin`, `perspective` and `perspectiveOrigin`, from the custom properties the
  element computes to, its own included, with a fallback (`var(--gap, 8px)`). A `--p` set from JS on an ancestor moves
  the box like the literal value does, which makes `translateX(calc(-100% * var(--p)))` a carousel track. A `var()` that
  cannot be resolved (a missing name with no fallback, a cycle) makes the property `none`, as in CSS, and not "ignored". A
  custom property whose value holds `var()` is computed where it is declared. Every other property takes `var()` too
  (see [`style()` and custom properties](#style-and-custom-properties)).
- **`translate`, `rotate` and `scale`** are the individual properties. `translate` takes one or two lengths or percentages and
  a length along z. `rotate` takes an angle, a number of degrees, or an axis (`x`, `y`, `z` or three numbers) and an angle
  (`rotate: 'y 30deg'`). `scale` takes one to three numbers or percentages. Around the origin they apply in the order
  `translate`, `rotate`, `scale`, then `transform`.
- **`transformOrigin`** is one or two of `left`, `center`, `right`, `top`, `bottom`, lengths and percentages, `50% 50%` by default,
  and a length along z (`'50% 50% 40px'`).
- **A transform, a `perspective` other than `none` or `transformStyle: 'preserve-3d'` makes the element a stacking context and the
  containing block of its `absolute` and `fixed` descendants**, as in CSS, even when a transform's value is the identity
  (`translateZ(0)`). `none` and an invalid value do neither. `backfaceVisibility` makes neither.
- **What the transform moves.** Painting, hit testing, `getBoundingClientRect()` (the smallest box that holds the four
  corners of the border box after the transforms around the element and its own, in perspective too), `getElementsAt`, `scrollIntoView` and
  `IntersectionObserver`. `scrollIntoView` maps the box through every scroller around the element, in each one's own space
  (a turn between two scrollers enlarges it, as in Chrome), and a selection drag's autoscroll, a virtual list's row and Tab into
  skipped content use the drawn box. Text selection works through a transform: a press, a drag, a double and a triple click
  select what the same gesture selects in the text's own space. A scroller scrolls as far as the transformed boxes inside it
  reach, and the `scrollWidth` and `scrollHeight` of that scroller follow the transform while it animates. `offsetX` and `offsetY` of a
  pointer event are in the target's own, untransformed space (in the plane of a box seen in perspective, too). `offsetWidth`, `clientWidth`, `scrollWidth`, `ResizeObserver` and
  `onLayout` still report the layout box.
- **A `<span>` takes no transform while it is an inline box.** CSS does not transform a non-atomic inline box, and neither does
  Ghia; the same span with `display: inline-block` (an atomic inline) does. A `motion.span` drops the Motion keys whatever its
  `display` (see [Animate an inline span](#animate-an-inline-span)).
- **Text** is rasterized through the transform, so scaled, rotated and skewed text is as sharp as Chrome's, and
  `scale(2)` text is the text at twice the size. A translation moves a box from where layout snaps it by exactly the
  translation, as Chrome does: by a whole number of device pixels the box and its text are as sharp as the same content placed
  there, and by a fraction the box's edges are antialiased and its text is on a subpixel position (`x: 559.6` is 0.6 of a pixel
  past the snapped place of the box, not 0 or 1; `will-change: transform` and `translateZ(0)` change nothing). While a transform animates, its text is rasterized at a nearby scale and drawn through the matrix (a few rasters per
  animation, not one per tick), and rasterized through the transform again once the animation ends.
- **Filters follow the transform.** `backdropFilter` is cut to the transformed, rounded outline of the box, and `blur()` in
  `filter` and `backdropFilter` blurs by the transform, as Chrome filters in the element's own space and transforms the
  result: `blur(4px)` under `scale(2)` blurs by 8px.
- **A popup follows its trigger.** A deferred `<anchored>` (the default) is drawn in the window, not turned or scaled with the
  transforms around its trigger, and is placed against the trigger's transformed bounding box in the window, as floating-ui
  does with `getBoundingClientRect`. An explicit `position={{ x, y }}` is in window coordinates. `deferred={false}` stays in
  the tree: it is drawn inside the transform and flips against the window in its space.
- **A popup is as wide as it would be in `body`.** A deferred `<anchored>` is sized like a box whose containing block is
  the window: `fit-content` of the window's width, so a tooltip chip in a 60px trigger is as wide as its text (up to the
  window) and not shrunk to its longest word. `deferred={false}` is an absolute box in the tree and is sized in the box
  of its trigger when that is positioned, as in Chrome.
- **State styles** (`hover`, `focus`, ...) take every property of this section, `transformStyle` and `backfaceVisibility` included.
- **Animating.** `transform`, `translate`, `rotate`, `scale`, `transformOrigin`, `perspective` and `perspectiveOrigin` take
  `transition` and `defineKeyframes` like any other (`transformStyle` and `backfaceVisibility` are not animatable). Two
  `transform` lists with the same functions in the same order blend function by function (`rotate(0)` to `rotate(270deg)` turns
  three quarters, not a quarter back), the shorter list padded with identity functions, and `none` blends as the identity of
  the other list. Chrome pairs the functions that share a primitive: `translate()`, `translateX()` and `translateZ()` blend as
  translations (so do the `scale` forms), `rotate()`, `rotateX()` and `rotate3d()` as rotations (angles on a common axis, a
  quaternion between two axes), and `perspective()` blends as the reciprocal of its distance. From the first pair
  that does not match, the rest of both lists blends as two matrices, decomposed in 3D (translation, scale, skew, perspective
  and a quaternion) when either holds a 3D function, as in Chrome. A pair of matrices that cannot be decomposed (one that
  flattens space, as `matrix(0, 0, 0, 0, 0, 0)` does) steps the whole list at the halfway point. `perspective` is a length and
  `none` flips against one; `transformOrigin` blends its depth with its two positions. A tick of any of this is a patched
  frame. [Motion's keys](#move-scale-and-turn) are the way to animate from `animate`, springs and motion values. A transition or
  an animation of a transform that reads `var()` compares the computed values: changing `--p` under `transition: transform 1s`
  runs from where the box was, and a keyframe's `var()` is read against the element each frame.

#### Three dimensions

A box turns in depth when the viewer is in front of it. `perspective` goes on the parent, since it sets how far the viewer
is from the plane of the element it is on and shows its children through it. A card that flips:

```tsx
<div style={{ perspective: 600, perspectiveOrigin: '50% 50%' }}>
  <div style={{ transformStyle: 'preserve-3d', transform: 'rotateY(180deg)', transition: 'transform 600ms' }}>
    <div style={{ backfaceVisibility: 'hidden' }}>front</div>
    <div style={{ backfaceVisibility: 'hidden', transform: 'rotateY(180deg)' }}>back</div>
  </div>
</div>
```

- **`perspective`** is `none` or a length from 0 up (a number is px), **`perspectiveOrigin`**
  is where the viewer looks at the box, `50% 50%` by default. Neither is inherited: they reach the children, and the
  grandchildren only through `transformStyle: 'preserve-3d'`. Put the perspective on the element itself with the
  `perspective()` function at the start of its `transform`. Without a perspective, `rotateX()` and `rotateY()` squash the
  box and `translateZ()` moves nothing.
- **`transformStyle: 'preserve-3d'`** makes the children planes of the same 3D rendering context as the element, so a
  child's depth adds to its parent's turn. The default, `'flat'`, flattens the children onto the element's plane before the
  element is turned. The used value is `flat` whatever is declared when the element has a grouping property: `opacity`
  below 1 (or a current animation of it), `filter`, `backdropFilter`, `clipPath`, a mask, or `overflow` other than
  `visible` on either axis. This is the list Chrome uses, minus `isolation`, `mix-blend-mode` and `will-change`, which Ghia
  does not have. A declared `preserve-3d` is still a stacking context and a containing block when a grouping property
  overrides it.
- **`backfaceVisibility: 'hidden'`** draws nothing of the element and what is in it, and hits nothing, while its back
  faces the viewer. Which way it faces is decided by Chrome's test on the transforms accumulated in its 3D context: a
  card of two hidden faces shows one at a time, and a flat card whose faces turn with it shows its front, mirrored, at 180deg.
  A card that a `motion` tween turns hides the face that turns away on every tick.
- **Measuring and aiming.** `getBoundingClientRect()` is the box that holds the four projected corners, and a corner that
  would be behind the viewer is cut where the plane reaches it. `getElementsAt`, pointer events, `offsetX` and `offsetY` map the
  pointer back through the projection into the box's own plane; a point at or behind the horizon hits nothing, and a back that
  `backfaceVisibility` hides is not hit. A scroller scrolls as far as the projected boxes inside it reach.
- **Motion's depth keys** (`z`, `translateZ`, `scaleZ`, `rotateX`, `rotateY`, `transformPerspective`, `originZ`) are in
  [Move, scale and turn](#move-scale-and-turn).

Differences from Chrome:

Differences from Chrome:

- The planes of a 3D rendering context paint in paint order, not sorted by depth, and two planes that cross are not cut along
  the line where they meet. A card that turns past another one in the same context can show the wrong one in front.
- A scroller's extent counts a `preserve-3d` chain level by level, each level through its own parent's perspective.
- A clip around a `preserve-3d` context that is itself turned (an `overflow: hidden` ancestor under a rotation) cuts the planes in
  the context to its bounding box in the window, with its rounded corners dropped.
- A corner whose projection divisor is below 0.001 (a hair from the viewer's plane) is cut there, so the bounding box of a box
  that nearly touches the viewer differs from Chrome's.
- Edges at a grazing angle under perspective are antialiased by their average pixel footprint and look slightly jagged. Text
  under a perspective is resampled from a raster at a nearby scale, so it is softer than Chrome's. A curve of a path under
  perspective is mapped through its control points, so it is not exact.
- `isolation`, `mix-blend-mode` and `will-change` do not exist, so they cannot force a flat context. The wgpu and DirectX shaders
  still read the 2D matrix (macOS only).
- A rotated child that has its own `overflow: hidden` inside a rotated, clipping ancestor is cut to the ancestor's bounding box,
  with its rounded corners dropped, where Chrome cuts to the rotated shape. A pointer aimed at such a clip is loose in the same way.
- `layout="size"` still does not scale a box (see [Layout animations](#layout-animations)).
- A `--p` that JS writes each frame is a paint-only frame that builds the elements reading it, not a patched tick; a
  transition or an animation of the same transform patches every tick. Motion's string keys do not substitute `var()`.
- A scroller whose range a patched tick changes declines the patch when its offset would clamp or a scrollbar's thumb would
  move, and a scroller inside an `inline-block` is not updated by a patch ([deviations](./fork/deviations.md#paint-and-transforms)).

### Cursors

`cursor` takes the CSS keyword. An unlisted keyword is ignored, like any other
invalid style value.

| Group | Keywords |
|---|---|
| Pointing | `default`, `auto`, `pointer`, `context-menu`, `not-allowed`, `no-drop` |
| Text | `text`, `vertical-text`, `crosshair` |
| Dragging | `grab`, `grabbing`, `move`, `all-scroll`, `alias`, `copy` |
| Hidden | `none` |
| Resizing | `col-resize`, `row-resize`, `ew-resize`, `ns-resize`, `nwse-resize`, `nesw-resize`, `n-resize`, `e-resize`, `s-resize`, `w-resize`, `ne-resize`, `nw-resize`, `se-resize`, `sw-resize` |

```tsx
<div style={{ cursor: 'grab', active: { cursor: 'grabbing' } }} />
<div style={{ cursor: 'col-resize' }} />
<div style={{ cursor: 'none' }} />
```

`cursor: 'none'` hides the cursor while it is over the element, as in CSS. It is
implemented on macOS. The Windows backend hides it too but has not been
tested; on Linux (X11 and Wayland) the default cursor stays visible. On macOS the
hide belongs to its window: it ends when the pointer leaves the window, the
window stops being the key window or it closes, and it never hides the cursor
over another window.

### Colors

Every color-bearing style field accepts the same string grammar. Ghia native
uses `csscolorparser` 0.8.3 and accepts:

- named colors and `transparent`;
- 3/4/6/8-digit hex, with or without `#`;
- `rgb()` / `rgba()`, `hsl()` / `hsla()`, `hwb()` / `hwba()`, and
  `hsv()` / `hsva()`;
- `lab()`, `lch()`, `oklab()`, and `oklch()`;
- `none` components and the parser's limited relative-color `from` / `calc()`
  forms.

Standard comma and modern space/slash alpha forms work. Values are converted
to hard-clipped sRGB before GPUI paints them. Invalid strings are ignored for
that property; they do not reject the full style object. The relative-colour and wide-gamut limits are in
[deviations](./fork/deviations.md#paint-and-transforms).

### Gradients and background layers

`backgroundImage` takes a comma list of CSS gradients and [`url()`
images](#image-backgrounds), the first on top: `linear-gradient()`,
`radial-gradient()`, `conic-gradient()` and their `repeating-` forms, with any
number of stops, colour hints, `in srgb` / `in oklab`, and `none`. Colours are
any [colour form](#colors), including `currentColor`. `backgroundSize`, `backgroundPosition`, `backgroundRepeat`
(including `space` and `round`), `backgroundOrigin` and `backgroundClip` are comma
lists that repeat to cover the layers, as in CSS. `background` is the shorthand:
layers, `position / size`, repeat, origin and clip boxes, and a final colour.

```tsx
<div
  style={{
    backgroundColor: '#0d1117',
    backgroundImage:
      'radial-gradient(circle at 20% 20%, #ffffff33, transparent 40%), linear-gradient(to right in oklab, #7c3aed, #06b6d4)',
    backgroundSize: '100% 100%, 24px 24px',
    backgroundRepeat: 'no-repeat, repeat',
    borderRadius: 12,
  }}
/>

<div style={{ background: 'repeating-linear-gradient(45deg, #0001 0 8px, transparent 8px 16px) #fff' }} />
```

A longhand written after the shorthand wins over it. `image-set()` layers are skipped, an interpolation space other than `srgb` and
`oklab` skips the layer, `backgroundOrigin` and `backgroundClip` move the layers only (the background colour
fills the border box, or the glyphs under `text`), and `backgroundAttachment` is ignored in the shorthand, so a layer scrolls with its box (the canvas of the document with the document):
[deviations](./fork/deviations.md#paint-and-transforms).

#### Image backgrounds

`url()` is a layer like a gradient: in `backgroundImage` or anywhere in a
`background` layer, mixed with gradients, with the same `position / size`, repeat,
origin and clip. The address can be bare, `"double"` or `'single'` quoted (a
quoted one can hold `)`, `,` and spaces, and `\"` escapes), with space inside the
parentheses. A bare `url(a.png)` layer takes the CSS initial values.

```tsx
<div style={{ backgroundImage: 'url(/assets/dots.png)', backgroundSize: '16px', backgroundRepeat: 'round' }} />
<div style={{ background: 'url("hero.jpg") center / cover no-repeat, linear-gradient(#0008, #0000)' }} />
<div style={{ backgroundImage: `url(${URL.createObjectURL(blob)})` }} />
```

The address is read as an [`<img>` `src`](#img) is, and loads the same formats: a
path (relative ones to the process's working directory, there is no document base
URL), a `file://` URL, `data:`, `http:` / `https:`, and `blob:` (see below). The
image's own size is its natural size in CSS px (an SVG's `width` and `height`),
which `auto`, `cover`, `contain` and `round` work from. An animated image draws its
first frame.

A layer paints nothing until its image has loaded, and nothing if it cannot (a
missing file, a failed request, bad data; the reason is logged once as a warning),
while the other layers and the colour paint. A `data:` address is decoded when the
element is built, so it paints in the first frame; a path, `file:` and `http:`
image paints from the frame after its load ends. The address is the identity: a
new one loads the new image, and an element built again with the same one shares
it. An address in a state style (`hover`) is read when that state first applies.
At most 128 images are kept; the ones not asked for longest are dropped and loaded
again if a layer wants them. A layer draws at most 4096 tiles, so a tiny image
repeated over a huge box stops early.

`blob:` URLs only exist in the JS process, so `URL.createObjectURL(...)` is
fetched there once per URL, wherever a style, its state styles included, names
it, and the bytes are handed to native. A revoked URL paints nothing. This needs a
renderer that has `setStyleImage`: the native one and the test renderer do.

Limits: `image-set()` is not drawn and an inline `<span>` box paints
`backgroundColor` only ([deviations](./fork/deviations.md#paint-and-transforms)). A `url()` in `mask` and `maskImage` loads the same way
(see `maskImage`, below).

#### Gradient text

`backgroundClip: 'text'` (or `text` in the `background` shorthand) paints a layer
(an `url()` image too) only through the glyphs of the element and its descendants,
nested inline spans included. The gradient is laid out on the element's box, as in CSS, so it spans
the whole block even when the text is shorter. The background colour follows the
last layer's clip, so with `text` there it is confined to the glyphs too. Set
`color: 'transparent'` to hide the text's own fill.

```tsx
<div
  style={{
    backgroundImage: 'linear-gradient(to right, #f43f5e, #6366f1)',
    backgroundClip: 'text',
    color: 'transparent',
  }}
>
  <div style={{ fontSize: 48, fontWeight: 800 }}>Gradient text</div>
</div>
```

A box with no text paints nothing for a `text`-clipped layer. A `background`
given as the object-form gradient is not clipped.

#### The object form

`background` also accepts GPUI's native **two-stop linear gradient** object.
Angles follow CSS: `0` points up and values increase clockwise. Stop positions
use `0` to `1`.

```tsx
<div
  style={{
    background: {
      type: 'linear-gradient',
      angle: 90,
      stops: [
        { color: '#7c3aed', position: 0 },
        { color: '#06b6d4', position: 1 },
      ],
      colorSpace: 'oklab',
    },
    borderRadius: 12,
  }}
/>
```

`colorSpace` is optional and defaults to `"srgb"`. GPUI also supports
`"oklab"`. For radial, conic, repeating and many-stop gradients use
`backgroundImage`.

`hsv()`, `hsva()`, and `hwba()` are parser extensions rather than CSS Color 4
standard functions. Platform/dynamic colors and numeric color integers are not
accepted.

Every colour prop (`color`, `backgroundColor`, gradient stops, `borderColor`,
`outlineColor`, `boxShadow` colours, `scrollbarColor`, `selectionColor`, the
tint of an `<svg>`) also takes the CSS forms that depend on context. They nest
freely:

| Form | Meaning |
|---|---|
| `currentColor` | The element's computed `color`, inherited like in CSS. The default `color` is black under a light `colorScheme` and white under a dark one (CSS `CanvasText`). |
| `light-dark(a, b)` | `a` under a light `colorScheme`, `b` under a dark one. |
| `color-mix(in oklab, a 30%, b)` | Mixes in `srgb`, `srgb-linear`, `display-p3`, `a98-rgb`, `prophoto-rgb`, `rec2020`, `xyz`, `xyz-d50`, `xyz-d65`, `lab`, `lch`, `oklab`, `oklch`, `hsl` or `hwb`. Polar spaces take `shorter` (default), `longer`, `increasing` or `decreasing` `hue`. |
| `color(display-p3 1 0 0)` | The same RGB and XYZ spaces, converted to sRGB and clipped to its gamut. |

`colorScheme` is inherited and takes the CSS values: `"normal"` (light, the
default), `"light"`, `"dark"`, `"light dark"` (follows the window appearance, see
[`getAppearance()`](#appearance) and updates when it changes) and `"only light"` /
`"only dark"`. It picks the side of `light-dark()`, and it sets the default text
colour like CSS `CanvasText`: black under a light scheme and white under a dark
one, until an element declares a `color`. A window with no `colorScheme` is
light, so its default text stays black even when the system is dark.

```tsx
<div
  style={{
    colorScheme: 'light dark',
    color: 'light-dark(#1f2328, #e6edf3)',
    borderWidth: 1,
    borderStyle: 'solid',
    borderColor: 'color-mix(in srgb, currentColor 20%, transparent)',
    backgroundColor: 'light-dark(#fff, #0d1117)',
  }}
/>
```

A `hover` or `active` style that sets `color` changes `currentColor` for that
element's own colours, but not for its descendants: they are built before the
pointer state is known.

Theme values can use the same modern grammar:

```tsx
const theme = {
  surface: 'oklch(18% 0.02 260)',
  accent: 'oklch(67.3% 0.182 276.935)',
  text: 'oklch(96% 0 0)',
}

<div style={{ backgroundColor: theme.surface, borderColor: theme.accent }}>
  <div style={{ color: theme.text }}>Hello Ghia!</div>
</div>
```

Limited relative-color forms can derive a new color from a base value:

```tsx
<div
  style={{
    backgroundColor: '#bad455',
    borderColor: 'oklch(from #bad455 calc(l - 0.15) calc(c * 0.7) h)',
  }}
/>
```

`boxShadow` accepts the CSS string, one structured shadow, or an array of them,
painted in the order given. The string is parsed into the same layers:
lengths are any [length](#lengths) without a `%` (or a bare `0`), `inset` and the colour may lead or trail the
lengths, the colour can be any [colour form](#colors) and defaults to
`currentColor`, and `none` paints nothing. An invalid string paints no shadow.

```tsx
<div style={{ boxShadow: '0 1px 2px rgba(0,0,0,.2), inset 0 0 0 1px red' }} />
```

The structured form's fields are `offsetX`, `offsetY`, `blurRadius`, `spreadRadius`,
`color`, and `inset`. As in CSS, a shadow that is not `inset` is only painted outside
the border box, so a translucent `backgroundColor` shows the page behind the element
and not the shadow, and an `inset` shadow is only painted inside the padding box,
never over the border:

```tsx
<div
  style={{
    boxShadow: {
      offsetX: 0,
      offsetY: 4,
      blurRadius: 12,
      spreadRadius: 0,
      color: '#00000033',
    },
  }}
/>

<div
  style={{
    boxShadow: [
      { offsetX: 0, offsetY: 1, blurRadius: 2, spreadRadius: 0, color: '#0000004d' },
      { offsetX: 0, offsetY: 0, blurRadius: 0, spreadRadius: 1, color: '#ffffff1a', inset: true },
    ],
  }}
/>
```

`filter`, `backdropFilter`, `mask`, `clipPath` and an `opacity` below 1 on an element
with more than one painted part are drawn as an offscreen group, which only the
macOS (Metal) renderer has. On Windows and Linux the subtree paints flat and only
`opacity` applies.

`filter` and `backdropFilter` take the CSS function list: `blur()`, `brightness()`,
`contrast()`, `grayscale()`, `hue-rotate()`, `invert()`, `opacity()`, `saturate()`,
`sepia()` and `drop-shadow()`, applied in order, or `none`. Amounts are numbers or
percentages, lengths are any [length](#lengths) without a `%` (or a bare `0`), and angles are `deg`, `rad`, `turn`
or `grad`. A `drop-shadow()` colour can be any [colour form](#colors) and defaults
to `currentColor`. An invalid string is ignored, as in CSS, and `url()` references
are not supported. `filter` applies to the element and everything in it, and
`backdropFilter` to what is painted behind it, so give the element a translucent
background for the effect to show. `opacity` also composites the element as a
group, so overlapping children of a half-transparent parent do not show through
each other.

An `opacity` of `0` paints nothing, in the frame that builds it and in one that replays
it, and costs a hover frame nothing while it does not change: a design system that keeps
an `opacity: 0` copy of each label to hold its width pays for layout and not for paint. The
element is still laid out and has its box, `getBoundingClientRect()` reads it, it is hit
tested, its listeners and cursor run, and its text is selectable and found by find, as in
Chrome. A visible element inside it stays hidden, and an element after it shows as usual.

```tsx
<div style={{ filter: 'blur(4px) brightness(1.2)' }} />
<div style={{ backdropFilter: 'blur(12px)', backgroundColor: 'rgba(255,255,255,0.4)' }} />
<div style={{ filter: 'drop-shadow(2px 4px 6px rgba(0,0,0,.4))' }} />
```

`maskImage` multiplies the element and everything in it by a comma list of
layers, first on top: gradients (the same forms as `backgroundImage`) and `url()`
images. With the default `maskMode` a layer's alpha is what counts, so `transparent`
hides and any opaque colour shows. `maskSize`, `maskPosition`,
`maskRepeat`, `maskOrigin` and `maskClip` are comma lists that repeat to cover the
layers, and `mask` is the shorthand (layers, `position / size`, repeat, origin
and clip boxes, a mode and a composite keyword). A longhand written after it wins over it.
A number `mask` is px, as for the other lengths, so `mask: 0` is `mask-position: 0`: a mask
with no image, which is no mask, as in Chrome. (A number is also what a `JSX.CSSProperties` style may hold on
other properties: see [Supported Styles](#supported-styles).)
`maskOrigin` and `maskClip` start at
`border-box`, not at the `padding-box` a background starts from. A layer that does
not cover an area leaves it hidden, so a non-repeating mask hides what it does not
reach. A mask composites the element as a group, like `opacity` and `filter`.

```tsx
// Fade the top and bottom edge of a scroller.
<div style={{ overflow: 'scroll', maskImage: 'linear-gradient(to bottom, transparent, black 20px, black 80%, transparent)' }} />
<div style={{ mask: 'radial-gradient(circle, black 60%, transparent 61%) center / 24px 24px' }} />
<div style={{ mask: 'url(/assets/blob.svg) center / contain no-repeat' }} />
```

A `url()` mask layer is written and loaded like a [`url()` background](#image-backgrounds):
the same quoting, the same sources (a path, `file://`, `data:`, `http(s):` and
`blob:`), and the same natural size, tiling and caching. Until its image has loaded
a layer is transparent, and it stays transparent if the load fails (a missing file,
bad data), as in CSS. So an element masked by an image that is not there is hidden
whole, not drawn unmasked; with several layers the missing one combines like any
other empty layer. A `data:` image is ready in the first frame, so a mask does not
flash.

`maskMode` is a comma list of `alpha`, `luminance` and `match-source` (the
default), one entry per layer. `alpha` reads a layer's alpha channel, `luminance`
its luminance scaled by its alpha, so black hides and white shows. `match-source`
is `alpha` for a gradient and an image alike.

`maskComposite` is a comma list of `add` (the default), `subtract`, `intersect` and
`exclude`, one entry per layer: how that layer combines with all the layers below
it. `add` lays it over them, `subtract` keeps it only where they are not,
`intersect` only where they are, and `exclude` where exactly one of the two is. The
bottom layer has nothing below it, so its entry is ignored. Both lists repeat to
cover the layers, and a list with an invalid entry is ignored, like the other mask
longhands. The `mask` shorthand takes a mode and a composite keyword in any layer,
in any order among the other parts, and resets both longhands.

```tsx
// Punch the shape of an icon out of a rectangle.
<div style={{ maskImage: 'linear-gradient(#000, #000), url(/assets/icon.svg)', maskComposite: 'exclude' }} />
<div style={{ mask: 'url(/assets/photo-mask.png) luminance center / cover no-repeat' }} />
```

`maskBorder` draws a nine-slice of an image around the border box and multiplies
the element by it, like another mask layer: the top one, which adds to the
`maskImage` layers, so the element shows where either lets it through. It is for
frames, ticket edges and torn-paper borders that a gradient cannot draw.

- `maskBorderSource`: one gradient or `url()` image, or `none`. A gradient has no
  size of its own, so it is as large as the border image area, and `maskBorderSlice`
  counts pixels of that. An image that has not loaded masks the element out, like a
  `maskImage` layer.
- `maskBorderSlice`: one to four numbers (pixels of the image) or percentages, in the
  order of `margin`, that cut the image into nine pieces. The corners go to the corners
  and the edges to the edges, and the middle is drawn only if `fill` comes before or
  after the numbers. It starts at `0`: a source alone draws nothing. A number past the
  image is the image.
- `maskBorderWidth`: one to four lengths, percentages of the border image area,
  numbers (times the element's border width on that side) or `auto`, which is the size
  of the slice and what it starts as. Edges that together are wider than the area all
  shrink by the same factor.
- `maskBorderOutset`: one to four lengths or numbers (times the border width) that grow
  the border image area past the border box. The element is hidden outside the area,
  so a child that sticks out past the outset is cut off.
- `maskBorderRepeat`: one or two of `stretch` (the default), `repeat`, `round` and
  `space`, for the top and bottom edges and the left and right ones. `repeat` tiles an
  edge with whole slices at the size the edge's width scales them to, centred, and cuts
  the ones at the ends. `round` rescales them to a whole number that fits. `space` keeps
  their size and divides what is left into equal gaps around and between them, and draws
  nothing if not even one fits. The middle repeats the same way, scaled like the top
  edge across and the left edge down.
- `maskBorderMode`: `alpha` (the default) reads the image's alpha channel, `luminance`
  its luminance scaled by its alpha.
- `maskBorder` is the shorthand, `<source> || <slice> [ / <width>? [ / <outset> ]? ]? ||
  <repeat> || <mode>`, and resets what it leaves out. A longhand written after it wins
  over it, as with `mask`. The `mask` shorthand resets `maskBorder` and its longhands, as CSS Masking says
  (`{ maskBorder: ..., mask: 'none' }` has no border, `{ mask: 'none', maskBorder: ... }` has one); Chrome,
  which only has `-webkit-mask-box-image`, leaves that alone.

```tsx
<div style={{ maskBorder: 'url(/assets/torn.png) 30 / 30px round' }} />
// Solid but for a soft edge: the corner and edge slices of a gradient, with the middle filled.
<div style={{ maskBorderSource: 'radial-gradient(black 60%, transparent)', maskBorderSlice: '20% fill' }} />
```

Chrome only has the prefixed `-webkit-mask-box-image-*` forms of these, which read the
image by alpha only, imply `fill` when written in the shorthand and start `slice` at
`0 fill`; the unprefixed names here follow the CSS Masking spec instead. A slice is
drawn from the image's own pixels, so a vector (SVG) source that is scaled up well past
its size has soft edges where Chrome's are sharp. A gradient source is laid out for the scaled
size of each slice instead of being warped with it: a gradient along an axis comes out
as Chrome's, but a radial one keeps its circle and an angled one its angle where Chrome
stretches them with the slice. Past 4096 tiles in one edge nothing is drawn for it.

Limits, listed in [deviations](./fork/deviations.md#paint-and-transforms): `image-set()`, the legacy `-webkit-mask-composite`
keywords, `no-clip` and `margin-box` are not supported, `fill-box`, `stroke-box` and `view-box` map to the content or border box, and masks, like the other effect groups, are drawn only on macOS.

`clipPath` clips the element and everything in it to a basic shape: `inset()`
(one to four insets and `round` radii, with `/` for the vertical ones), `rect()`
and `xywh()` (a box, with the same `round`), `circle()` and `ellipse()` (a radius, `closest-side` or
`farthest-side`, and `at <position>`), `polygon()` (an optional `nonzero` or
`evenodd`, then points), `path()` (an optional fill rule, then SVG path data in a
string), or `none`. Lengths are any [length](#lengths) or `%`. Write a `border-box` (the default),
`padding-box` or `content-box` before or after the shape to choose what the
lengths are relative to. An invalid value is ignored, as in CSS. A clip path
composites the element as a group, like `opacity` and `mask`.

```tsx
<div style={{ clipPath: 'circle(50% at 50% 50%)' }} />
<div style={{ clipPath: 'polygon(50% 0, 100% 100%, 0 100%)' }} />
<div style={{ clipPath: 'inset(8px round 12px)' }} />
<div style={{ clipPath: 'rect(auto 80% 50% 10px round 8px)' }} />
<div style={{ clipPath: 'xywh(10% 10px 50% 40px)' }} />
<div style={{ clipPath: "path(evenodd, 'M0 0 H100 V100 H0 Z M25 25 H75 V75 H25 Z')" }} />
```

`rect()` and `xywh()` measure from the top left of the reference box: in
`rect(<top> <right> <bottom> <left>)` the right and bottom are distances from the
left and top edges, unlike `inset()`, and each of the four may be `auto` (`0` for
top and left, `100%` for right and bottom). `xywh(<x> <y> <width> <height>)`
takes a non-negative width and height. The far edge is the sum of the near edge
and the size, so `xywh(10px 0 50% 5px)` ends at `calc(10px + 50%)`.

`path()` takes the SVG path data `d` accepts (all commands, relative or absolute,
arcs included), in `px` from the top left of the reference box. Curves are
flattened to within 0.25px, with a limit of 4096 vertices for the whole path: a
path that would need more is flattened more coarsely, step by step up to 4px, and
is invalid if even that is too many. Each subpath is closed and the fill rule
applies to all of them together, so `nonzero` leaves a subpath that winds the same
way as the one around it filled, and `evenodd` makes it a hole. A path with no
subpath that has an area clips everything.

Limits: `url()` is not supported, and a value with a box that has no shape is
ignored. The other limits (the box keywords, the circular `round` corners, `path()`
strings) are in [deviations](./fork/deviations.md#paint-and-transforms).

The shape also clips hit testing, as in CSS: a pointer over the clipped-away part
hits what is underneath instead, and the element's descendants are cut the same
way, overflow included.

**Overflow:** `overflow`, `overflowX`, `overflowY` — `"clip"` clips content and is no scroll container (a flex or grid item of it keeps its content-based minimum size; of a `"hidden"` one it shrinks to 0), `"hidden"` clips and scrolls only from code, `"scroll"` and `"auto"` create a native scrollable container with persistent scroll state. `overscrollBehavior`, `overscrollBehaviorX`, `overscrollBehaviorY` (`"auto"` | `"contain"` | `"none"`), `scrollBehavior` (`"auto"` | `"smooth"`) and `overflowAnchor` (`"auto"` | `"none"`, not inherited) — see [Scrolling](#scrolling) and [`overflowAnchor`](#keeping-the-view-in-place-overflowanchor)

**Containment:** `contentVisibility` (`"visible"` (default) | `"auto"` | `"hidden"`) skips the content of an element and `containIntrinsicSize` (`none`, a length or `auto <length>` per axis; longhands `containIntrinsicWidth`, `containIntrinsicHeight`, `containIntrinsicInlineSize`, `containIntrinsicBlockSize`) sizes it while it is skipped — see [Skipping content with `contentVisibility`](#skipping-content-with-contentvisibility). Neither inherits.

**Text:** `fontSize`, `fontFamily`, `fontWeight`, `fontStyle` (`"normal"` | `"italic"` | `"oblique"`, inherited), `WebkitFontSmoothing` (`"auto"` | `"antialiased"` | `"subpixel-antialiased"`, inherited; see below), `textAlign` (`"start"` | `"end"` | `"left"` | `"right"` | `"center"`, inherited), `direction` (`"ltr"` | `"rtl"`, inherited; see [Direction](#direction)), `lineHeight` (a number multiplies the font size, a string is a length, see [Lengths](#lengths)), `whiteSpace` (`"normal"` | `"nowrap"` | `"pre"` | `"pre-wrap"` | `"pre-line"` | `"break-spaces"`, inherited), `tabSize` (a number of spaces or a length such as `"40px"`, inherited, default 8; see [White space](#white-space)), `wordBreak` (`"normal"` | `"break-all"` | `"keep-all"` | `"break-word"`, inherited) and `overflowWrap` (`"normal"` | `"break-word"` | `"anywhere"`, inherited; see [Breaking words](#breaking-words)), `textOverflow`, `lineClamp`, `textDecoration` (`"underline line-through"`, `"underline wavy red"`...), `textDecorationLine`, `textDecorationStyle`, `textDecorationColor`, `textDecorationThickness`, `textUnderlineOffset` (see [Inline text](#inline-text)), `textWrap`, `textWrapMode` and `textWrapStyle` (see [Balanced and pretty lines](#balanced-and-pretty-lines)), `textBox`, `textBoxTrim` and `textBoxEdge` (see [Trimming text boxes](#trimming-text-boxes)), `listStyle`, `listStyleType` and `listStylePosition` (inherited; see [Lists](#lists))

`fontVariantNumeric` (`"tabular-nums"`, `"proportional-nums"`, `"lining-nums"`, `"oldstyle-nums"`, `"slashed-zero"`, `"diagonal-fractions"`, `"stacked-fractions"`, `"ordinal"`, `"normal"`, one keyword per group, combined with spaces) and `fontFeatureSettings` (`'"tnum" 1, "liga" 0'`) turn OpenType features on or off. Both inherit, and a descendant that sets one keeps the other. When both name a feature, `fontFeatureSettings` wins. The font needs the feature, and neither prop is available inside `hover`, `active` or `focusVisible`.

`fontVariationSettings` (`'"wght" 650, "wdth" 90'`, or `normal`) sets the axes of a variable font, on macOS. It inherits, works on a `<span>` (per run) and on inputs, and is not available inside state styles. A tag is four characters and its value a number, clamped to the font's range for that axis; an axis the font does not have is ignored, and a tag named twice takes its last value. `fontWeight` already sets `wght` on a variable font, to any weight and not only the named ones (`600` is 600, not the 590 semibold instance), and a `wght` in `fontVariationSettings` wins over it. A value CSS does not have is ignored, as an invalid declaration is, and `fontFeatureSettings` and `fontVariantNumeric` are: the element keeps what it inherits. It animates, on a `<span>` too: see [Targets and timing](#targets-and-timing).

`WebkitFontSmoothing` (`"auto"` | `"antialiased"` | `"subpixel-antialiased"`) is CSS `-webkit-font-smoothing` as Chrome has it on macOS. `"antialiased"` draws glyphs as plain coverage, the same ink for dark text and for light text, which is what a web page sets on `body` to keep its type from looking heavy; `"auto"` (the default) is CoreGraphics' font smoothing, which thickens the strokes, light text most, made into a mask for the colour of the text as Chrome does (the system's "font smoothing" preference still turns it off). On macOS `antialiased` and `auto` have the ink of Chrome's `antialiased` and `auto` (equal to 0.2 % for black on white and white on black, 0.7 % for a grey on a near black, measured on Inter at 14 and 24 px, at scale 1 and 2); `auto` has 9-17 % more ink than `antialiased` for dark text and 22-42 % more for light text. `"subpixel-antialiased"` is `"auto"`, as on current macOS, which draws no subpixel text. It inherits, works on a `<span>` (per run), on inputs and through `display: contents`, and can be set in `hover`, `active` and `focusVisible`. A value CSS does not have is ignored, as an invalid declaration is: the element keeps what it inherits. It does not animate. It is the first vendor-prefixed key, written as React writes it, with a capital `W`.

`fontFamily` resolves installed fonts, and is a CSS list: the first family that is installed draws (`-apple-system, BlinkMacSystemFont, "Helvetica Neue", sans-serif`), with quotes allowed around a name. `system-ui`, `-apple-system` and `BlinkMacSystemFont` are the system UI font, `sans-serif` is Helvetica, `serif` is Times, `monospace` is Menlo, `cursive` is Apple Chancery, `fantasy` is Papyrus and `math` is STIX Two Math, as in Chrome on macOS; a quoted `"serif"` is a family name, and `ui-serif`, `ui-monospace` and the other `ui-*` keywords are plain names, as in Chrome. Each glyph is drawn in the first listed family that is installed and has it. A list with nothing installed in it draws in the face GPUI falls back to (Helvetica on a stock Mac; Ghia ships no fonts), and [deviations.md](fork/deviations.md#text) lists where this differs from Chrome. To use your own, pass the files in the `fonts` window option or call [`registerFont()`](#custom-fonts). On macOS a variable font follows `fontWeight` and `fontVariationSettings` along its axes; elsewhere it renders its default instance, so use one static file per weight. The family name must match the font's family name exactly.

**Selection:** `userSelect` (`"text"` | `"none"`), `selectionColor` — both inherit down the tree

**Focus:** `focus`, `focusVisible`, `focusWithin`. See [Focus styles](#focus-styles)

**Ancestor state:** `group`, `groupHover`, `groupActive`, `groupFocusWithin`. See [Group state styles](#group-state-styles)

**Descendant state:** `hasHover`, `hasActive`, `hasFocus`, `hasFocusVisible`, `hasDisabled`, `hasEnabled`. See [Relational state (`:has()`)](#relational-state-has)

**Form control state:** `disabled`, `enabled`. See [Form control state](#form-control-state-disabled-enabled)

**Container queries:** `containerType`, `containerName`, `container`, `"@container"`. See [Container queries](#container-queries)

**Every element:** `<UniversalStyle>`, a `* { ... }` layer under all own styles. See [Universal style](#universal-style)

### Group state styles

A stylesheet reads a hovered ancestor too (`.card:hover .title`, [State pseudo-classes](#state-pseudo-classes)), so a
sheet does not need these. In a style object, mark the ancestor with `group` and style the descendants with
`groupHover`, `groupActive` and `groupFocusWithin`, like Tailwind's
`group-hover:`, `group-active:` and `group-focus-within:`:

```tsx
<div style={{ group: true, padding: 12, backgroundColor: '#fff' }}>
  <div style={{ color: '#666', groupHover: { color: '#000' } }}>Title</div>
  <div style={{ opacity: 0, groupHover: { opacity: 1 }, groupActive: { backgroundColor: '#eee' } }} />
  <input style={{ borderColor: '#ccc' }} />
  <div style={{ color: '#666', groupFocusWithin: { color: '#06f' } }}>Editing</div>
</div>
```

`group: true` is the default group, which an unnamed `groupHover` follows. Name a
group (`group: 'card'`) and point at it with `groupHover: { group: 'card',
backgroundColor: '#eee' }` when groups nest: the style follows the nearest
ancestor with that name. `groupHover` applies while the pointer is over the
group or anything inside it, `groupActive` while the mouse is down inside it,
`groupFocusWithin` while the group or anything inside it has focus. Each element
takes one of each. The pointer states are the pointer dispatcher's, the same that
drives `hover` and `active`, and the focus state is the one behind `focusWithin`.
A group applies to its descendants, not to its own element. They fold in with the
element's own states, later winning: base, `groupHover`, `hover`, `groupActive`,
`active`, `groupFocusWithin`, then `focus`, `focusWithin` and `focusVisible`, which the
focus code applies after the fold. Focus states sit above the pointer ones. The
[`has*` keys](#relational-state-has) and the
[control states](#form-control-state-disabled-enabled) fold in between these. So a
`color` set by a group state reaches the descendants' `currentColor` like one set
by `hover`.

### Relational state (`:has()`)

An element can also react to what its **descendants** are doing, which is what
`:has()` does in CSS. Six nested style objects, like `hover`:

| Key | CSS | Applies while |
|---|---|---|
| `hasHover` | `:has(:hover)` | a descendant is under the pointer |
| `hasActive` | `:has(:active)` | the mouse is down on a descendant |
| `hasFocus` | `:has(:focus)` | a descendant has focus |
| `hasFocusVisible` | `:has(:focus-visible)` | a descendant matches `:focus-visible` |
| `hasDisabled` | `:has(:disabled)` | a descendant is a [disabled form control](#form-control-state-disabled-enabled) |
| `hasEnabled` | `:has(:enabled)` | a descendant is an enabled form control |

```tsx
<div
  style={{
    borderWidth: 1,
    borderColor: '#ccc',
    hasFocus: { borderColor: '#06f' },        // an input inside has focus
    hasHover: { backgroundColor: '#f6f6f6' }, // the pointer is over a child
  }}
>
  <input />
  <div tabIndex={0}>Save</div>
</div>
```

The match is on a **strict descendant**: the element being hovered, pressed or
focused itself does not count, so `hasHover` is not `hover`. `hover` also applies
while a child is hovered, because it applies to each ancestor of the target; use
`hasHover` when you need to tell "over the element" from "over something inside
it". Likewise `hasFocus` differs from `focusWithin`, which also applies to the
focused element. A descendant is one in the logical tree, the same chain that
drives `hover` and `focusWithin`: a [portal](#portals) child counts for the
element it is mounted under, wherever it is painted. In an `inert` subtree
`hasHover`, `hasActive` and `hasFocus` do nothing, as `hover` does not, since
nothing inside it can be hovered, pressed or focused.

They fold in with the element's own states. An element's own state beats what
its descendants cause, and that beats a group. Later wins: base, `groupHover`,
`hasHover`, `hover`, `groupActive`, `hasActive`, `active`, `groupFocusWithin`,
`hasFocus`, `focus`, `focusWithin`, `hasFocusVisible`, `focusVisible`; `hasEnabled`,
`hasDisabled`, `enabled` and `disabled` come after `active`, before the focus
ones. The ancestor restyles in the same frame the pointer or focus moves, or a
control is enabled or disabled. Everything a state style
can hold works: layout, `position`, `color` (which reaches the descendants'
`currentColor`), [transitions](#css-transitions) and
[animations](#css-animations) declared inside them, and
[`<UniversalStyle>`](#universal-style) refinements. They work on every element
that `hover` does, including an inline `<span>`: a span restyles while a span
inside it is hovered.

A [stylesheet](#stylesheets) has a real `:has()` selector, which is the way to write
what these six keys cannot express:

- An arbitrary selector. `:has(.error)`, `:has(img)` and `:has(+ x)` need a
  selector engine, which a stylesheet has; the six keys cover only the
  pseudo-classes Ghia tracks
- A direct child only (`:has(> x)`). The key matches on any descendant
- `:has(:checked)` and the like. There is no `checked` state style, so there is no
  `hasChecked` either, but `.field:has(input:checked)` in a stylesheet works
- Anything about a sibling or an ancestor of the descendant. Only the six states
  of a descendant are tracked

The other way round, a stylesheet `:has()` takes no pointer or focus state
(`:has(:hover)` is invalid, also inside a `:is()` there or brought in by `&` from
a parent that holds one): `hasHover` and `hasFocus` are how to write that.

### Form control state (`:disabled`, `:enabled`)

`disabled` and `enabled` are nested style objects like `hover`: `:disabled` and
`:enabled`. Their `has*` counterparts, `hasDisabled` and `hasEnabled`
(`:has(:disabled)`, `:has(:enabled)`), are [relational](#relational-state-has):
they apply to a strict ancestor of such a control.

```tsx
<div style={{ hasDisabled: { opacity: 0.6 } }}>
  <input
    disabled={saving}
    style={{ borderColor: '#ccc', disabled: { backgroundColor: '#eee' }, enabled: { borderColor: '#999' } }}
  />
  <Button disabled={saving} style={{ disabled: { opacity: 0.5 } }}>Save</Button>
</div>
```

What counts as a form control is what Ghia has: an `<input>`, a `<textarea>`, a
`<button>`, and the components that stand in for a `<button>` or a `<select>`:
`Button`, the triggers of `Dialog`, `Select` and `Combobox`, and the root of a `Select`. A
control is `:enabled` unless it is `disabled`. A plain `<div disabled>` is not a
control and matches neither, as in a DOM (`disabled` is not forwarded to a `div`),
and nothing else is. A `<fieldset>` lays out (see [HTML tags](#html-tags)) but
`disabled` on a `<fieldset>` has no effect: it does not disable the controls inside it,
so no control is disabled by its ancestor. Put `disabled` on each control. A custom component that wants the same passes `buttonProps(...)`, which
carries the marker.

They fold in with the pointer states, after `active`: a disabled control keeps
its `disabled` look while it is hovered or pressed, which still apply to it as
`:hover` does in CSS. Unlike `hover`, they also apply in an `inert` subtree, where
`:disabled` still matches. A change to `disabled` restyles the control and the
ancestors that declare `hasDisabled` or `hasEnabled` in the same frame.
[Transitions](#css-transitions), [animations](#css-animations) and
[`<UniversalStyle>`](#universal-style) refinements work in them as in `hover`.

**`:checked` is not a state style.** A checkbox and a radio have a checkedness now
([Checkbox, radio and hidden inputs](#checkbox-radio-and-hidden-inputs)) and
`matches(':checked')` reads it, but there is no `checked` or `hasChecked` key in a
style: derive the state in your component and pass the style, as for a custom
checkbox built from a `div`.

### Container queries

A component often has to look different when the space it is given is small, not
when the window is. CSS container queries do that, and so do these styles. Mark an
ancestor as a **container**, then style its descendants with `"@container"` blocks
whose keys are queries about the container's size, and with `cq` units that are
fractions of it:

```tsx
<div style={{ containerType: 'inline-size', containerName: 'card' }}>
  <div
    style={{
      display: 'flex',
      flexDirection: 'column',
      gap: '4cqw', // 4% of the card's width
      '@container': {
        '(min-width: 400px)': { flexDirection: 'row' },
        'card (400px <= width < 800px) and (orientation: landscape)': { gap: 24 },
        'not (min-width: 200px)': { display: 'none' },
      },
    }}
  >
    ...
  </div>
</div>
```

| Style | |
|---|---|
| `containerType` | `"normal"` (default, not a container), `"inline-size"` (queries read the width) or `"size"` (the width and the height) |
| `containerName` | names a query can pick the container by: `"card"`, `"card panel"`, `"none"` |
| `container` | `"<name> [ / <type> ]"`, both in one (`"card / inline-size"`); a type left out is `"normal"`; a longhand written after it wins |
| `"@container"` | an object of `query: style`, in written order |
| `"--name"` | a custom property, which inherits and which `style()` queries read ([below](#style-and-custom-properties)) |

**Which container answers.** A query is about the **nearest ancestor container**,
never the element itself, and measures its **content box**: the border box less
padding, border and a scrollbar gutter. Start the query with a name
(`"card (min-width: 400px)"`) to ask the nearest container that has it instead; a
name alone (`"card"`) is true when there is one. A feature reads one axis or both:
`width` and `inline-size` need a container of type `inline-size` or `size`, and
`height`, `block-size`, `aspect-ratio` and `orientation` need `size`. **One
container answers the whole query**, as in a browser: the nearest one that contains
every axis the query's size features read, so `(max-width: 60px) and (min-height:
0px)` is asked of the nearest `size` container for both, and a `(min-height:
300px)` under an `inline-size` container looks past it to a `size` one above. A
query with no such container, or whose container has not been laid out yet, is
false. A `style()` query with no size feature and no name asks the parent element,
see [`style()` and custom properties](#style-and-custom-properties).

**The grammar** is CSS Containment 3:

- Features: `width`, `height`, `inline-size`, `block-size` (lengths), `aspect-ratio`
  (`16/9`, `1.5`) and `orientation` (`portrait` | `landscape`; portrait when the
  height is at least the width). Written `(feature: value)`, with `min-` and `max-`
  on the first five, as a boolean `(width)` (not zero), or as a range:
  `(width >= 400px)`, `(400px <= width < 800px)`, `(aspect-ratio > 1/1)`
- Lengths: px, `em` (the **container's** font size), `rem`, the viewport units,
  `calc()`; no `%`
- `and`, `or`, `not`, and parentheses. `and` and `or` cannot be mixed without
  parentheses, and `not` takes one condition in parentheses
- `style()` is [below](#style-and-custom-properties). A feature this does not know,
  `scroll-state()`, and a normal property inside `style()` are *unknown*. An unknown
  result is false, so `not` of one is false too. Text that is not a query at all
  (unbalanced parentheses, `and` mixed with `or`) makes the whole style invalid, like
  an invalid `width`

**How blocks apply.** Matching blocks fold into the element's style in the order
they are written, a later one winning over an earlier one that sets the same
property, and a shorthand resetting its longhands as it does in `hover`. They fold
in **before** the state styles, so `hover`, `active`, `focusVisible` and the others
win over a block, as `:hover` beats a plain rule inside `@container` by
specificity. A block may carry state keys of its own, which merge into the style's:

```tsx
style={{
  color: '#444',
  hover: { color: '#000' },
  '@container': { '(min-width: 400px)': { color: '#06f', hover: { color: '#04c' } } },
}}
```

is `#06f` in a wide container, `#04c` when it is hovered, and `#000` when hovered in
a narrow one. A block cannot hold another `"@container"`, and a state style
(`hover`, ...) cannot hold one. Everything else a style holds works in a block:
layout, `display: none`, `color` for `currentColor`, transitions and animations
(a flip starts the transition), and `<UniversalStyle>` blocks, which come before the
element's own. Blocks do not apply to an inline `<span>`: put the style on the element that holds
the text, or use a container unit. An [`inline-block`](#inline-block-inline-flex-inline-grid-and-inline-table) span is a box of its own and
takes them.

**Container units.** `cqw` and `cqi` are 1% of the width of the nearest ancestor
container that contains the width, `cqh` and `cqb` 1% of the height of the nearest
one that contains the height (a `size` container), `cqmin` and `cqmax` 1% of the
smaller and larger of those two. They work in every length: sizes, padding, `gap`,
`fontSize`, `lineHeight`, border widths, shadows, gradients, grid tracks, `calc()`.
With no container for an axis they fall back to the small viewport, the window's
size. A container's own `width: "50cqw"` is about the container above it.

**The container's box.** `containerType: "inline-size"` contains the inline axis: the
element's content-based width is only its padding and border, as if it had no
children. That is what makes the query possible (a box that grows to fit what a
query shows could never settle), and it is visible: an `inline-size` container with
no `width` in a flex row, an absolutely positioned box or a column flex container
with `alignItems: "flex-start"` is as wide as its padding and border, whatever it
holds, so give it a `width`, `flexGrow` or `alignSelf: "stretch"`. A block-level
container fills its parent as any block does. `"size"` contains the height too, so
a container with no `height` is as tall as its padding and border. `minWidth`,
`maxWidth` and the like still clamp. A container also lays its content out in a
formatting context of its own, so the margins of its children do not collapse
through it. That is all it does to its box, as in the browser (CSS Containment 3
gives `container-type` size and style containment, not layout containment): it is
not the containing block of its `position: absolute` and `fixed` descendants, which
resolve against the positioned ancestor outside it, and it makes no stacking context,
so a `zIndex` inside it competes with the boxes outside.

**The style is right in the frame that lays the container out.** Layout knows a
container's size only after the tree has been built from the style the size picks,
so the build reads the size the last layout recorded. After layout and prepaint,
each container compares the size it was just laid out at with the one the build
assumed, for the axes a query or a unit read, and when they differ the window
**builds the frame again before presenting it**: the pass is dropped before paint
and the build runs from the new size, up to four passes in all (one more for each
level of containers whose size another container's query changes; a mount at depth
two settles in three). Only the presented pass paints, so `onLayout`, the observers,
bounds, painted text, selection and accessibility only ever see the final frame, and
a mount or a resize that flips a query never shows the old style for a frame. A
transition does not start from a guess: a style that reads a container is not
transitioned until every container above it has been laid out once. If the limit is
reached with the sizes still disagreeing (two containers that flip each other, as
`min-width` rules can) the last pass is presented and the window draws once more, so
such a loop costs a frame per step, never a hang.

The cost is paid only by a frame in which a container's size changed in an axis
something read: each extra pass builds, lays out and prepaints the whole tree but
does not paint. A frame in which no container changed costs one comparison per
container that something reads, and no extra pass. A tree with no container, and one
with containers nobody reads, pays nothing. On 500 containers and 4.5k elements
(`examples/container-queries.perf.test.tsx`, `bun run test:perf:cq`) a steady frame
costs what the same tree without containers costs (about 40 ms of CPU in the test
renderer, within noise), and a frame in which every container crosses a query takes
about 1.9 to 2 times a steady frame, which is what a restyle from the app costs
too, since the app has to render and the frame draws afterwards.

#### `style()` and custom properties

A key that starts with `--` is a CSS custom property, in a style, a state style or an
`"@container"` block. They inherit, and `style()` queries and `var()` read them:

```tsx
<div style={{ '--density': 'compact', '--columns': 3 }}>
  <div
    style={{
      padding: 12,
      '@container': {
        'style(--density: compact)': { padding: 4 },
        'style(--columns > 2) and (min-width: 400px)': { flexDirection: 'row' },
      },
    }}
  />
</div>
```

- **Values** are text. A string is trimmed, and its `/* comments */` and a trailing
  `!important` are dropped; a number is its decimal text (`3` is `"3"`); an empty
  string, `null` and `undefined` declare nothing, as React DOM removes the property
  for them. Anything else is an error. Names are case sensitive.
- **They inherit.** An element computes its own declarations over its parent's.
  `"initial"` clears one (it has no value below), `"inherit"` and `"unset"` keep the
  parent's. A state style (`hover`, ...) or a matching `"@container"` block that sets
  one changes it for the element and everything below it while it applies. A value that
  holds `var()` is computed at the element that declares it, against that element's other
  declarations and what it inherits; a missing name or a cycle makes it have no value,
  whatever it inherited.
- **`style(--name: value)`** is true when the container computes `--name` to exactly
  that text: `style(--theme: dark)` does not match `Dark`, `style(--space: a  b)` does not
  match `a b`, and `10px` is not `10PX`. A trailing `!important` and comments in the
  query are ignored. **`style(--name)`** is true when the container has a value for
  it (`0` is one), **`style(--name: initial)`** when it has none.
  **`style(--n > 5px)`**, `<`, `>=`, `<=`, `=` and the two sided
  `style(0 < --n <= 1)` order a number, a length (`em`, `rem` and the viewport units
  resolve against the container's font) or a percentage against a value of the same
  kind; text, a missing property or another kind is unknown.
- **They combine** inside, `style((--a: 1) and (--b: 2))`, `style(not (--a: 1))`,
  `or`, and outside, `style(--a: 1) and style(--b: 2)`, `not style(--a: 1)`, and
  with size features, `(min-width: 400px) and style(--a: 1)`. A declaration list written
  without parentheses (`style(--a: 1; --b: 2)`) is invalid and unknown.
- **Which container.** Every element is a style container, so with no name and no size
  feature a `style()` query asks the **parent element**, whatever its `containerType`;
  with a name, the nearest element that has it, and a `containerName` with no
  `containerType` is enough (a name alone is also a container a name-only query,
  `"@container card"`, finds); with a size feature in the same query, the one container
  that answers the size feature (see above), which then answers the `style()` part too.
  The element's own custom properties are never what its own query reads.
- **`var(--name)` and `var(--name, fallback)`** work in the value of any property, in a style, a state
  style and an `"@container"` block: `width: 'var(--anchor-width)'`, `maxHeight: 'calc(var(--available-height) - 8px)'`,
  `backgroundColor: 'var(--bg)'`, `border: 'var(--b)'`, `transformOrigin: 'var(--transform-origin)'`. The
  value is read against the custom properties the element computes to, its own included, so one set inline on an
  ancestor (`@base-ui/react` sets them on its Positioner) sizes what is below it, and changing it lays the
  element out again. The fallback may hold `var()`. A declaration that cannot be resolved (a missing name with no
  fallback, a cycle) or whose text is not a value of the property once substituted is invalid at computed-value time, as
  in CSS: the property is unset, and a shorthand resets what it covers. An unresolvable longhand does not reset what its
  covering shorthand or a lower layer sets, though: `{ padding: 8, paddingTop: 'var(--missing)' }` keeps the top padding
  at 8, where CSS gives 0 ([deviations](fork/deviations.md#layout)). Written order decides between
  a `var()` declaration and the plain ones around it, as in CSS: `{ borderWidth: 2, border: 'var(--b)' }` has no
  `borderWidth`, `{ border: 'var(--b)', borderWidth: 2 }` has, and `{ borderWidth: 'var(--w)', borderTop: '1px solid' }` gives the
  top side `1px`, the other three `--w`, like the literal. An invalid declaration written after a `var()` one covers nothing:
  `{ paddingTop: 'var(--p)', padding: '1px bogus' }` keeps the top padding. A state style that declares the property wins over
  a `var()` of the base, as a plain value does, and a side shorthand of the state (`hover: { borderTop }`) wins over a
  base `borderWidth: 'var(--w)'` on its side only. Only a string is substituted: a number is not a `var()`. What it
  substitutes to is a number only for a property whose value is a `<number>` (`opacity`, `zIndex`, `flexGrow`, `order`);
  `padding: 'var(--n)'` with `--n: 8` is dropped, as `padding: '8'` is.
  A custom property set in a focus style that applies (`focus`, `focusWithin`, `hasFocusVisible`, `focusVisible`) is the
  element's, as for `:focus-visible { --ring: ... }` in CSS: the element's own `var(--ring)`, in its base style and
  in the other focus styles that apply with it, and its descendants read it while it applies, and the value it
  covers is back after a blur. An element with a `transition` or an `animation` reads the same set. Where two focus styles that apply set one, the later of `focus`, `focusWithin`,
  `hasFocusVisible`, `focusVisible` wins.
- **A normal property in `style()`** (`style(color: red)`, `style(display: block)`) is
  unknown, as in Chrome, which supports custom properties only.

Differences from the browser:

- `scroll-state()` is unknown (false), and `container-type: scroll-state` does not exist.
  A change of a custom property alone is a paint-only frame while no `"@container"` rule
  and no declaration with a `var()` is in the tree. A transition runs from and to the computed value
  of a `var()` (`width: 'var(--w)'` under `transition: 'width 1s'`); a keyframe's `var()` is read in the
  [transform properties](#transforms) and not checked elsewhere ([deviations](fork/deviations.md#layout)). `style(--x: inherit)`, `unset` and `revert` are unknown, `@property` registers for the document ([Stylesheets](#stylesheets))
  registration (every value is text, and none transitions or animates), and a custom
  property cannot be set to `""` (that declares nothing)
- Which elements are containers follows CSS. A `div`, `label`, `form`, an atomic
  `span` (`inline-block`, `inline-flex`, `inline-grid`) and a table caption are size
  contained as `containerType` says, and so are a [`<virtual-list>`](#virtual-lists) (its rows are
  queried against it, and they follow its size in the frame that lays it out), an `<img>`
  and an `<svg>`. An image or an `<svg>` has nothing inside to query, so for them the type is
  only size containment: it takes the natural size, and the natural aspect ratio, away on the
  contained axes, so an `<img>` with `containerType: "size"` and no width is 0 wide and 0
  tall. An `<input>` and a `<textarea>` ignore `containerType`, as they do in Chrome
- An element that cannot be size contained is still a container a query finds: an inline
  `<span>` that is not atomic, a `display: contents` element, a [table](#tables) (and an
  `inline-table`), a row group, a row, a column, a column group and a cell. A size feature
  asked of it is unknown, so the query is false and **so is its negation**, and the lookup
  does not go on to a container above it. A name still matches, `style()` reads its custom
  properties, and a container unit (`cqw`) looks past it to the one above. A cell is laid
  out by the table algorithm and is as wide as its content whatever it declares
- Not containers at all: `<anchored>`, `<code-block>`, `<markdown>`, `<diff>`, and `<input>` (it
  has no children). `<virtual-list>` takes no `@container` blocks itself (it takes no
  `hover` either), and neither does an inline `<span>`
- A block is evaluated where the element is built, and what the walks over the tree read
  (hit testing, stacking, observers) is the style as it was painted, blocks included.
  The paragraph planner and the table role read `display` before the element is built, so
  `display` is settled from the blocks first (`none`, `block`, `inline`, `inline-block`,
  `inline-flex`, `inline-grid`, and `flex` or `grid` for the container itself, which also
  decides whether `order` sorts its children and whether the `zIndex` of a static child
  stacks) and what part of a table it is (`table`, `inline-table` and the other
  `table-*` values, which also decide what a table, row group or row wraps in an anonymous
  cell, and what a block wraps in an anonymous table): the parent is rebuilt when a block
  changes one. A block's `order` is settled the same way, before the parent sorts its items, so
  an item moves in the frame that resizes the container. `display: contents` is not taken from a block, since the parent splices a
  child in before it is built. An element a block makes `inline` is a span of its parent's
  text, which takes no blocks, so its other blocks stop applying while it is
- There are no vertical writing modes (`writing-mode`, `text-orientation`), so `cqi` is
  `cqw`, `cqb` is `cqh` and `inline-size` is `width`. The vendored taffy lays out
  horizontal-tb only (its alignment code and flexbox and grid carry TODOs for the
  other modes) and gpui has no `writing-mode` style or vertical text, so it is a
  rewrite of the layout and text engines, not something to wire
- Sizes are snapped to sixty-fourths of a pixel, the unit browsers lay out in

### Hover and active

`hover` and `active` are **nested style objects**, like CSS `:hover` and
`:active`. Native applies them with no JavaScript round trip. `hover` applies to
the element under the pointer **and to each of its ancestors**; `active` to the
element the primary button went down on and its ancestors, until the release.

While a scroll moves content under a pointer that stays, `hover` stays on the element the pointer was last on and moves when the scroll ends ([the wheel](#the-wheel)).

```tsx
<div
  style={{
    backgroundColor: '#313244',
    borderRadius: 8,
    padding: 12,
    hover: { backgroundColor: '#45475a' },
    active: { backgroundColor: '#585b70' },
  }}
>
  Press
</div>
```

Nesting is one level deep. A `hover` object cannot contain another `hover` or
`active`.

They work on **every** element, including `<code-block>`, `<markdown>`,
`<diff>`, `<img>`, `<svg>`, the editors and an inline `<span>` (see
[Events on inline boxes](#events-on-inline-boxes)). The one exception is
`<virtual-list>`, whose `style` type rejects them: gpui's list has no
interactive identity to hold a hovered or pressed state, so put them on a
wrapping `<div>`.

### Focus styles

`focus`, `focusVisible` and `focusWithin` are nested style objects, like `hover`.
`focus` applies while the element is the focused one, like CSS `:focus`, however
it got focus (a mouse press, Tab or script); `focusVisible` while the element
matches CSS `:focus-visible`; `focusWithin` while it or any descendant has focus,
like `:focus-within`, on focusable and plain elements alike. They fold in that
order, `focus` weakest and `focusVisible` strongest, after the pointer states.

`:focus-visible` follows Chrome's heuristic, which keeps two facts for the whole
window instead of asking the element focus left:

- A text field (`<input>`, `<textarea>`) or a `contenteditable` host always matches
  while focused, mouse or keyboard
- Any other element matches, unless the last focus a mouse press gave an element
  is still the last one and no key has gone down since
- A mouse press whose `mousedown` is not cancelled and that moves focus (to an
  element, or off one onto nothing) clears the key and, when it lands on an
  element, marks that focus as the mouse's. A press that moves nothing, or whose
  `mousedown` calls `preventDefault()`, changes neither
- A key down sets the key, and with it the element that has focus matches at once.
  A key with Ctrl, Alt or Cmd held does not count, Shift on its own does
- Tab moves focus without marking it as the mouse's
- A script focus (`focus()`, `autoFocus`) changes neither, so it matches in a
  fresh window, after Tab, and after a key; it does not after a click, until a key

```tsx
<div
  tabIndex={0}
  style={{
    borderRadius: 8,
    backgroundColor: '#313244',
    focusVisible: { outline: '2px solid #89b4fa', outlineOffset: 2 },
  }}
/>
```

`focusVisible` needs a **focusable** element: `tabIndex`, `<input>`,
`<textarea>`, or a primitive such as `Button`. A `<span>` with a `tabIndex`
takes both variants too, see [Focus on an inline box](#focus-on-an-inline-box).

**Default: everything else dims.** Ghia draws no ring. While a control
(`Button`, a `tabIndex` div) has keyboard focus, every **other** focusable
element renders at 40% of its opacity. The focused one stays as it is, and you
see at a glance everything Tab can reach.

```
Tab  ► [ Save ]  (dim New)  (dim Search)  (dim input)
```

- It follows `:focus-visible`, so it lasts while that control stays focused,
  and ends when focus moves to a control that does not match (a mouse press on
  another control, for example). Moving the mouse does not end it
- A focused `<input>`, `<textarea>` or `contenteditable` host dims nothing: typing is keyboard input
  too, and the caret already shows focus
- The focused element's ancestors never dim, because opacity covers the subtree
- `focusVisible` and the dim are **independent**. An element with a ring from
  `focusVisible` still dims while another control has focus
- `style.keyboardFocusDim: false` keeps one element at full opacity.
  `Select.Content` and `Dialog.Popup` set it
- A [`<webview>`](#webview) never dims, since a page is content and not a
  control. `style.keyboardFocusDim: true` makes it dim

```tsx
<div tabIndex={0} style={{
  focusVisible: { outline: '2px solid #89b4fa' },             // when focused
}} />                                                         // dims otherwise
<div tabIndex={0} style={{ keyboardFocusDim: false }} />      // never dims
```

**Turn the dim off for the whole window.** Pass `keyboardFocusDim: false` to
`render()` (or `createTestRoot()`), then style focus yourself with
`focusVisible`.

```tsx
render(<App />, { keyboardFocusDim: false })
```

### Outline

`outline` draws a line outside the border box, like CSS `outline`. It takes **no
layout space**, so a ring you add with `focusVisible` moves nothing. It follows
`borderRadius`, and a parent with `overflow: "hidden"` clips it, like in a browser.

```tsx
<div style={{ outline: '2px solid #89b4fa', outlineOffset: 2 }} />
<div style={{ outlineStyle: 'dashed', outlineColor: 'red' }} />   // 3px dashed red
```

- **A style is required.** As in CSS, `outlineStyle` is `none` until `outline` or
  `outlineStyle` gives one, so `outlineWidth` and `outlineColor` alone draw
  nothing. With a style, the width defaults to `medium` (3px) and the colour to
  `currentColor`.
- **`outline`** is `<width> <style> <colour>` in any order, each part at most
  once. A part it leaves out is that default. `hidden` drops the declaration. `outlineWidth`,
  `outlineStyle` and `outlineColor` win over it when written after it.
  `outlineOffset` is not part of it.
- **Styles.** `solid`, `dashed`, `dotted`, `double`, `groove`, `ridge`, `inset` and
  `outset`, as for [borders](#borders). `auto` is accepted and paints as `solid`.
- Width and offset take any [length](#lengths) without a `%`; a negative offset
  draws the outline inside.
- **State styles.** A state's `outline` replaces the base's width, style and
  colour (not the offset). A state's `outlineWidth`, `outlineStyle` or
  `outlineColor` changes only its own part, so `focusVisible: { outlineColor: 'blue' }`
  recolours the base's outline.

### CSS transitions

`transition` and its longhands take CSS syntax with kebab-case property names,
as in a DOM inline style. When the value of an animatable property changes, the
element animates from the value it showed to the new one, natively, with no React
render per frame.

```tsx
<div
  style={{
    backgroundColor: '#313244',
    transition: 'background-color 150ms ease-out, opacity .2s 50ms',
    hover: { backgroundColor: '#45475a' },
  }}
/>
```

- **Properties.** `transition` is a comma list of `<property> <duration> <timing
  function> <delay>` in any order, plus `all` and `none`. `transitionProperty`,
  `transitionDuration`, `transitionTimingFunction`, `transitionDelay` and
  `transitionBehavior` win over the shorthand when written after it, and shorter lists repeat to the
  length of `transitionProperty`.
  Every property `motion` can animate (see [Targets and timing](#targets-and-timing))
  can transition. Shorthand names (`padding`, `margin`, `border-radius`, `inset`,
  `flex`, ...) cover their longhands. `transform`, `translate`, `rotate`, `scale` and
  `transform-origin`, `perspective` and `perspective-origin` transition too (see [Transforms](#transforms)); a valid CSS name
  Ghia does not animate (`transform-style`) is accepted and matches nothing. A camelCase name, a bad time or
  timing function, or an unparsable value is dropped, like
  any other invalid declaration
- **Inline boxes.** A `<span>` transitions what an inline box shows too, and only that (see
  [Painting an inline box](#painting-an-inline-box))
- **Discrete properties.** `display`, `visibility`, `position`, `overflow`, `overflowX`,
  `overflowY`, `pointerEvents`, `tableLayout`, `borderCollapse`, `captionSide`, `emptyCells`,
  `flexDirection`, `flexWrap`, `alignItems`, `alignSelf`, `alignContent`, `justifyContent`,
  `justifyItems` and `justifySelf` have no in-between values, so they change at once unless the
  transition says `allow-discrete`, as in CSS Transitions Level 2:
  `transition: 'display 1s allow-discrete'`, or `transitionBehavior` (a list of
  `normal` and `allow-discrete`). `all` covers them only with `allow-discrete`.
  The value flips at the halfway point of the eased progress, after the delay.
  `display` is the exception: the side that is not `none` shows for the whole
  duration, so `block` to `none` stays visible until the end and then goes away
  (the exit animation pattern), and `visibility` is `visible` for the whole duration
  when either end is. A `boxShadow` change between lists that differ in `inset`
  flips the same way. The events are the ones other properties fire.
  `visibility` is the exception to `allow-discrete`: as in CSS it transitions without it, and
  `motion`'s `animate` and keyframes take it (`visible`, `hidden`, `collapse`).
  A `verticalAlign` keyword against a length or another keyword is discrete the same way.
  `borderSpacing` and `zIndex` blend, as the table above says. A transition of an inherited
  property that is unset (`borderSpacing`, `borderCollapse`, `captionSide`, `emptyCells`,
  `pointerEvents`, `visibility`, `textUnderlineOffset`, a unitless `lineHeight`) starts from
  the value the element inherits, which is the initial one when no ancestor sets it.
- **Timing functions.** `linear`, `ease`, `ease-in`, `ease-out`, `ease-in-out`,
  `cubic-bezier()` (it may overshoot), `steps(n, jump-start | jump-end |
  jump-none | jump-both | start | end)`, `step-start`, `step-end` and `linear()`
  stop lists. `motion` accepts the same strings as `ease`
- **What starts one.** Each frame the element's style, with the state styles that
  apply folded in, is compared with the previous frame's. A changed value starts a
  transition when its duration plus delay is above zero, using the `transition*`
  of the style after the change, so a change that also adds the transition (or a
  duration) runs. The first style an
  element is drawn with never transitions: not one given in a later batch before
  the first frame, and not one an element has when it is inserted, whether it was
  created detached or removed and put back (a browser gives an element outside the
  document no computed style). A property that is unset starts from its
  CSS computed value: the initial one (`opacity` 1, padding `0`, `boxShadow`
  none, `backgroundColor` transparent) or the inherited one (`color` is the
  parent's colour, so `color` unset to `color: 'blue'` runs from it, and a
  `color` dropped runs back to it). One whose computed value is a keyword CSS
  does not blend with a number, length or colour changes instantly: an unset
  `aspectRatio` (`auto`), `lineHeight` (`normal`), `scrollbarWidth` and an unset `width`.
  An unset `top`, `right`, `bottom`, `left` or `flexBasis` is `auto`, and a margin
  `auto`, which is discrete against a length: it changes instantly unless the
  transition has `transition-behavior: allow-discrete`, and then flips at the halfway
  point. An unset border or outline width is `medium` (or a `border` shorthand's width)
  whatever the style is, so a `borderStyle` that appears starts no `border-width`
  transition. `fontSize`
  and `fontWeight` are inherited too, and so are `textUnderlineOffset`, `visibility`, `pointerEvents`,
  `borderSpacing` and the other table properties and a unitless `lineHeight`: an unset one runs
  from the parent's computed value. `zIndex` is not animatable
- **Lengths.** Lengths blend as a px part and a percentage part, whatever unit
  they are written in (the Lengths paragraph of [Targets and timing](#targets-and-timing)): `px` to `%`, `em`,
  `rem`, the viewport units and `calc()` all transition, from and to each other.
  A `width`, `height`, `minWidth`, `minHeight`, `maxWidth`, `maxHeight`, `top`,
  `right`, `bottom`, `left`, margin, padding or `flexBasis` resolves the
  percentage against the parent's content box (the window's content size for a
  root), along the axis CSS uses: the width for `left`, `right`, every margin and
  padding side, the height for `top` and `bottom`, and for `flexBasis` the main
  axis of the flex container. It follows the parent while it runs and settles on
  the literal target unit
- **`auto` sizes.** As in a browser, a change between a length and `auto` is
  discrete unless `interpolateSize: 'allow-keywords'` is set on the element or an
  ancestor (it inherits, default `'numeric-only'`). That covers `height` and
  `width` to or from `auto` or unset, and an unset `minHeight` / `maxHeight` (CSS
  computes them to `auto` / `none`). With it set, the transition starts from the
  laid-out size and runs to the content's size, follows the content while it
  grows, and hands back to `auto` at the end. Its clock starts at the style
  change, not at the frame that has the measurement. A `width` that animates costs an
  extra layout per frame (see [Intrinsic widths](#intrinsic-widths)). `motion`
  animates to `height: 'auto'` and `width: 'auto'` whatever `interpolateSize` is,
  since that is Framer's behaviour
- **Multi-value shorthands.** `padding: '4px 8px'`, `gap: '4px 8px'`,
  `borderRadius: '10px / 20px'` and the other shorthands of
  [Targets and timing](#targets-and-timing) transition per side, axis or corner, in
  CSS transitions and in keyframes
- **Interrupts.** A change mid-flight starts from the visible value, not the old
  target. Returning to where the transition began shortens the way back in
  proportion, as CSS specifies. Changing `transition*` does not touch a running
  transition, but dropping its property from `transitionProperty` cancels it. A
  negative delay starts part-way through
- **State styles.** `hover`, `active`, `focusVisible`, `groupHover`,
  `groupActive`, `groupFocusWithin`, `hasHover`, `hasActive`, `hasFocus`, `hasFocusVisible`, `disabled`,
  `enabled`, `hasDisabled` and `hasEnabled` are folded
  into the style that is compared, so they animate in and out. A `transition` set inside `hover` is the one used while entering hover; the
  base one is used leaving it. An
  element that declares a transition has its state styles applied by Ghia instead
  of GPUI's per-element refinements, so they show one frame after the pointer
  moves. Elements without a transition behave as before
- **`display: none`.** An element that is not rendered has no transitions: going
  `display: none` cancels the running ones (`onTransitionCancel`), for its
  descendants too, and a style changed while it is hidden does not transition when
  it shows again, as in a browser. The exception is a `display` transition with
  `allow-discrete` going to `none`: the element and its descendants stay rendered
  until it ends. Going from `none` has no transition, and so no events, because
  nothing was rendered to start from; there is no `@starting-style`, and
  `motion`'s `initial` is the way to animate an element in
- **`motion`.** A property `animate` names belongs to `motion` and is not
  transitioned
- **CSS animations.** A property a running [CSS animation](#css-animations)
  drives, or fills with `forwards` / `both`, starts no transition when its
  declared value changes: the value before the change and the one after it are
  both the animated one. When the animation ends the declared value shows, with
  no transition from what the animation showed, and a change declared after it
  ended transitions as usual. A transition already running on the property when
  the animation starts keeps beating it, and a declared change cancels it
- **Events.** `onTransitionRun`, `onTransitionStart` (after the delay),
  `onTransitionEnd` and `onTransitionCancel` carry `propertyName` (`"width"`,
  `"background-color"`), `elapsedTime` in seconds and `pseudoElement: ""`. They
  bubble like the DOM (`target` is the transitioning element) and cannot be
  cancelled; `onTransitionEndCapture` and the other `…Capture` props listen in the
  capture phase. The events of one time come in
  Chrome's order: a transition's start follows its own run, and ends come by
  their time. Transitions on [SVG properties](#css-keyframes-on-svg-properties)
  fire the same events

### CSS animations

`animation` and its longhands take CSS syntax, as in a DOM inline style. Declare the
keyframes with a [stylesheet `@keyframes` rule](#stylesheets), or from script with `defineKeyframes`. The
animation runs natively either way, with no React render per frame.

```tsx
import { defineKeyframes } from '@ghia/react' // or '@ghia/solid'

defineKeyframes('pulse', {
  from: { opacity: 1 },
  '50%': { opacity: 0.4, animationTimingFunction: 'ease-in-out' },
  to: { opacity: 1 },
})

<div
  style={{
    width: 120,
    height: 8,
    backgroundColor: '#89b4fa',
    animation: 'pulse 1.2s linear infinite',
  }}
  onAnimationIteration={(event) => console.log(event.animationName)}
/>
```

- **`defineKeyframes(name, frames)`.** Keys are `from`, `to`, a percentage
  (`'50%'`) or a comma list (`'0%, 50%'`). Values are the properties `motion` can
  animate (see [Targets and timing](#targets-and-timing)), each with a single
  value (and the [SVG properties](#css-keyframes-on-svg-properties), for
  `<svg>` and the shapes in it), plus `animationTimingFunction`, which eases from that keyframe to the
  next. Blocks at the same offset merge, the later key winning. A property a
  definition leaves out of `from` or `to` starts or ends at the element's own
  value, as in CSS, and that value is read every frame, so it follows the
  declared style as it changes. Redefining a name changes the animations already running on
  it from the next frame, and they keep their start time, iteration, direction
  and fill. A bad definition throws from `defineKeyframes` and keeps the earlier
  one. A name that a stylesheet also defines with `@keyframes` takes the
  stylesheet's keyframes, as the document's own rule does on the web: a
  `defineKeyframes` of that name is kept and shows again when the stylesheets stop defining it
- **One registry for the process.** `@keyframes` is document-global, so a
  definition reaches every window and test root, including ones created later.
  Define keyframes once at module scope
- **Properties.** `animation` is a comma list of `<name> <duration> <timing
  function> <delay> <iteration count> <direction> <fill mode> <play state>` in any
  order: the first time is the duration, the second the delay. `animationName`,
  `animationDuration`, `animationTimingFunction`, `animationDelay`,
  `animationIterationCount`, `animationDirection`, `animationFillMode` and
  `animationPlayState` win over the shorthand when written after it, and shorter lists repeat to the
  length of `animationName`. The timing functions are the ones
  [CSS transitions](#css-transitions) take. An invalid value drops the
  declaration. A name with no keyframes animates nothing, as in a browser
- **Behaviour.** CSS Animations Level 1: `infinite` and fractional iteration
  counts, `reverse`, `alternate` and `alternate-reverse`, `backwards` / `forwards`
  / `both` fill, `paused` (freezes where it is and resumes from there), a negative
  delay that starts part-way through, and a restart when `animationName` changes
- **State styles.** `hover`, `active`, `focusVisible`, `groupHover`,
  `groupActive`, `groupFocusWithin`, `hasHover`, `hasActive`, `hasFocus`, `hasFocusVisible`, `disabled`,
  `enabled`, `hasDisabled` and `hasEnabled` may declare
  `animation`. It starts when the state applies and is
  cancelled when it ends
- **`display: none`.** Going `display: none` cancels the element's animations and
  those of its descendants, and they start over when it shows again
- **Cascade.** Animations win over the element's style, its state styles and
  `motion`, as animations do over normal declarations in CSS. A running CSS
  transition wins over an animation on the same property, as in CSS Cascade 4:
  the animation shows through again when the transition ends
- **Events.** `onAnimationStart` (after the delay), `onAnimationIteration` (each
  iteration after the first, not at the end), `onAnimationEnd` and
  `onAnimationCancel` carry `animationName`, `elapsedTime` in seconds and
  `pseudoElement: ""`. `onAnimationCancel` fires when the animation is removed or
  its name changes before it ended; one that ran out before that frame ends
  (`onAnimationEnd`) and is not cancelled. They
  bubble like the DOM (`target` is the animating element) and cannot be
  cancelled; each has an `on…Capture` twin

Differences from a browser:

- A missing `from` or `to` of a style whose own value Ghia cannot read from
  the element's style (an inherited one such as `fontSize`) holds the nearest
  keyframe instead of using the computed value
- A property the keyframes name counts as driven by the animation for as long as
  it runs or fills, so a declared change on it starts no transition even where
  the animation cannot produce a value for it (it waits for layout)
- Only the properties `motion` can animate are animatable, so discrete properties
  such as `display` cannot be keyframed. The SVG properties
  CSS animates are, on [SVG shapes](#css-keyframes-on-svg-properties)
- `animation-composition`, `animation-timeline` and `animation-range` are not
  supported
- `animation-duration: auto` is `0s`
- A size keyframe against `auto` (or an unset size) is discrete unless
  `interpolateSize: 'allow-keywords'` applies, as for transitions
- A keyframe length written with `em`, `rem`, `vw`, `calc()` or a mix of a length
  and a `%` is an error that names the property, as for `motion`

#### Web Animations

`element.getAnimations()` on a ref returns the element's running CSS transitions,
then its CSS animations, as `CSSTransition` and `CSSAnimation` objects, then the
[animations of `motion`](#animations-of-motion) that Motion hands to the browser.
A transition is listed in the order of the style changes that started them, then by
property name; animations in the order of `animation-name`. An animation is listed
while it is before or in its active phase, running back from its end, or held by
a fill (`forwards`, `both`): one that is paused at the end of its effect without a
fill is not listed, as in Chrome. The same object stands for the same run on every
call.

```tsx
const [animation] = ref.current.getAnimations()
animation.pause()
animation.currentTime = 250 // the next frame paints it
await animation.finished // resolves with the animation
```

- **Members.** `pause()`, `play()`, `cancel()`, `finish()`, `reverse()`,
  `updatePlaybackRate(rate)`, `currentTime` (milliseconds, read and set, `null` when
  idle), `startTime` (read and set), `playbackRate` (read and set, negative allowed),
  `playState` (`idle`, `running`, `paused`, `finished`), `pending`, `ready`,
  `finished`, `effect`, `timeline`, `onfinish`, `oncancel` and the `finish` and
  `cancel` events (an `Animation` is an event target), `animationName` on a
  `CSSAnimation` and `transitionProperty` (`background-color`) on a `CSSTransition`
- **Time.** `currentTime` is 0 at the start whatever the delay, which lives inside
  the effect, and reads the time of the last frame. Setting it seeks at once.
  `pause()` and `play()` wait for the next drawn frame, as in Chrome: `pending` is
  true and `ready` resolves then, and `play()` continues from the paused time and
  starts a finished animation over (from the end when the rate is negative).
  `reverse()` flips the rate at the next frame, `updatePlaybackRate()` changes it at
  the next frame for a running animation and at once for the others, and `finish()`
  goes to the end (it throws an `InvalidStateError` for a rate of 0 or an
  animation that never ends). After `pause()` or `play()`, `animationPlayState`
  changes are ignored
- **Timeline.** `animation.timeline` is a `DocumentTimeline` whose `currentTime` is
  milliseconds on the window's clock at the last frame. `startTime` and the
  `timelineTime` of the events are on it. There is no `document.timeline`, and the
  absolute number is not Chrome's: compare differences
- **Events and promises.** `finish` and `cancel` events and the `ready` and
  `finished` promises come in Chrome's order. `finished` resolves with the
  animation and is a new promise once the animation leaves `finished` again.
  Cancelling (`cancel()`, the name leaves `animation`, a transition is replaced, the
  element goes) rejects the promise that was held with an `AbortError` and leaves the
  animation `idle`
- **A finished transition** keeps `playState: 'finished'` and its end as
  `currentTime`, and drops out of `getAnimations()`, as in Chrome. It can be
  played, paused, sought and given a rate again until the style moves off its end
  value, which cancels it (`idle`). One run back to its start at a negative rate
  stays `finished` and listed, showing the value it started from, until the style
  changes
- **A cancelled animation plays again.** One the style cancelled (the name left
  `animation`, the property is no longer transitioned or has a new target) or that
  `cancel()` took back is idle and out of `getAnimations()`, and `play()`, a seek or
  `finish()` runs it again as in Chrome, whatever the style says, for as long as your
  code holds the object; letting go of it frees what Ghia kept
- **`effect`.** A `KeyframeEffect` with `target`, `getKeyframes()` (the keyframes
  with computed values, the implicit 0% and 100% ones Chrome adds, and each
  keyframe's easing; a transition's start and end), `getTiming()`,
  `getComputedTiming()` and `updateTiming()`, which also works on a transition
  (`endDelay`, `iterationStart`, `iterations`, `direction` and `fill` play) and
  stays set against a later style. Values are written as Chrome writes them:
  transforms with the functions they were written with, colours in the space they
  were written in, shadows, SVG lengths, dash lists and paths. The effect cannot
  be made with `new KeyframeEffect()` or replaced (`element.animate()` makes one
  with its animation), and there is no `setKeyframes()`, `composite` or
  `pseudoElement`
- **`getAnimations({ subtree: true })` and `document.getAnimations()`.** The
  animations of the element and everything below it, or of every window, in
  Chrome's order: every transition then every animation, each in document order of
  the elements. `document` comes from `@ghia/react` or `@ghia/solid`
  ([`window` and `document`](#window-and-document))
- **Classes.** `Animation`, `CSSAnimation`, `CSSTransition`, `KeyframeEffect` and
  `DocumentTimeline` are exported from `@ghia/react` and `@ghia/solid`, and are
  globals where the runtime has none (not on the browser build, which has the
  browser's), so `effect instanceof KeyframeEffect`, which `@dnd-kit/dom` asks of
  every animation of the dragged element, holds. `new` on any of them throws
  `TypeError: Illegal constructor`. `replaceState`, `persist()`,
  `commitStyles()` and `onremove` do not exist, and `animation-composition` is
  not supported ([deviations](./fork/deviations.md#motion))

##### `element.animate()`

`element.animate(keyframes, options)` starts an animation of the element and returns
its `Animation`, as in the Web Animations API. An element that has no native element yet, one made by code and not inserted or one released after its removal, throws: [deviations](fork/deviations.md#dom-building-from-code). It is how `@dnd-kit/dom` moves a
dropped item, and it runs unchanged:

```tsx
const animation = ref.current.animate(
  { translate: ["0px 0px", "100px 0px"] },
  { duration: 200, easing: "ease-out", fill: "forwards" },
)
await animation.finished
```

- **Keyframes.** An array of objects with `offset`, `easing` and the properties
  (`[{ opacity: 0 }, { offset: 0.8, opacity: 1 }, { opacity: 0.5 }]`), or one
  object with a value or an array of values for each property (`{ translate:
  [from, to] }`, `{ opacity: 0.5 }` animates from what the element has to `0.5`),
  with `offset` and `easing` as a value or an array. Names are camelCase
  (`backgroundColor`), values strings as in CSS (a number is read as its text: it
  is an `opacity`, and for a length it is read as `style` reads it, in px, where
  Chrome ignores it). Offsets left out are spread evenly. A property
  Ghia does not animate, and a value that does not read for its property, is left
  out as a browser leaves it out. A wrong offset (outside 0 to 1, or not
  ascending) or easing, or no object, throws a `TypeError`. Keyframes at one
  offset merge, the later value winning; a missing 0% or 100% is what the element
  has without the animation, as for `@keyframes`.
- **Options.** A number is the `duration` in milliseconds; an object takes
  `delay`, `endDelay`, `duration` (a number or `"auto"`), `iterations` (`Infinity`
  repeats for ever), `iterationStart`, `direction`, `fill` (`"auto"` is `"none"`),
  `easing` and `id`. A negative `duration`, a negative or `NaN` `iterations` or a
  negative `iterationStart` throws a `TypeError`. `composite` and `pseudoElement`
  are ignored: only `replace` is built.
- **What it is.** A plain `Animation` (not a `CSSAnimation`), with an effect whose
  `target` is the element, and every member of the [list above](#web-animations):
  `pause()`, `finish()`, `cancel()` (which rejects `finished` with an
  `AbortError` and removes the effect), `reverse()`, `currentTime`, `playbackRate`,
  `ready`, `finished`, `onfinish`, `oncancel`, `effect.getKeyframes()`,
  `getTiming()` and `updateTiming()`. `id` is the `id` option. It plays from the next
  frame (`pending` until then) and no style owns it: a change of `animation` or
  `transition` leaves it alone, and neither `display: none` nor removing the element
  cancels it. A removed element's animation goes on with the clock against the
  element, and `finished` resolves on time (never with an `AbortError`). As in
  Chrome, the element lists nothing while it is out of the tree (`getAnimations()`
  is `[]`, and `document.getAnimations()` does not have it either), and if it is
  inserted again the animation is still animating, where the clock took it, or lists
  again as finished if a `fill` holds its effect. As in Chrome, where the timeline holds a
  running or paused animation, an infinite or paused `element.animate()` on a removed
  element keeps running and keeps its element and its native state until it is
  cancelled: cancel it when you drop the element. One that is finished with a `fill`
  is held by its element, so an element inserted again lists it; a finished one with no
  `fill` and a cancelled one are held only while JS holds them, and until
  the `finish` or `cancel` event they owe is told, which an app that dropped the
  animation still gets. Its CSS animations and transitions do end
  with the removal, as in CSS. `element.animate()` on an element that is not in the
  tree throws, where Chrome animates it ([deviations](fork/deviations.md#motion)).
- **`getKeyframes()`** answers at once, before any frame. `offset` is `null` for a
  keyframe that was given none (`computedOffset` is its place), values are written
  as `getKeyframes()` writes a CSS animation's: a `translate` of `0px 0px` is `0px`
  and its `0px` depth is left out, as CSS serializes it. A transition that was
  retargeted while it ran (the `translate` dnd-kit moves a sortable item with)
  gives the value it was at as its start, in `translate3d()`, `scale3d()` and
  the other 3D functions as it needs.
- **How it shows.** Sampled and interpolated as `@keyframes` are, by the same
  engine: the property table of CSS animations, the same easing parser, the same
  timing model. The animations of scripts play above the CSS animations of the
  style, in the order they were made, and `getAnimations()` lists them after the
  style's animations, also in that order. An element that is a unit with a running
  animation is rebuilt every frame as it is for a CSS animation.
- **Held and released.** An animation that finished with no fill is no longer in
  `getAnimations()`; Ghia keeps its run only while your code holds the object (or
  it plays again with `play()`), so an app that lets go of it frees it. One a `fill`
  holds stays listed, as in Chrome, until it is cancelled.
- **Not built.** `composite: "add"` and `"accumulate"`, `commitStyles()`, `persist()`,
  `document.timeline`, and `new KeyframeEffect()` / `new Animation()`
  ([deviations](./fork/deviations.md#motion)).

##### Animations of `motion`

Motion 14.1.0 hands some of what it animates to the browser's Web Animations, and
`getAnimations()` lists the same where Ghia runs them: the `opacity` and
`backgroundColor` of a `motion` component, and a `color`, `outlineColor`, SVG `fill`
or `stroke` whose keyframe is in a syntax only the browser reads (`oklch()`,
`color-mix()`), unless the transition has `repeatDelay`, `repeatType: 'mirror'` or
a `damping` of 0. They are plain `Animation`s with Motion's effect (delay, iterations,
`fill: 'both'`, the easing, a spring as a `linear()` easing), listed from the first
drawn frame and delisted when they finish, are replaced or their element goes. The
other keys and standalone motion values are JavaScript in Motion and are not listed.

Every member above works on them as it does on the one Motion makes: the value on
screen follows the animation, `finish()` completes the motion, `cancel()` shows the
value it started from and the motion never completes (`onMotionComplete` does not
fire), `pause()` stops asking for frames, `currentTime`, `playbackRate`,
`updateTiming()` and `startTime` move it, and a cancelled or finished one plays again
with `play()`. A `motion` with no `transition` runs Motion's default for each key
(see [Targets and timing](#targets-and-timing)).

> **Note: the default text color is black, not white.** Text in an element with no `color` of its own or from an ancestor paints black under the default light `colorScheme`, which is invisible on a dark background. `color` inherits like CSS, so set it on the element that holds the text or on a parent `<div>`, and every string in that subtree takes it (see [`colorScheme`](#colors)).

### Universal style

A theme cross-fade needs `transition: 'background-color 300ms, color 300ms'` on
every element, and nothing in your tree owns every element. `<UniversalStyle>` is
the CSS `* { ... }` rule: a style layer under the own style of every element.

```tsx
import { UniversalStyle } from '@ghia/react' // or '@ghia/solid'

<UniversalStyle style={{ transition: 'background-color 300ms, color 300ms' }} />
```

It renders nothing, applies while it is mounted and follows its `style` prop. Put
it anywhere in the tree (the layer is the window's, not its subtree's). The same
layer is `setUniversalStyle(style | null)` on the mutation queue, for code that
does not use a component.

- **Lowest precedence.** An element's own style and its state styles win
  property by property, and it is above only the default style of an
  [HTML tag](#html-tags) (a `<p>` margin or a `<button>` border it sets wins over
  the tag's). Shorthands and longhands interplay as they do for
  `hover` over its base: an own `padding` replaces a universal `paddingTop`, an
  own `transition` replaces the universal one, and a colour, filter or other CSS
  string that is invalid in the element's own style falls through to the layer's
- **Every element.** Including ones mounted later and ones that never set a
  `style`. A string child is a text node, not an element, and gets nothing; the element
  holding it does
- **State refinements.** The layer may carry `hover`, `active`, `focusVisible`,
  `focusWithin`, `groupHover`, `groupActive`, `groupFocusWithin`, `hasHover`, `hasActive`, `hasFocus`,
  `hasFocusVisible`, `disabled`, `enabled`, `hasDisabled` and `hasEnabled`, like `*:hover`. Where the element declares the same refinement the two merge, the
  element's winning per property; where only one does, that one is used
- **Not inherited.** It is a declaration on each element, as `* {}` is, so a
  property that does not inherit does not start to
- **Stacking.** Several `<UniversalStyle>` at once are spread over each other in
  mount order, top-level properties only: a later one replaces a shared
  property, and a nested `hover` object whole. A property a later one sets again
  goes after the earlier layers' keys, so its `paddingLeft` beats an earlier
  `padding`, and its `padding` an earlier `paddingLeft`. Unmounting one leaves the others
- **One restyle.** A change of the layer restyles every element once, in one
  frame, with no per-element JavaScript. The result is the same as having set
  every element's style to its new combined one
- **Validation.** The style is read exactly like `style` on an element. An
  invalid declaration is dropped and the layer keeps the rest; a layer that is not
  a JSON object rejects the batch it is in and nothing changes

The CSS transition rules hold, which is what makes the cross-fade work. With the
layer's `transition` in place, an element whose `light-dark()` colour flips with
`colorScheme` or the window's appearance (`renderer.setAppearance`) fades,
though it never declared a transition. A layer that adds the `transition` and
moves a colour in the same change runs it, as a style that does so would.

```tsx
<UniversalStyle style={{ transition: 'background-color 300ms, color 300ms' }} />
<div style={{ colorScheme: 'light dark', backgroundColor: 'light-dark(#fff, #111)' }}>
  <div>Fades when the appearance flips</div>
</div>
```

Costs and limits ([deviations](./fork/deviations.md#paint-and-transforms)):

- A layer with a `transition` makes every element track transitions, which costs
  a little per element per frame. Name the properties as above instead of `all`
- It is one layer. There are no selectors, no specificity and no cascade between
  rules (a [stylesheet](#stylesheets) has them), so it cannot say "every `<span>`" or "every child of a card"
- An element that had no style when the layer first gave it a `transition` has
  no earlier style to fade from, so a colour the same change gives it appears at
  once. Later changes fade

## Stylesheets

Ghia matches CSS rules against the tree natively, so a library that injects a stylesheet works unchanged: `@dnd-kit/dom` styles a dragged item with `[data-dnd-dragging]` rules it adds as a constructed sheet. A rule's declarations take part in the cascade with the element's `style` prop and go through the same parser, so everything under [Supported Styles](#supported-styles) is available in a sheet, `var()` included.

There are two ways to add a sheet, and any number of each:

- **A `<style>` element** (`<style>{css}</style>` in Solid and React): its text children are the CSS. It takes part while it is connected to the root, in tree order, follows changes to its text and stops applying when it is removed. It is `display: none` and never drawn. Its `media`, `type`, `disabled` and `nonce` attributes are not read.
- **A constructed sheet**: `new CSSStyleSheet()`, then put it in `document.adoptedStyleSheets`. Constructed sheets come after every `<style>` element in the cascade, in the order of the adopted list.

```ts
const sheet = new CSSStyleSheet()
sheet.replaceSync(`
  .card { padding: 8px; border-radius: 6px }
  .card[data-selected] { outline: 2px solid var(--accent) }
`)
document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet]
```

### CSS imports

In a Vite app, a bare `import './app.css'` adds the file as a stylesheet, as it does on the web. It works for every language Vite compiles (`.scss`, `.less`, `.styl`), runs PostCSS and takes `@import` through Vite. `url()` is Vite's too, but only a font loads: every font `url()` becomes a `data:` URL, in `ghia dev` and in `ghia build`, and any other `url()` stays as Vite writes it (in a build a data URL under `build.assetsInlineLimit`, otherwise a path nothing serves) and does not load. A CSS module (`import styles from './card.module.css'`) gives its class map and adds its rules the same way.

Each imported file is one `<style>` in the `<head>` of every window's document, like each Electron window loading the page's CSS. It comes before the `<style>` elements an app renders in its body and before constructed sheets, and files keep the order they were first imported in.

- **`ghia dev`:** an edit to the file updates its `<style>` in place, with no re-run of the entry and no loss of state. Editing a CSS module re-runs the modules that import it, since they read its class map. When a hot-accepted module drops a CSS import, its sheet is removed without the entry running again, and it comes back if the import returns. A full reload re-runs the entry and drops the sheets it no longer imports.
- **`ghia build`:** the CSS is turned into code in the bundle (a call at the top of the chunk that imports it, on a line of its own, with the source map shifted to match), so the build writes no `.css` file and the lines of a source map stay valid. Other imported assets (an image past `build.assetsInlineLimit`) are now written to `dist/assets` like any Vite build, but nothing in Ghia serves their `/assets/...` URLs.
- **`?inline`, `?raw` and `?url`** behave as they do in Vite: the text, the text of the file, and the URL, with nothing added to the windows. A `?url` CSS file is written to `dist/assets`.
- **Import the CSS statically.** A sheet only reached through `import("./x.css")` is not applied by a build, and the build fails naming the file rather than dropping it ([deviations](./fork/deviations.md#stylesheets)). The same error stops a build with `build.cssCodeSplit: false`, and a plugin that writes a `.css` file into the output directory itself (the build names the file and says to import a CSS file, so that the plugin appends to it).

In `ghia dev`, a plugin that transforms CSS must come before `ghia()` in `plugins` (or be `enforce: "pre"`) for its output to reach the sheet; a build reads the final CSS asset, so its order does not matter.

**vitest** has no `ghia` environment, so a bare CSS import applies nothing in a component test. Render the CSS as on the web: `import css from './app.css?inline'` and `<style>{css}</style>` in the test's tree.

StyleX works unchanged in a build when the app imports a CSS file: StyleX appends its rules to that file's CSS asset, as it does on the web, and the build turns the asset into code. Under `ghia dev`, StyleX's runtime fetches `/virtual:stylex.css` and listens for `stylex:css-update`, and both now reach it through the [dev origin](./fork/web-renderer.md#dev-origin). The runtime writes a `<style id="__stylex_virtual__">` into `document.head`, which accepts it before the first `render()` ([deviations](./fork/deviations.md#dom-building-from-code)) and keeps it when the root mounts, so StyleX's dev mode works unchanged under `ghia dev`, whether the entry renders at once or awaits first, and an edit of a StyleX file updates it.

### `CSSStyleSheet`

`CSSStyleSheet`, `CSSRule`, `CSSStyleRule`, `CSSMediaRule`, `CSSSupportsRule`, `MediaList` and `CSSRuleList` are exported by `@ghia/native/host` and installed as globals where the runtime has none (not on the browser build, which has the browser's).

| Member | |
|---|---|
| `new CSSStyleSheet(options?)` | `options.disabled` starts the sheet disabled; `baseURL` and `media` are accepted and ignored. |
| `replaceSync(text)` | Replaces every rule. `@import` rules are left out, as the spec says of a constructed sheet. |
| `replace(text)` | The same one microtask later; resolves with the sheet. |
| `insertRule(rule, index = 0)` | Puts one rule at `index` and returns the index. Throws a `DOMException` named `SyntaxError` unless the text is exactly one rule (or is an `@import`), and `IndexSizeError` when `index` is past the end. |
| `deleteRule(index)` | Throws `IndexSizeError` for an index that is not a rule. |
| `cssRules` | A live, read-only, array-like list: `length`, `item(i)`, index access and iteration. Each entry is a `CSSRule` with `cssText`, `type` (`1` for a style rule, `4` `@media`, `5` `@font-face`, `7` `@keyframes`, `12` `@supports`, `3` `@import`, `0` for the others, `@layer` and `@container` included), `parentRule` (the enclosing `@media` or `@supports`, else `null`) and `parentStyleSheet`; a style rule is a `CSSStyleRule` and has `selectorText` and `style`, a `CSSStyleDeclaration` of its declarations (changing it changes that declaration only: `cssText` and what is drawn stay as written); an `@media` is a `CSSMediaRule` (`media.mediaText`, `conditionText`, `media.length`, `media.item(i)`) and an `@supports` a `CSSSupportsRule` (`conditionText`), each with the rules between its braces as `cssRules` (read-only: `insertRule` and `deleteRule` of a grouping rule are not there). |
| `disabled` | A disabled sheet does not apply, adopted or not. |
| `ownerNode`, `ownerRule`, `parentStyleSheet`, `href`, `title` | `null`, except `ownerNode` on a sheet of a [parsed document](#html-parsing-and-serialization), which is its `<style>` element. `type` is `"text/css"`. |

Native parses the sheet, so JS keeps only the text of each rule to answer `cssRules`. `cssText` is the rule as it was written, comments inside it included, not a re-serialization, and a rule with a selector native rejects is still listed. Every change sends the whole sheet to native, once per flush of the queue however many changes came before (1000 `insertRule` calls in one tick are one op). There is no `CSSGroupingRule` base class, no `CSSLayerBlockRule` and no `CSSContainerRule`, and `CSSStyleRule.style` is read-only in effect; see [deviations](./fork/deviations.md#stylesheets).

### `document.adoptedStyleSheets`

An observable array of `CSSStyleSheet`: assigning the property, assigning an index or `length`, and `push`, `pop`, `shift`, `unshift`, `splice`, `sort`, `reverse`, `fill` and `copyWithin` all take effect, and a value that is not a `CSSStyleSheet` throws a `TypeError` before anything changes. Only the last index can be deleted, so the array has no holes. A sheet listed twice counts once, at its last place. It is one array for each document: a window applies the sheets its own document adopted, and the global `document` is the first window's, so a sheet adopted there does not reach a second window (adopt it in that window's `documentOf(renderer)`). A sheet that leaves the list is gone from native, and comes back with its current text when it is adopted again.

### `@font-face`

A sheet registers a face with the window's text system, so `fontFamily` resolves to it as the [`fonts` window option](#custom-fonts) makes a file resolve, under the name the rule gives instead of the one the file declares:

```css
@font-face {
  font-family: "Brand";
  src: url("data:font/ttf;base64,...") format("truetype"), local("Helvetica Neue");
  font-weight: 400;
  font-style: normal;
}
```

The rule stands where `@keyframes` and `@property` do (the top of a sheet, `@layer`, `@media` and `@supports`) and holds under their conditions: a face inside a `@media` query is registered while the query holds. It takes `font-family` (a name or a string, not a generic family), `src`, `font-weight`, `font-style`, `font-stretch` (`font-width`), `unicode-range` and `font-display`. `font-weight` takes `normal`, `bold`, `auto` or a number, or two of them as a range. A `src` item with a `tech()` that names anything but `variations` or `features-opentype` is skipped. A rule with no valid `font-family` or no valid `src` is dropped and logged with the reason; a descriptor that is not valid keeps its initial value. Of two rules with the same descriptors the later one wins, as for `@keyframes`.

`src` is a list tried in order; the first source that loads is the face. A source is:

- `url(...)`, read as an [`<img>` `src`](#img) is (and a `url()` in a `background`): an absolute path, a path relative to the process's working directory (there is no document base URL), a `file://` URL or a `data:` URL. A `format()` hint other than `truetype`, `opentype`, `collection`, `woff`, `woff2` and their `-variations` forms (`truetype-variations`, `opentype-variations`, `woff-variations`, `woff2-variations`) skips the source without reading it. The file has to be TrueType, OpenType, WOFF or WOFF2 (`.ttf`, `.otf`, `.ttc`, `.woff`, `.woff2`), with the family, full and PostScript names GPUI needs, as `registerFont()` asks; a broken or nameless file is skipped and logged, and the next source is tried. `http:` and `https:` addresses are not fetched, which is logged too.
- `local(name)`: the installed font family of that name.

A Vite app gets this from a CSS import: `import css from './app.css?inline'` gives the text of the file with each `url()` rewritten by Vite, and `ghia()` makes every font in one (`.ttf`, `.otf`, `.ttc`, `.woff`, `.woff2`) a `data:` URL, in `ghia dev` and in `ghia build`, whatever its size (a build would otherwise emit `/assets/name-hash.ttf`, and the dev server answers `/src/name.ttf`, and the document has no base URL that either resolves against). Put the text in a `<style>` element, or a constructed sheet. A bare `import './app.css'` applies the file as a stylesheet ([CSS imports](#css-imports)). Set `build.assetsInlineLimit` on the `ghia` environment to take over the inlining of the build.

Faces are loaded synchronously in the frame that first builds with the rule, and text that names the family is laid out again when the face is there, also when the rule arrives or goes after the text. `font-weight`, `font-style` and `font-stretch` do not select among faces yourself: GPUI matches the weight and style of the files registered under one family name, so give the faces of one family files whose own family names agree. What differs from CSS is in [deviations](./fork/deviations.md#stylesheets).

### What matches

| | Supported |
|---|---|
| Simple selectors | type (`div`), universal (`*`), `.class`, `#id`, `[attr]`, `[attr=v]`, `[attr~=v]`, `[attr\|=v]`, `[attr^=v]`, `[attr$=v]`, `[attr*=v]`, with the `i` and `s` flags |
| Combinators | descendant, `>`, `+`, `~` |
| Pseudo-classes | `:hover`, `:active`, `:focus`, `:focus-visible` and `:focus-within` (as the state blocks of the element, see [State pseudo-classes](#state-pseudo-classes)), the tree-state ones (below), `:is()` and `:where()` (forgiving lists, `:where` has no specificity), `:not()` (a selector list), `:root` (the `<html>` of the window), `:host` (never matches: there are no shadow roots), and the structural ones: `:first-child`, `:last-child`, `:only-child`, `:nth-child(An+B)`, `:nth-last-child(An+B)`, `:first-of-type`, `:last-of-type`, `:only-of-type`, `:nth-of-type(An+B)`, `:nth-last-of-type(An+B)` (an HTML type compares without case, an SVG one as written) and `:empty` (whitespace is text, an empty text node is not). They count the element children of the parent; a text node is not one; the root element is its own first, last and only child. They work in any compound and inside `:is()`, `:where()` and `:not()`, and restyle the siblings a child coming, going or moving changes. `:has(<relative selector list>)` (`:has(> img)`, `:has(+ p)`, `:has(~ .x)`, `:has(.err)`, `:has(input:checked)`, `:has(> a > b, .c)`) matches an element that has something the arguments match, going down from it by the leading combinator (none is a descendant). It works in any compound and inside `:is()`, `:where()` and `:not()`, counts as its most specific argument, and restyles the elements a change below, after or around it can change: `.card:has(.err) .title`, `.btn:has(> svg)`, `h1:has(+ p)`. It is not forgiving (one invalid argument drops the rule), does not nest, and takes no pointer or focus state (`:has(:hover)` is invalid: see [deviations](./fork/deviations.md#stylesheets) and the style [`hasHover`](#relational-state-has) states) |
| Pseudo-elements | `::before` and `::after` (and `:before`, `:after`) at the end of a selector (`.card::before`, `.btn:hover::after`, `.card:hover .icon::after`, `::before` alone is `*::before`): they match the element's generated box, cascade like an element's rules (specificity counts the pseudo-element as a type, layers, `!important`, `@media`), take no inline style and are read by `getComputedStyle(element, "::before")` (a rule that declares no `content`, like Tailwind's `*, ::before, ::after { ... }`, makes no box and costs no element anything, and is read when asked), with `content` (below), and are drawn: the box is the first (`::before`) or the last (`::after`) child of its element, laid out as any child is (inline in the element's paragraph by default, or a block, an inline-block, a flex or grid item with `order`, or a `position: absolute` overlay with `content: ""`), restyled by the states of the element (`.btn:hover::before`), and part of the element for the pointer (`elementFromPoint`, the target of an event, `:hover`); its text is not selected, copied or found, and a box has no transition or animation ([deviations](./fork/deviations.md#stylesheets)). `::before:hover` and anything after a pseudo-element is invalid. Every other pseudo-element parses and never matches |
| Nesting | nested rules with `&` and the implicit `&` of a relative selector (`.a { .b { } }`, `.a { &:is(.c) { } }`), with the specificity of the parent's `:is()` |
| At-rules | `@layer name { }`, `@layer a, b;`, anonymous `@layer { }`, nested layers (`a.b`); `@media` and `@supports` (below), at the top of a sheet, in an `@layer`, in each other and inside a style rule; `@keyframes` and `@property` (below), at the top of a sheet and in an `@layer`, `@media` or `@supports` |
| Declarations | `!important`; `var()`; every property of the style prop, with the kebab-case names CSS writes (`background-color`, `-webkit-user-select`) |

Anything else makes the selector invalid and drops its rule (a list is all or nothing, except inside `:is()` and `:where()`): `:nth-child(An+B of S)` and the other pseudo-classes, and the uses of the state pseudo-classes listed below. At-rules that are skipped with their block: `@container`, `@import`, `@namespace`, and any other at-rule inside a style rule (`@keyframes`, `@property` and `@font-face` too, which stand at the top of a sheet and in `@layer`, `@media` and `@supports`). A declaration the style parser rejects (a value Ghia cannot represent, or one CSS would also ignore) is dropped alone and cannot take back an earlier rule's value; the exception is a property's initial value written as a keyword, which acts as `initial` (`z-index: auto`). Each skipped rule is logged once, and the values that are dropped where CSS would keep them are listed in [deviations](./fork/deviations.md#stylesheets). The full list of differences is in [deviations](./fork/deviations.md#stylesheets).

**`content`.** Only a rule for `::before` or `::after` reads it (on an element it has no effect, and `getComputedStyle(element).content` is `normal`): `normal` and `none` make no box, a list of strings and `attr(name)` (the attribute of the element, `""` when it has none, and it follows the attribute) make one, drawn as its text. `counter()`, `counters()`, `open-quote` and the other quotes, `url()` and images are valid, are not drawn and are logged once; the items around them are kept. A `content` that only a state block sets makes no box. `content: "x" / "alt"` keeps `"x"`. An invalid value is dropped.

**`@media`.** A rule inside `@media` applies while the query matches the window, and the sheet follows the window: crossing a breakpoint when the window is resized, the appearance changing (`prefers-color-scheme`) and an OS accessibility option changing (`prefers-reduced-motion`, `prefers-contrast`) restyle the elements the rules reach, in the next frame. It nests in `@layer`, in another `@media` or `@supports` (every enclosing query has to match) and inside a style rule, where its block holds declarations for the rule's selector and nested rules (`.card { padding: 8px; @media (min-width: 600px) { padding: 16px } }`). The queries are Media Queries Level 4: the media types `all` and `screen` match and `print` and `speech` do not, `not` and `only`, `and`, `or` and `not` between conditions, comma lists, and the range syntax (`(width >= 600px)`, `(400px <= width <= 800px)`). The features are `width`, `height`, `aspect-ratio`, `orientation`, `resolution` (`dppx`, `x`, `dpi`, `dpcm`: the window's scale factor), `color`, `monochrome`, `prefers-color-scheme`, `prefers-reduced-motion`, `prefers-contrast`, `forced-colors`, `hover`, `any-hover`, `pointer` and `any-pointer`, with `min-` and `max-` on the numeric ones. A size is in CSS pixels, the one `getWindowSize` and `innerWidth` report, and `em` and `rem` are 16px. A query with a syntax error never matches and leaves the other queries of its comma list alone. A block with an unknown feature or value is unknown, as for `matchMedia`: it is false alone and in an `and`, and a true `or` sibling still holds. Before the window has reported its size no query matches. See [deviations](./fork/deviations.md#stylesheets).

**`@supports`.** `@supports (property: value)` holds when a declaration of it would be kept in a sheet, `@supports selector(...)` when the selector is valid here (`selector(:has(.a))` and `selector(:focus-visible)` hold, `selector(:placeholder-shown)` does not), `@supports font-tech(variations)` and `font-format(truetype)` when `@font-face` can use such a font (`font-tech` knows `variations` and `features-opentype`; `font-format` the formats listed under `@font-face`), joined with `not`, `and`, `or` and parentheses. Any other block or function (`(selector(.a))` nests, `(future-thing 1)` and `future-fn(1)` do not) is false without being an error, so `not` of it holds. It is decided once, when the sheet is read: a block whose condition is false is skipped, and one that holds applies as if the `@supports` were not there. A condition that does not parse (a missing operand, `and` mixed with `or`, a bare word) drops its block, and the drop is logged once.

**`@keyframes`.** `@keyframes <name> { from { } 50%, 75% { } to { } }` (and `@-webkit-keyframes`) defines the keyframes `animation-name` refers to, for the same properties `defineKeyframes` takes (see [CSS animations](#css-animations)); a declaration that cannot be animated or whose value does not parse is left out and logged, `!important` in a keyframe is ignored, and a block whose selector is not `from`, `to` or a percentage from 0% to 100% is dropped. `animation-timing-function` in a keyframe eases from it to the next. A stylesheet's `@keyframes` wins over a `defineKeyframes` of the same name. For one name the last definition wins, a rule outside every `@layer` beats one in a layer, and among layers the one that ranks higher does; a rule under an `@media` or `@supports` that does not hold is not there, so a `@keyframes` follows the window across a breakpoint like a style rule. A running animation takes a redefined name's frames from the next frame on, keeping its start time, and one whose name stops being defined is cancelled. This is what Tailwind v4's `animate-spin`, `animate-ping` and `animate-pulse` rely on.

**`@property`.** `@property --name { syntax: '<length>'; inherits: false; initial-value: 0px }` registers the custom property for the document. The initial value is what `var(--name)` and `getComputedStyle(el).getPropertyValue('--name')` read on an element nothing set it on, and `inherits: false` makes an element below one that set it compute the initial value (or nothing, with the syntax `*` and no initial value) instead of the parent's. `inherit` on such a property takes the parent's value and `initial` and `unset` the initial one; a value that cannot be computed (`var()` of a missing name) is the initial value, not nothing. A rule is ignored, and logged with the reason, when `syntax` or `inherits` is missing or invalid, when `initial-value` is missing and the syntax is not `*`, when it does not match the syntax, or when it is not computationally independent (a `var()`, a font-relative length, `currentcolor`). The syntax is `*` or `|`-separated `<length>`, `<number>`, `<percentage>`, `<length-percentage>`, `<color>`, `<image>`, `<url>`, `<integer>`, `<angle>`, `<time>`, `<resolution>`, `<transform-function>`, `<transform-list>`, `<custom-ident>` and keywords, with `+` and `#` on the data types. For a name the last rule wins, an unlayered one over a layered one. Tailwind v4's `@property --tw-*` rules rely on this. The syntax checks the initial value only: a declared value is not checked or computed against it and a registered property is not interpolated by type ([deviations](./fork/deviations.md#stylesheets)); there is no `CSS.registerProperty`.

**State pseudo-classes.** `:hover`, `:active`, `:focus`, `:focus-visible` and `:focus-within` in the subject compound (the one the rule styles) do not read the pointer or the focus. The rule applies under that state: what it declares is merged into the `hover`, `active`, `focus`, `focusVisible` or `focusWithin` block of the element, the one a `style` prop writes, so it folds, paints and animates as that block does, and the match does not change when the pointer moves. `.btn:hover { background: red }` is `style={{ hover: { background: 'red' } }}` on every `.btn`. Per property, the cascade decides which side a declaration is on: the highest-precedence declarations of a property that are under a state are that state's, down to the first with no state, which is the base value, and anything of the property below it is shadowed. So an inline `color: blue` beats `.btn:hover { color: red }` (the element stays blue hovered), `#x { color: blue }` beats `.btn:hover { color: red }`, and `.btn:hover { color: red }` beats `.btn { color: blue }`. An inline `hover` block counts at the inline style's place in that order, property by property, and `!important` works inside a state; an inline `!important` value beats the element's own state blocks of that property, with or without a sheet that matches the element. `.a, .b:hover { }` applies `.a` always and `.b` under `:hover`. A state is not supported twice in one compound of the subject (`:hover:focus`), inside `:not()` of the subject, or in `:is()` and `:where()` arguments of the subject that are not all under the same state: that selector is invalid, which drops the rule, or only the argument inside `:is()` and `:where()`. Where two states set one property and the cascade would pick the lower state, the fixed fold order wins ([deviations](./fork/deviations.md#stylesheets)).

**A state outside the subject is read live.** `.card:hover .title`, `.group:hover > .x`, `.peer:focus ~ .y`, `.menu:focus-within .item`, `li:hover + li`, `.a:active .b` and Tailwind's `group-hover:`, `group-focus:`, `peer-hover:` and `peer-focus:` (`.x:is(:where(.group):hover *)`, inside `@media (hover: hover)`) match the element they style by where the pointer and the focus are. The rule is an ordinary one, not a state block: it applies to the descendant or the sibling while the state holds, and a move of the pointer or the focus matches the elements the state reaches again (the descendants of an element that enters or leaves the hover chain for `.card:hover .title`, its following siblings for `.peer:focus ~ .y`). `:hover` and `:active` hold for the target and every ancestor, as for the style states; `:focus` for the focused element, `:focus-within` for it and its ancestors, `:focus-visible` for the one the page treats as focus-visible. A selector can have both: in `.card:hover .title:hover` the `.title:hover` is the `hover` block of the title and the `.card:hover` is live. Inside `:not()` and `:is()` the same holds in any compound that is not the subject (`:not(.off:hover) > .a`). A document with no rule of this kind does nothing for the pointer or the focus. A state inside `:has()` is still invalid, also when `&` brings it in.

**Tree-state pseudo-classes.** They read what the element is now, in any compound and inside `:is()`, `:where()` and `:not()`, each with the specificity of a class, and a change restyles only the elements that read it (the element, and what its combinators reach).

| Selector | Matches |
|---|---|
| `:popover-open` | an element with the `popover` attribute while `showPopover()` has it open (`[popover]:popover-open`, `:not(:popover-open)`, `:popover-open .child`) |
| `:disabled`, `:enabled` | a `button`, `input`, `select` or `textarea` with and without `disabled`, and a Ghia `Button` or `Select` by its state; every other element matches neither (a `fieldset`, an `optgroup` and an `option` too) |
| `:checked` | a checkbox or a radio that is checked, as a click, `checked` or a script left it |
| `:indeterminate` | a checkbox that is indeterminate (a radio never is) |
| `:required`, `:optional` | a `select`, a `textarea` and an `input` whose `type` is not `hidden`, `range`, `color`, `submit`, `reset`, `button` or `image`, with and without `required`; every other element matches neither |
| `:read-write` | a `textarea`, or an `input` that is edited as text, that is not `readOnly` and not disabled; any other element when it is editable (`contenteditable`, inherited) |
| `:read-only` | every other element, `div`s and checkboxes included |
| `:any-link`, `:link` | an `a` or `area` with an `href` (none is visited) |

Not selectors yet: `:placeholder-shown`, `:invalid`, `:valid`, `:default`, `:open`, `:autofill` and the range pseudo-classes; see [the deviations](./fork/deviations.md#stylesheets).

**Attributes.** A selector reads the attributes `element.attributes` lists, as the DOM names them (`setAttribute`, wire op 13): `class` (from `class` or `className`), `tabindex` (from `tabIndex`), `for` (from `htmlFor`), `data-*`, `id`, `role`, `aria-*` and every other prop that holds a string, a number or a boolean. A `data-*` or `aria-*` boolean matches as `"true"` or `"false"`, so `[aria-expanded="false"]` matches `aria-expanded={false}`. On an HTML element a selector's attribute name compares without regard to case (`[tabindex]`, `[tabIndex]` and `[data-rowid]` match `tabIndex={0}` and `data-rowId="7"`); on an SVG element it compares exactly (`svg[viewBox]` matches, `svg[viewbox]` does not). Values compare case-sensitively unless the selector says `i`. `[style*="--x"]` reads the element's `style` prop as `kebab-case: value;` text. See [Listeners and DOM members](#listeners-and-dom-members-on-an-element) for what is sent.

**The cascade.** The normal declarations of the matching rules apply first, ordered by layer (layers in the order first declared, unlayered rules last and so strongest), then specificity, then source order across the sheets. Then the element's `style` prop, so an inline value beats a normal rule of any specificity. Then the `!important` declarations of the rules, with the layers the other way round (the first layer wins, unlayered rules lose). Last, the inline values written with an `!important` suffix (`style={{ display: 'none !important' }}`), which beat an `!important` rule as inline `!important` does in CSS; with no rule matching, the suffix is dropped and the value is plain. The suffix is how a style object expresses a priority: in a browser a suffix in a style object is invalid, and React DOM sets one with `style.setProperty(name, value, 'important')`, which `element.style` writes as that suffix, so both reach the same cascade ([deviations](./fork/deviations.md#stylesheets)). A later declaration of a property replaces an earlier one, and a shorthand replaces the longhands before it, as written order does in the `style` prop. A CSS-wide keyword (`unset`, `initial`, `inherit`, `revert`, `revert-layer`) takes back what an earlier declaration of its property, and of the longhands it covers, set. `unset` and `initial` (and `inherit` on a property that inherits) also take back what the layers under the author's style set, the universal style and the user agent style of the tag and of a popover, as author declarations beat the user agent origin in CSS; `revert` and `revert-layer` leave those layers. In the dnd-kit sheet that is `right: unset !important` removing an inline `right` and the `right: 0` of an open popover, and `margin: unset` removing its `margin: auto`, so a dragged popover sits at its `left`; with the item dropped, the inline value is back. `inherit` on a property that does not inherit, and `revert-layer` as a roll-back to the previous `@layer`, are not read as CSS does ([deviations](./fork/deviations.md#stylesheets)).

**Restyling.** An element is matched again when a class, its `id`, an attribute a selector names, its place among its siblings or the text of a `<style>` element changes, and only the elements a selector can reach from the change (a descendant rule reaches the subtree, a sibling rule the following siblings). The work happens once at the end of the batch that made the changes, so toggling a class on one of fifty items matches that one. Elements that match the same rules and have the same `style` share one cascade. A document with no sheet matches nothing: native returns at one flag in every hook (5000 items cost 14.7 Minstr of native work in the batch with a class and two `data-*` attributes each and no sheet, against 14.6 without them), and what the app pays is the JS side's props (see [attributes on native](#listeners-and-dom-members-on-an-element)). `renderer.getBuildCounters()` has `elementsRematched` and `cascadesComputed` for tests.

Reading the result: `getComputedStyle` answers its fixed list of properties. The test renderer's `getElement(id).style` is the style the cascade produced, `cursor` and `pointerEvents` included.

## Automation

Mark elements with **`testId`**, then drive them like Playwright. The same
client works in vitest, inside browser pages, and against a child process.
Mouse actions use the normal GPUI input path in all three hosts.

```tsx
<div testId="sidebar-collapse" onClick={onCollapse}>‹</div>
<textarea testId="composer" value={draft} onChange={...} />
<div testId="send" onClick={onSend}>↑</div>
```

```ts
import { createTestRoot } from '@ghia/react'
import { connectTest } from '@ghia/react/automation'
import { ChatApp } from './chat'

const { render, renderer } = createTestRoot()
render(<ChatApp />)
const app = await connectTest(renderer)

await app.screenshot({ path: 'open.png' })

await app.clock.pause()
await app.getByTestId('sidebar-collapse').click()
await app.clock.fastForward(200)
await app.screenshot({ path: 'collapsed.png' })

await app.getByTestId('composer').fill('hello Ghia')
await app.getByTestId('send').click()
await app.screenshot({ path: 'sent.png' })
```

That is the chat example. The real test lives in
[`examples/chat.test.tsx`](../examples/chat.test.tsx).

```
createTestRoot()          browser render()          launch({ command, args })
       │                         │                              │
       ▼                         ▼                              ▼
connectTest(renderer)      globalThis.gpuix                child stdin / stdout
       │                         │                              │
       └─────────────────────────┴──► App / Locator ◄───────────┘
                                  click, fill, query, clock
```

### Browser apps

Every browser render installs the automation `App` as **`globalThis.gpuix`**.
No setup flag or separate transport is required. The automation client is a
separate chunk (it carries zod), loaded on demand: `globalThis.gpuix` is set once
that chunk has loaded, a moment after `render()` returns rather than inside it.
A driver that evaluates in the page afterwards, as below, finds it. A native
app that runs without automation never loads the client or zod.

```ts
await page.evaluate(async () => {
  await globalThis.gpuix
    .getByTestId('sidebar-collapse')
    .click()

  await globalThis.gpuix
    .getByTestId('composer')
    .fill('hello from Playwriter')

  await globalThis.gpuix.clock.pause()
  await globalThis.gpuix.clock.fastForward(200)
})
```

The browser global supports locators, input, tree and text queries, bounds,
selection, scrolling, focus, and clock control. Browser pages cannot write an
arbitrary local screenshot path. Use the controlling browser tool for that:

```ts
await page.screenshot({ path: 'review/chat.png', scale: 'css' })
```

Bounds come back in **canvas pixels**, not CSS pixels, because that is the
coordinate space GPUI lays out in. On a 2x display a locator at `x: 44` sits at
CSS `x: 22`. Convert before handing a rectangle to a browser tool:

```ts
const scale = await page.evaluate(() => {
  const canvas = document.querySelector('canvas')!
  return canvas.width / canvas.clientWidth
})
const { bounds } = await page.evaluate(() =>
  globalThis.gpuix.getByText('New Task').waitFor(),
)
await page.screenshot({
  scale: 'css',
  clip: {
    x: bounds.x / scale,
    y: bounds.y / scale,
    width: bounds.width / scale,
    height: bounds.height / scale,
  },
})
```

Do not read `window.devicePixelRatio` for this. An automation tool can override
the viewport scale factor after GPUI has already sized its canvas, and then the
two disagree.

### Locators

| Call | Matches |
|---|---|
| `app.getByTestId('send')` | The `testId` prop |
| `app.getByText('New chat')` | A node's own text |
| `app.getByType('textarea')` | The host element type |
| `locator.getByText('...')` | A descendant of another locator |

`click()` hits the center of the last painted bounds. `fill(text)` replaces the
focused editor contents. `press('Enter')` presses one key, or several separated by spaces, in the
[key grammar](#simulating-keys). `waitFor()` polls until
exactly one match exists. `textContent()` returns the node's own text plus every
descendant's, like DOM `textContent`.

### Mouse, wheel, and drag

| Call | What it does |
|---|---|
| `locator.hover()` | Moves the pointer to the center, so hover styles and tooltips fire |
| `locator.wheel(dx, dy)` | One wheel event over the center |
| `locator.dragBy(dx, dy)` | Presses on the center, travels, releases |
| `locator.dragTo(target)` | Same, ending on another locator or a `{ x, y }` point |
| `app.mouse.move / down / up / click` | Raw pointer input in window coordinates |
| `app.mouse.wheel(target, dx, dy)` | A wheel over a point or a locator |
| `app.mouse.drag(from, to)` | A drag between two points, two locators, or a mix |

Wheel deltas have the DOM's sign, the one `onWheel` reports in `deltaY`:
positive `dy` scrolls down (the content moves up) and positive `dx` scrolls
right. `renderer.nativeSimulateScrollWheel(x, y, dx, dy)` and
`renderer.dispatchScrollWheel(...)` on the test renderer take the same sign.

A drag sends **interpolated moves**, not one jump, because snapping, live
previews, and per-move commits only appear when the pointer travels. Pass
`steps` to control how many, and `offset` to press away from the center.

```ts
await app.getByTestId('clip-7').dragBy(120, 0, { steps: 6 })
await app.getByTestId('clip-7-trim-end').dragTo(app.getByTestId('clip-8'))
await app.mouse.drag({ x: 240, y: 500 }, { x: 700, y: 620 })
```

Every mouse call takes **`modifiers`** as a hyphenated string (`'cmd'`,
`'cmd-shift'`, `'alt'`), so cmd-wheel zoom, shift-click range selection, and alt-drag duplication are all
testable:

```ts
await app.getByTestId('canvas').wheel(0, -120, { modifiers: 'cmd' })
await app.getByTestId('clip-8').click({ modifiers: 'shift' })
```

`click()` needs painted bounds. **Every element that accepts `testId` records
them**, including `<img>`, `<svg>` and `<anchored>`. An `<anchored>` reports the
box of the overlay itself, not of the trigger it is anchored to, so `click()`
lands on the menu even when it is deferred and snapped back inside the window.

`<virtual-list>` is the exception, and it takes no `testId`. gpui's list is not
an interactive element, so it has nothing to record a box against. Put the
locator on a wrapping `<div>`.

### Screenshots and clock

`app.screenshot({ path })` writes the current GPU frame as a PNG.

`app.clock.pause()`, `set(ms)`, and `fastForward(ms)` freeze native motion time.
Use that to capture a sidebar animation at known timestamps:

```ts
const startedAt = await app.clock.pause()
await app.getByTestId('sidebar-collapse').click()
await app.captureFrames('review/sidebar', [
  startedAt,
  startedAt + 100,
  startedAt + 200,
])
```

### Live apps

`launch({ command, args })` starts the app and speaks the same commands
over stdin as SSE `data:` lines. The app listens only when the environment has
`GPUIX_AUTOMATION=1`, which `launch()` sets in the child, so a run without it
(a terminal, Finder, a harness with stdin closed or piped) is unchanged. A driver
that starts the app some other way sets the variable itself. Lines without a
`data:` prefix are ignored; `console.log` cannot break a message.

```ts
import { launch } from '@ghia/react/automation'

const app = await launch({
  command: 'bun',
  args: ['examples/chat.tsx'],
  env: { GPUIX_BACKGROUND: '1' },
})
await app.getByTestId('composer').fill('hello')
await app.getByTestId('composer').press('Enter')
await app.getByText('hello').waitFor()
await app.screenshot({ path: 'live.png' })
await app.close()
```

Every live-app check must set `GPUIX_BACKGROUND=1`, and the app entry must map
that flag to `focus: false`. The library reads the same variable and makes the
window behave as active for focus, so the page sees focus events and a caret
without the window becoming key. On macOS and Windows, automation uses the real
window input and paint pipelines without making the window active, so taking
the user's keyboard has no test benefit. Linux currently ignores `focus`.

`fill()` and `press()` dispatch through the live GPUI window input pipeline, so
native `<input>` and `<textarea>` elements receive GPUI's keyboard and IME
handling instead of a test-only input path.

## Testing

The locators above sit on a **GPU-backed test renderer** (`TestGpuixRenderer`).
It runs the same `GpuixView`, `build_element()`, `apply_styles()`, and event
handlers as production. Test windows are positioned offscreen and rendered by
Metal on macOS or DirectX on Windows. The methods below are the lower-level API
when a locator is not enough.

| Platform | Test renderer | PNG capture |
|---|---|---|
| macOS | Metal | Yes |
| Windows | DirectX | Yes |
| Linux | Not yet | Waiting for GPUI's wgpu headless renderer |

```ts
import { createTestRoot } from '@ghia/react/testing'

const { root, renderer } = createTestRoot()

root.render(<MyComponent />)
renderer.flush()  // triggers GpuixView::render() on the native GPU

// Simulate events through GPUI's native input pipeline
renderer.nativeSimulateClick(50, 50)
renderer.simulateKeystrokes('Enter')

// Inspect results
const events = renderer.drainNativeEvents()
renderer.captureScreenshot('/tmp/test.png')
const text = renderer.getAllText()
```

`captureScreenshot` draws the page whole first (it notifies the view and refreshes the window), so it cannot show what a patched tick or a frame that moved the rows of a `<virtual-list>` in place drew; `captureShownFrame(path)` saves the frame that was drawn last as it is, for a test that compares such a frame with the one built whole.

`createTestRoot(options)` takes the same window options as a live window (`WindowOptions`), plus `fonts` to register font files and `scaleFactor`, which only the test window has, and opens the offscreen window with them through the same translation. The size defaults to 1280x800, not the live 800x600, and `focus` to `false`. What the window does with each option:

| Option | In the test window |
|---|---|
| `width`, `height` | The window size (`getWindowSize()`). |
| `title` | The platform window's title, read with `getWindowTitle()` and changed with `setWindowTitle()`. `"GPUIX"` when unset. |
| `appearance` | Applied before the window opens; see [Appearance](#appearance). |
| `titlebarTransparent` | The window counts as frameless, so [`appRegion`](#window-drag-regions) applies and a press in a drag region is recorded (below). Without it `appRegion` does nothing, as in a window with a titlebar. |
| `transparent`, `windowBackground` | Set on the native window. |
| `trafficLightX`, `trafficLightY`, `resizable`, `minWidth`, `minHeight` | Set on the native window, which the test renderer cannot observe: it has no way to resize the window or to read the traffic lights back, so a test sees no difference. |
| `show` | `false` never orders the window front. |
| `focus` | `true` makes the offscreen window key and takes the OS's keyboard focus, which is why it defaults to `false`. Focus events come from `setWindowActive`, not from this, or from `GPUIX_BACKGROUND=1` in the environment when the window opens, which makes the window behave as active for focus whatever `setWindowActive` says ([Let an agent drive the app](#let-an-agent-drive-the-app)). |
| `fullscreen` | **Ignored.** A fullscreen window would leave its offscreen position. |
| `x`, `y` | **Ignored.** The test window stays offscreen. |
| `scaleFactor` | Device pixels per CSS px, `1` when unset, whatever the display. |
| `appName`, `appId`, `layerShell` | **Ignored.** The test window has no application menu, and `appId` and `layerShell` are Linux only. |

Simulated input is dispatched the way a window's own input callback does it, so a
handler it runs can read and write the renderer: `getFocusedElementId()`,
`matches()`, `getBoundingClientRect()` and `document.activeElement` answer
current values inside an `onMouseDown`, and a `DismissableLayer` (Dialog,
Popover) can open from one. Only another `nativeSimulate*` call, `advanceTime` or
`captureScreenshot` throws there. **Several test windows are open at once**: every `TestRenderer` opens its own window on the thread's one test app, and each call acts on its own window. Two renderers have their own element ids (both roots have an element `1`), events, bounds, window size, media features, `openedUrls()` and frames; `flush()`, `drawFrame()` and a simulated input draw only the window they were made on. What is the app's is shared: the clipboard (`writeClipboard`, `readClipboard`: one for the app, as the system's is) and the clock (`clockPause`, `clockAdvance` and the others move the time of every test window), and `appearance` (a window made with none clears the one an earlier window asked for). Call `renderer.dispose()` when a test is done with its renderer (`createTestRoot().unmount()` does, after unmounting the root): it closes that window and no other, and the app goes with the last window. Native calls that need the window throw afterwards, except the ones an element reaches, which answer as for a node that is not in a document (see "An element outlives its window" under the renderer and root notes near the top). A window nobody disposes stays open, and a test that leaves one would keep it for every test after it: a vitest suite adds a setup file (`test.setupFiles`) that calls `bindTestRendererScope({ beforeEach, afterEach })` from `@ghia/native/testing` with its own `vitest`'s hooks, which disposes the renderers a test made when it ends (a renderer made in `beforeAll` or at the top of the file stays), and a script that makes windows in a loop calls `startTestRendererScope()` from `@ghia/native/testing` and the function it returns. What is left when the thread exits is leaked, which is safe.

**Live test windows are invisible.** `bindTestRendererScope` also sets `GHIA_TEST_INVISIBLE_WINDOWS=1` in the vitest worker (unless the environment already sets it), so the worker and every child process it spawns (a `GpuixRenderer` in a `bun` or `node` script, an adapter's `render()`, a `ghia dev` app) inherit it. In a `test-support` addon the variable makes every window a `GpuixRenderer` opens fully transparent (`alphaValue` 0), deaf to the mouse and, where its kind's level is lower, at the floating level, from before it is ordered in: a suite no longer flashes windows on the owner's screen, and the display-link tests are not skipped as occluded. The window is still on a screen, so it runs and receives posted input. Set `GHIA_TEST_INVISIBLE_WINDOWS=0` to see the windows. The variable is read by any process that loads that addon, so an app built on a `test-support` addon (the published one is) has invisible windows if the variable is set in its environment; AppKit's own panels, alerts and menus are not covered. An invisible non-panel window with `focus: true` (the default) still becomes key and activates the app: see [A key window that does not activate the app](#a-key-window-that-does-not-activate-the-app). Details: [testing.md](fork/testing.md#live-windows-in-tests-stay-invisible).

### Simulating keys

`simulateKeystrokes`, `nativeSimulateKeystrokes`, `nativeSimulateKeyDown` and
`nativeSimulateKeyUp` on the test renderer, `press()` on a live-app locator and
`keystrokes` / `keyDown` / `keyUp` in the automation protocol all take the
grammar of Playwright's `keyboard.press`, the same names a handler reads back
as `event.key` and `event.code`. A press is a DOM `key` (`"Enter"`, `"a"`,
`"A"`, `"ArrowDown"`, `"Escape"`, `"Tab"`, `"Backspace"`, `"F2"`, `"PageUp"`) or
a `code` (`"Space"`, `"KeyA"`, `"Digit1"`, `"ShiftLeft"`, `"NumpadEnter"`,
`"Numpad1"`), with modifiers joined by `+`
(`"Shift+Tab"`, `"Meta+a"`, `"Control+Shift+P"`, `"Alt+ArrowLeft"`).
`"ControlOrMeta"` is Meta on macOS and Control elsewhere. Names are
case-sensitive, and one that is not a key throws before anything is pressed:
GPUI's own syntax (`"enter"`, `"cmd-shift-p"`) is not accepted.

`simulateMenuAction('copy' | 'cut' | 'paste' | 'selectAll')` on the test renderer chooses that Edit menu item as the menu bar does and runs the same command as the key ([clipboard events](#clipboard-events)). It returns whether the item was enabled, which the four always are, so it is `true`; an item name that is not one of the four throws.

```ts
renderer.simulateKeystrokes('Shift+Tab')              // one press
renderer.nativeSimulateKeystrokes(id, 'h i Enter')    // a sequence, spaces between presses
renderer.nativeSimulateKeystrokes(id, 'ControlOrMeta+a Backspace')
```

A sequence is space-separated, so the space bar is `"Space"`. Each press is a
`keydown` then a `keyup`, and a key that types a character inserts it into a
focused `<input>` unless a handler cancels the `keydown`: `"a Shift+b"` types
`aB`, and `"A"` types `A` without Shift held, as in Playwright. A held
Control, Alt or Meta types nothing. `nativeSimulateKeyDown(id, press)` and
`nativeSimulateKeyUp(id, press)` send one half of a single press. A press that
names a `code` (`"KeyA"`, `"NumpadEnter"`) reports exactly that `code`, and for
a character key the US character on it (`"a"`, `"A"` with Shift), whatever
layout the machine has; a press that names a key (`"a"`, `"Enter"`) derives
`code` from it for a US QWERTY layout. The browser (wasm) automation path
passes the names through to the page without checking them. The live automation
client (`keystrokes`, `press()`) presses a sequence one key at a time with a turn
of the event loop after each, as separate key events from the OS arrive; a
synchronous `simulateKeystrokes` on the test renderer runs every key inside one
call, where no microtask runs between two keys, and an editor that commits its
update in a microtask (Lexical) loses all but the first of "m i d" typed that
way ([deviations.md](fork/deviations.md#events-and-input)): give it one call
per key and `await` between them. Keys from the keyboard are not affected: the frame loop's pump ends after each key event and the next tick takes the next key, so each has its own microtask checkpoint ([frames-and-wakes.md](fork/frames-and-wakes.md#one-key-event-per-pump)). A sequence whose later press is not a key has
pressed the ones before it by then, where the test renderer pressed none.
`nativeSimulateModifiersChanged("shift")` reports the held modifiers changing, the
way the platform does for a modifier pressed or released on its own (a `Shift`
press sends a key event instead); Shift on its own counts as a key for
`:focus-visible`, Ctrl, Alt and Meta do not.

`simulateComposition(id, steps)` focuses an `<input>`, a `<textarea>` or an editing host and runs an
input method composition in it, one step per key the input method takes. In a host the selection has to be
in it first, and the steps go through the platform's text input as AppKit's would. A step
is `{ key, action: 'mark', text }` (the composition becomes `text`),
`{ key, action: 'commit', text }` (it ends with `text`) or
`{ key, action: 'unmark' }` (it ends with the text it has). Each step sends the
`"Process"` `keydown`, the composition events and the `change` of the edit, then
the `keyup` of that key, as in [Input method composition](#input-method-composition)
and [Input events](#input-events). It throws when `id` is not a focusable text input or
editing host.

```ts
renderer.simulateComposition(id, [
  { key: 'k', action: 'mark', text: 'k' },
  { key: 'a', action: 'mark', text: 'か' },
  { key: 'Enter', action: 'commit', text: 'か' },
])
```

`simulateEditingInput(inputType, data?)` makes one edit of the focused editing host, without a key: `beforeinput`, the change
unless a listener canceled it, then `input` (see [Input events](#input-events)). `simulateEditingComposition(steps)` runs a
composition in it, with no platform text input (so what the platform is told is not exercised), with the same step shapes as `simulateComposition` (`{ action: 'mark', text }`, `{ action: 'commit', text }`,
`{ action: 'unmark' }`; a `key` is accepted and ignored, and no key events are sent): `mark` replaces the marked text with `text`,
`commit` does so with the final text if it differs and then fires `compositionend`, and `unmark` is `compositionend` alone. Both
run synchronously and throw when no editing host holds focus and the selection. `getInputMethodBounds(hostId, start, end)` and
`getInputMethodIndexAtPoint(hostId, x, y)` read what the platform's input method is told about a focused host: the window rect of the
characters `start..end` (UTF-16 offsets into the text of the paragraphs the selection reaches, `null` where there is none), and the offset of
the character at a point.

```ts
host.focus()
document.getSelection().collapse(host.firstChild, 0)
renderer.simulateEditingInput('insertText', 'a')
renderer.simulateEditingComposition([{ action: 'mark', text: 'に' }, { action: 'commit', text: '日' }])
```

A file drag is simulated in steps, each a native event that reaches your
handlers. `nativeSimulateFileDragEnter(x, y, paths)` starts it,
`nativeSimulateFileDragMove(x, y)` moves it, and it ends with
`nativeSimulateFileDragSubmit(x, y)` (a drop), `nativeSimulateFileDragExit()`
(the files left) or both, then `nativeSimulateFileDragEnd()`.
`nativeSimulateFileDragEnter` and `nativeSimulateFileDragMove` return the
operation macOS would answer the dragging app with: `"copy"`, `"move"` or
`"link"` for a cancelled `dragover`, `"none"` for a refused drop.
`nativeSimulateFileDrop(x, y, paths)` is the whole sequence of a drop: enter,
submit, exit, end. The paths must exist, since native reads their metadata.

### Simulating the mouse

The test renderer remembers the buttons held by `nativeSimulateMouseDown` and
not yet released by `nativeSimulateMouseUp`, and every `nativeSimulateMouseMove`
and `nativeSimulateMouseExit` reports them (`pressedButton`, and the pointer
capture and drag rules that read it), as a real OS puts the held buttons on
every move. A drag is a down, moves, and an up: there is no `pressedButton`
argument. `nativeSimulateMouseMove(x, y, modifiers, movement)` and
`dispatchMouseMove(x, y, modifiers, movement)` take the modifiers and the
motion the platform reports. `nativeSimulateClick` is a down and an up, so it
leaves its button released.

A release that never arrives (the pointer let go outside the window and the OS
sent nothing) is `simulateLostMouseUp(button?)`: the renderer forgets that
button as held and dispatches nothing, so the next move carries no button and
the page sees a lost release, which cancels the press. `button` is `0` (left,
the default), `1` or `2`. The live automation client does the same:
`app.mouse.move` reports what `app.mouse.down` left held.

`renderer.getCursor()` is the CSS keyword of the cursor the window asks the OS for
where the pointer last was, `"default"` when nothing asks. A mouse move updates
it. The offscreen test window is not the active window, so the OS is never told:
this reads what GPUI resolved. Keywords that name one cursor read back as one of
them (`"pointer"`, `"grabbing"`, `"nwse-resize"`, `"nesw-resize"`, `"not-allowed"`).

### Input that wakes an idle frame loop

The test renderer has the live renderer's wake surface, so `startFrameLoop(renderer)`
runs on the wake path and a test can check that input to an idle window wakes
JavaScript and reaches its handler. `postNativeEvent(kind, x?, y?)` posts a real
`NSEvent` for the test window from AppKit's event thread (`"keyDown"`,
`"mouseMove"`, `"click"` or `"scroll"`; the last three take `x` and `y` in logical
pixels from the window's top left). The window is neither made key nor shown and
nothing reaches the OS. `setFrameWakeCallback(callback)` wakes on it, and
`tick()` hands AppKit's queue for the window to it and then to the JS handlers.
The test window draws no frames: they stay `flush()` and `drawFrame()`.

```ts
import { createTestRoot } from '@ghia/react/testing'
import { startFrameLoop } from '@ghia/react'

const { renderer, render } = createTestRoot()
render(<div style={{ width: '100%', height: '100%' }} onMouseMove={() => moved++} />)
const loop = startFrameLoop(renderer) // no timer: an idle window is not ticked
renderer.postNativeEvent('mouseMove', 100, 100) // wakes the loop, which ticks, and runs onMouseMove
loop.stop()
```

To test what the live pump does with several keys, the test renderer has three more
calls (macOS only). `postNativeKeys(text)` queues a `keyDown` and a `keyUp` for each
character of `text` in AppKit's queue for the test window, all before the next pump;
it takes lowercase ASCII letters and spaces and throws on anything else.
`pumpNativeEvents()` is one call of the pump a live window's `tick()` runs
(`pump_app_nonblocking`), then the handlers' queued events: with
`setYieldAfterKeyEvent(true)`, the default, it ends around the first key it reaches, so
queued keys take one call each and the test runs the microtask checkpoint between calls
(`await` a turn of the event loop), as the frame loop does for a live window.
`setYieldAfterKeyEvent(false)` makes one call send every queued event, as before.
`keyEventPending()` is true when the last `pumpNativeEvents()` left a key queued or ended
after sending one; the live renderer has the same method for its last `tick()`. `tick()`
itself is not that pump: it hands every queued event to the window at once.

```ts
renderer.postNativeKeys('abc')
do {
  renderer.pumpNativeEvents()
  await new Promise((resolve) => setImmediate(resolve)) // the app's microtasks run here
} while (renderer.keyEventPending())
```

### Testing native elements

`getAllText()` only sees the string nodes (`#text`) in the retained tree. `<code-block>`, `<diff>`
and `<markdown>` paint their text inside GPUI, so use `getPaintedText()`, which
returns every string painted in the last frame in paint order:

```ts
root.render(<code-block code={'a\nb'} language="ts" />)
expect(renderer.getPaintedText()).toEqual(['a', 'b'])
```

Selection has its own helper. Listeners are registered during **paint**, so
`dragSelect` flushes between every step; calling `simulateMouseDown` / `Move` /
`Up` by hand without those flushes selects nothing:

```ts
expect(renderer.dragSelect(20, 30, 900, 300)).toBe('first line\nsecond line')
```

A highlight is a **quad**, so no amount of `getPaintedText()` will show it. Use
`getPaintedHighlights()`, which reports the matched range in UTF-16 units plus
the boxes it actually drew, one per visual row:

```ts
root.render(
  <div highlight={{ query: 'quick' }}>
    <div>the quick brown fox</div>
  </div>,
)
const [hit] = renderer.getPaintedHighlights()
expect(hit.text.slice(hit.start, hit.end)).toBe('quick')
expect(hit.rects).toHaveLength(1)
```

### Window actions in tests

The test window is offscreen and cannot move, so a press in an
[`appRegion: "drag"`](#window-drag-regions) box is recorded instead. A window
counts as frameless, and `appRegion` applies, when it was made with
`titlebarTransparent: true`, as live.
`takeSimulatedWindowActions()` returns what the window was asked to do since the
last call, oldest first: `"move"`, `"titlebarDoubleClick"` (macOS), `"zoom"` or
`"showMenu"` (Linux):

```ts
const { renderer } = createTestRoot({ titlebarTransparent: true })
// render a page with an appRegion: "drag" bar at the top
renderer.nativeSimulateMouseDown(300, 20)
renderer.nativeSimulateMouseUp(300, 20)
expect(renderer.takeSimulatedWindowActions()).toEqual(['move'])
```

The page got no event from that press. Windows hands the region to the OS, so
nothing is recorded there.

### Frame cost in tests

A frame does not build a subtree whose inputs did not change; GPUI replays what
it drew the frame before. The result is the frame a full build gives, and the
test renderer lets you check that and count what a frame did.

What a hover frame does follows from that. Content that did not change and is not
shown (below the window, outside an `overflow` clip, or `opacity: 0`) is not built,
measured, shaped, laid out again, prepainted or painted, so a pointer moving over a
sidebar costs the sidebar whether the page beside it holds 20 cards or 200. What a
frame still pays per subtree is its replay: cards below the window are not reached,
but in a scroller each card is a recorded subtree that is replayed, so a frame costs a
little for each card the scroller holds. A state commit from JS, a motion write, a
programmatic scroll and a read of the automation tree keep this: they ask for a frame
and do not force a full rebuild of it. A write to a motion value that only paints
(`set`, `animate`, `stop` from a `requestAnimationFrame` loop or the `change` of another
value) is drawn as a tick of a loop is: the elements bound to it are built alone and
painted again in the frame already shown. Focus changes, `scrollIntoView`, the window
title, text selection set from JS, a live image, a font and a background image still
do.

A running animation costs the page what the animation costs, and a motion value costs it
for the elements it moves: an element bound to a value that rests (a width too) is left
as it was painted by the tick of a loop beside it. When all that changed
since the last frame is the clock, and everything that runs only changes how an
element paints (a colour, an opacity, a shadow, an `<svg>` stroke), the tick builds
the elements that animate alone and paints them again in the frame already shown, so
one loop on a page of 30000 nodes costs about what it does on a page of 500. An
animation on content that is not shown (below the window, clipped by an `overflow`) is
not built or drawn at all, and its events and `getAnimations()` still advance; so is a
[motion value](#motion-values) that only such content binds, and its `change` events
keep coming at the display rate. A tick
that moves a box (a `width` or inset loop, a `layout` element), or that
follows any other change (the pointer, focus, a scroll, a commit), is a full frame. What a
patched tick costs is what the elements it builds cost: the motions, the motion values and
the scene primitives of the rest of the page are neither stepped, sampled nor ordered again.
Counters you read off the renderer:

- `getBuildCounters()` (`resetBuildCounters()` to start over): elements built
  and skipped, the style and inherited-state copies the build made, the
  subtrees built whole as units of an animation (`unitsBuilt`, `unitsOversized`
  for those over 256 elements), and the motions a sync read (`motionsSynced`: in a frame built
  whole the ones it builds and the ones a hover or focus reached, not those in skipped
  content or under `display: none`; in a patched tick those that move) and the
  motion values sampled for the elements that bind them (`motionValuesSampled`): all of
  them in a frame built whole, only those that move or were written in a patched tick;
  `styleAppliesComputed` and `styleAppliesReplayed` (the style cache) and `plansKept` and
  `plansComputed` (the children plans found kept on their element and made anew).
- `getLayoutCounters()`: layout nodes made, found again and freed, styles and
  child lists set, passes, and measure calls, `nodesLaidOut` (nodes whose layout
  algorithm ran to place them: a change to one leaf costs its ancestors and what
  their new sizes reach, not the tree) and `nodesSized` (the runs that only size
  a node, which a parent makes to learn what a child contributes), and (test
  renderer) `relationVisits` (elements the accessibility links read for labels
  and `aria-*` id references: none in a tree without either), since the
  window was made, the
  text system's lines shaped, wrapped layouts built, line layout hits and
  `shapeCacheHits` (lines the window's shape store gave back: text shaped more than
  two frames ago and mounted again is not shaped again), `snapComputations`,
  `snapCacheHits` and `endReshapeComputations` (the width-independent marks of a text,
  which each width of it would otherwise compute again), and the
  subtrees whose extent for culling and whose scrollable overflow were worked out
  again (`extentWalks`, `overflowWalks`, `unsnappedOverflowWalks`).
- `getFrameWorkCounters()`: elements prepainted and painted by themselves (those in
  a culled subtree apart), and the scene primitives that painting inserted against
  the ones a replay put in again, and `boundsInserts`, the draw orders worked out with the
  scene's bounds tree (a patched tick works out those of what it paints again), and
  `rasterizedGlyphs`, the glyphs rasterized because the atlas missed them (a glyph of a
  patched animation that a clip hides is not rasterized until it shows).
  `dormantTicks` counts the frame callbacks that carried the animations of culled content on without drawing.
  A replayed subtree counts none of the elements under it. Subtract two reads to see what one hover frame did to the content that
  did not change.
- `getRetainedCounters()`: subtrees GPUI skipped, replayed and had to build late,
  how many a scroller moved without building them (`relocations`), and why a
  recording could not be replayed or moved. A subtree a frame builds whole is
  recorded by that frame (the first build of a page, a build because it changed),
  so `builds` is the frame that made the recording and the frame after counts a
  `hit` and a `replay`; an element with a motion running in it is not recorded, except a patch
  root that only a colour transition runs in (a hover or a commit that paints starts one) and is not in a `div` scroller: it is recorded
  while the run goes on, and each tick of the run builds it again as a patch (the row of a `<virtual-list>` is such a root).
- `getPatchCounters()`, also on the live `GpuixRenderer` so a window with the display
  link can tell a patched tick from one drawn whole: `patchedFrames` and
  `patchedUnits`, `emptyTicks` (ticks whose only changes are in content nobody sees, such as the
  content of a `content-visibility` host that skips: no frame is built and none is presented), `relayoutPatches` (scrollers a patch laid out again), `sceneRebuilds` (patches that had to make the scene's primitives again) and `inPlacePrimitives` (primitives a patch wrote over their place), and two JSON objects keyed by reason, `declines` (ticks GPUI drew
  whole after trying to patch them) and `unpatchable` (ticks Ghia did not try to
  patch, such as `Sourced` for a focus or scroll change, `Hover` for a hover that only paints an element that no root of the last frame holds, and `Edited` for a commit; and `RunInRelaidRoot`, for a commit that lays out a root again, a scroller or a box of a definite size, and starts a colour transition in it, which is built whole too). A hover that only changes how elements paint (a colour, a border colour, the colour of a shadow) is a patched tick when the roots that hold them can be repainted, and so is every tick of a transition that it starts on a colour, in a root of a scroll container too (a wheel step or another scroll while the run goes on is a frame built whole, and the translate is back when it ends; the row of a `<virtual-list>` is built again by the translate instead), whatever list the element declares (Tailwind's bare `transition` and `all` start a transition of the colour a hover changes, as in a browser, and nothing else); one that lays out, or that changes an opacity or the colour of a shadow that the element's `transition` names (`all` included), is a frame built whole. A `mouseenter`, `mouseover` or `pointerenter` listener does not change that: the events go to the handler without the frame waiting for it, and what the handler writes is patched as any commit is. The colours are the style colours (`color`, `background-color`, the border, outline and text-decoration colours) and the paints `fill`, `stroke`, `stop-color` and `flood-color`; a custom property in the list matches nothing (Ghia transitions none), and a `var()` in the duration, timing function, delay or behavior does not matter, so Tailwind's `transition-colors` is a list of colours (a `var()` in `transition` or `transition-property` is not). A hover whose colours are `var()` references (Tailwind v4) is paint when they resolve, against the custom properties of the element, to a pair that a literal pair of colours would be (a text or border that resolves to transparent, a state that sets a custom property, a value that does not resolve and a state that declares or changes a `var()` in a property that is not a colour are built whole; a `var()` that is the same in both states changes nothing). While
  something runs, every tick drawn whole is counted in one of the two, on a page with
  no patched unit too. A running element that is no unit is counted under the reason
  it is none: `LayoutAnimation` (what runs moves a box), `Escapes` (it holds a
  `position: absolute` box whose containing block is outside it),
  `Lifts` (it lifts a box out of itself), `TooLarge` (more than 256 elements),
  `Scrolls`, `Excluded:<kind>` (it is a scroller, a `<code-block>` block and so on) and
  `ExcludedBelow:<kind>` (something it holds is). A loop that is patched has
  `patchedFrames` equal to its ticks, whatever positioned or translucent ancestor it
  sits under.
- `getBuiltElementBounds(id)` (test renderer only): the box of the last layout, `null`
  for an element that is not built. `getElementBounds` lays out a skipped
  `contentVisibility` subtree to answer; this one does not, so a test uses it to tell
  what is built.
- `getCulledSubtreeCount()`: subtrees skipped for lying outside their clip. A test
  of what a clipped box still reports (its box, observers, tab order) reads it to
  be sure something was skipped.
- `getLayoutPassCount()` and `getPaintedFrameCount()`: layout-only passes (a
  bounds read) and real paints. The test window draws a dirty window whenever
  effects flush, which a display link never does, so `setInlineDraws(false)`
  stops that and `drawFrame()` ends a frame the way the display does: it draws every
  batch applied before it, whether or not a read came between them.

To measure a tick, pause the clock (`clockPause()`), call `setInlineDraws(false)`, and
move the clock with `clockAdvance(ms)` before each `drawFrame()`. `clockFastForward(ms)`
also tells the window, so the frame after it is built whole and never a tick.

`setA11yActive(false)` removes the pretend screen reader the test window starts
with. `getA11yTree()` flushes and so draws a frame built whole; `getShownA11yTree()`
returns the tree of the frame drawn last as it is, which after a wheel over a
`<virtual-list>` is the tree the translate of its rows edited. Set `GPUIX_RETAIN_OFF=1` (or call `setRetainEnabled(false)` on one window)
to build every frame in full, for timing, `GPUIX_PATCH_OFF=1` (or
`setPatchEnabled(false)` on one window) to draw every tick of an animation whole
instead of patching it, `getPatchCounters().scrollPatch` for how the frames after a
wheel over a `<virtual-list>` or a `div` scroller (`overflow: auto` or `scroll`) were classified and how many were drawn by moving the content of the frame before (`patched`; `applyDeclines`
says why the others that could be were not, and `applyDeclines.A11y` that a screen reader is connected and the accessibility tree could not be edited. That happens when a row that leaves or comes in has an `id` that another element's `aria-labelledby`, `aria-describedby`, `aria-controls`, `aria-activedescendant` or the like points at (a `<label for>` points at its control's `id` too), a row that comes in has such an attribute itself, or a row that leaves or comes in holds the focus; an `id` that nothing points at costs nothing; `held` counts each reason that holds a frame whole, and by cause under it, so a `div` scroller's frame names what held it:
`NotRelocatable.entered` (a child culling left out that is no relocatable root would come into reach; a root that comes into reach is built where it is, counted in `runsRebuilt`, of which `runsUncovered` are roots whose recording ran out where culling would keep them; `runsApart` counts roots whose recording ran out where culling would leave them out, which a translate moves as they are), `.unrooted` (the content paints or inserts something no relocatable root holds), `.nested`
(a list or another scroller is inside it), `.layered` (its children are in a stacking context of their own or an order of their own, or hold a sticky or escaping box that is no root of the scroller: a sticky box that is a child of the scroller is a root the translate builds where it is stuck or moves, see [Sticky positioning](#sticky-positioning)) and `.noRun` (none of the content is a relocatable root);
a commit that only takes absolutely positioned children out of the scroller or puts new ones in it (a virtualizer's rows that leave and come in) is a translate that takes them out of the frame and builds the new ones beside the root that stays next to them, counted in `membershipFrames`, `rowsRemoved` and `rowsBuilt`, when every child of the positioned parent is absolutely positioned (no text or in-flow child beside them), a row that stays is next to each new one (a new row at the start or end of the list has a neighbour to be put beside) and has the same `z-index` the new one has (`auto`), no screen reader is running, and each new child is a `div`, `span`, `p`, `strong`, `em`, `b`, `i`, `small`, heading, `ul`, `ol` or `li` that names its `top`, `width` and `height` in px or percentages (and its `left`, unless it is a block in a left-to-right parent, which puts it at the left edge of the parent) and sits inside the parent's padding box, with no `z-index`, margin, minimum or maximum size, `aspect-ratio`, `inset`, `right` or `bottom`, no transform but a translation by px or percentages (the translated box has to stay inside the padding box as well), no input, image, motion or transition, no `var()` and no `@container` rule (it is built where its place and size do not depend on laying the parent out again); a commit that does anything else besides, or puts in a child that does not meet this, is `Edited`, and a translate that the engine finds it cannot build after all (the child comes out another size, another order of painting) is counted in `applyDeclines` and drawn whole;
a scrollbar's thumb is moved with the content, and `Thumb.*` says when it cannot be; `GPUIX_SCROLL_PATCH_OFF=1`, or `setScrollPatchEnabled(false)`, turns it off and draws every frame whole; `rowsMeasuredByLayout`, `rowsMeasuredByDeclaration` and `declarationMismatches` count how the lists measured their rows, and `GPUIX_LIST_SIZES_OFF=1`, or `setListSizesEnabled(false)`, makes them all by layout), and
`GPUIX_RETAIN_VERIFY=1` to build each frame that replayed a second time, whole,
and compare the two: a difference is printed as `[retained]` and fails
`unmount()`. Run your suite with it on after a change to a custom element.

### Assert numbers, not pixels

For a stateful surface, paint the state you want to assert into a **readout**
element and read it with `textContent()`. A screenshot tells you that something
changed; a readout tells you what, and the failure message names the number.

```tsx
<div testId="readout">{`x=${scrollX} y=${scrollY} zoom=${zoom} sel=${selected}`}</div>
```

```ts
const readout = await app.getByTestId('readout').textContent()
expect(readout).toBe('x=140 y=60 zoom=24 sel=clip-7')
```

Every test in [`examples/timeline.test.tsx`](../examples/timeline.test.tsx) works
this way, including the drag, trim, snap, and zoom gestures. Keep the screenshot
as well, for a human to look at after the run.

Screenshots land in `packages/react/screenshots/` and `examples/screenshots/`,
both gitignored, so they can be inspected after a run without adding a binary
diff to every commit. The curated set this file links to lives in
`docs/images/` and is regenerated with:

```bash
bun scripts/screenshots.ts
```

## Developing the Rust side

JS remount is covered above. There is **no hot reload for the native half**,
and there cannot be: `require()` of a `.node` file calls `process.dlopen`, Node
has no matching unload, and the live state (GPUI's platform, GPU device, open
window, UI thread, and selection registry) stays inside the loaded library. A
second load would create independent native state while the first library
remains loaded.

The rebuild is fast enough that it does not matter. Measured on an M-series Mac
after touching one file:

| Step | Time |
|---|---|
| `cargo check --lib` | 1.5s |
| `cargo build --lib` | 4.9s |
| `bun run build:debug` (napi) | ~2s |
| One vitest screenshot file | ~2s |

`bun run dev` wires that into a loop: it watches `packages/native/src`,
rebuilds, and re-renders the screenshot tests. **Rust edit to fresh PNGs is
about 4 seconds.**

```bash
bun run dev                      # rebuild, re-render the showcase screenshots
bun scripts/dev.ts --shots diff  # only tests matching "diff"
bun scripts/dev.ts --app native-text   # rebuild, restart an example app
```

Screenshot mode is the better default. Open
`packages/react/screenshots/showcase.png` in Preview.app, which reloads on
write, and unlike a live window the PNG can also be read by an agent.

Two things avoid the rebuild entirely:

- **Content** already lives in props. Change `patch` or `source` and the next
  frame shows it.
- **Design numbers** live in `theme.metrics`. Tuning a row height or heading
  scale is a React re-render.

The test renderer uses `VisualTestAppContext` with a `TestDispatcher` for deterministic scheduling. Event simulation goes through GPUI's coordinate-based hit testing and dispatch — not synthetic JS events.

## Status

- [x] React reconciler with mutation-based protocol
- [x] Atomic `applyBatch()` mutation transport through napi-rs and wasm-bindgen
- [x] RetainedTree (Rust-side element storage)
- [x] Style mapping (CSS properties → GPUI style methods)
- [x] Mouse events (click, mouseDown, mouseUp, mouseMove, mouseEnter, mouseLeave)
- [x] Click outside (`onMouseDownOutside`)
- [x] Scroll wheel events with delta and touch phase
- [x] Scrollable containers (`overflow: "scroll"`) with persistent scroll state
- [x] Programmatic scroll API (`scrollTo`, `scrollToItem`, `scrollIntoView`, `getScrollOffset`)
- [x] Keyboard events (keydown, keyup) with focus management
- [x] Focus/blur events with automatic FocusHandle creation
- [x] GPU-backed test renderer with screenshot capture
- [x] Standalone build (pinned GPUI platform dependencies)
- [x] Native text input and multiline textarea
- [x] Image and SVG elements (`<img>`, `<svg>`), plus `setImage` / `setImagePixels` on `<img>` refs
- [x] Virtual lists (`<virtual-list>`)
- [x] Native text components (`<code-block>`, `<diff>`, `<markdown>`)
- [x] Cross-element text selection
- [x] Text highlighting and search (`highlight`, `useTextSearch`)
- [x] Headless Select, Combobox, and Tooltip
- [x] Native `hover` and `active` styles
- [x] Window title (`setWindowTitle`)
- [x] Light and dark appearance (`appearance`, `setAppearance`, `getAppearance`, `onAppearanceChange`)
- [x] Native window controls (`minimizeWindow`, `zoomWindow`, `toggleFullscreen`)
- [x] Window chrome (`titlebarTransparent`, `windowBackground`, traffic-light position)
- [x] macOS menu bar with the standard shortcuts (`appName`)
- [ ] App-declared menus and menu callbacks
- [x] Background launch (`focus`, `show`, `activateWindow`)
- [x] Last window close, ⌘Q, and the Dock's Quit, logout and restart quit the process
- [x] Runtime errors keep the macOS window alive and show a stack overlay
- [x] Debug frame overlay (`debugFrameOverlay` / `setDebugFrameOverlay`)
- [ ] Canvas element
- [x] Multiple windows (several windows on one app, a document per window, `window.open`, rendering into a window with Solid `render(code, container)` and React `createRoot(container)`)
- [x] JS remount on a full reload under `ghia dev` (`render()` keeps the native window)
- [x] Solid component hot updates under `ghia dev` (solid-refresh; local signal state resets)
- [x] React Fast Refresh under `ghia dev` (`@ghia/react/vite`)
- [ ] Hot reload of the native `.node` addon. `bun run dev` rebuilds and restarts. Native modules cannot unload.
- [x] Native `motion.div` transitions with deterministic frame capture
- [x] `AnimatePresence` exit transitions for `motion.div`

## Documentation

See [AGENTS.md](../AGENTS.md) for detailed architecture, communication flow, and contributing guide.

## License

[Apache-2.0](../LICENSE). See [NOTICE](../NOTICE).
