import type {} from "vitest/config"
import { existsSync, readFileSync, realpathSync } from "node:fs"
import { join, resolve } from "node:path"
import { fileURLToPath } from "node:url"
import { createRunnableDevEnvironment, DevEnvironment, type Plugin, type ResolvedConfig } from "vite"
import { cssPlugins } from "./css.js"
import { forwardDevSocket } from "./dev-origin/ws.js"
import { inlineDevFontUrls } from "./font-urls.js"
import { SERVER_PORT_SLOT_KEY } from "./protocol.js"
import { createUiHotChannel, type UiHotChannel } from "./ui-channel.js"
import { WorkerHotChannel } from "./worker-channel.js"
import { readWorkerBuild, workerPlugin } from "./workers.js"

export const ENVIRONMENT_NAME = "ghia"
export const SERVER_ENVIRONMENT_NAME = "server"
export const PLUGIN_NAME = "ghia"

const SERVER_PORT_MODULE = "virtual:ghia/server"
const SERVER_MAIN_MODULE = "virtual:ghia/server-main"
export const APP_ID_MODULE = "virtual:ghia/app-id"
export const DOM_GLOBALS_MODULE = "@ghia/native/dom-globals"
export const PRELUDE_MODULE = "virtual:ghia/prelude"
const RESOLVED_PREFIX = "\0"

export interface GhiaOptions {
  /**
   * The app entry, relative to the Vite root. It is the single input of the `ghia` build.
   * `ghia dev` and `ghia build` need it, unless the command line names one; vitest does not.
   */
  entry?: string
  /**
   * The server entry, relative to the Vite root. It runs in a Worker, in its own `server`
   * environment, and exports `default function serve(port: MessagePort): () => void`: it wires
   * an RPC handler to the port and returns a function that detaches it. The UI reaches the other
   * end of the port through `serverPort` from `virtual:ghia/server`.
   */
  server?: string
  /**
   * Where `ghia build` writes the compiled executable, relative to the Vite root; the default is
   * `app` inside the build's output directory.
   */
  compile?: { outfile?: string }
  /**
   * Names the app's data directory, `~/Library/Application Support/<appId>`, where `localStorage` keeps its file. It is
   * a single directory name: no slash. The default is the `name` in the `package.json` of the Vite root (`@scope/app`
   * becomes `scope-app`); an app with neither has an in-memory `localStorage`.
   */
  appId?: string
}

export interface GhiaPluginApi {
  /** Absolute, symlink-resolved path of the entry; undefined without the `entry` option. Set once the config is resolved. */
  readonly entry: string | undefined
  /** Absolute, symlink-resolved path of the server entry; undefined without the `server` option. */
  readonly server: string | undefined
  /** The channel of the `ghia` environment's module runner; `ghia dev` takes over its full reloads. */
  readonly uiChannel: UiHotChannel
  /** The transport of the `server` environment's module runner. Needs the `server` option. */
  readonly serverChannel: WorkerHotChannel
  /** Absolute path of the `compile.outfile` option; undefined when it is not set. Set once the config is resolved. */
  readonly compileOutfile: string | undefined
  /**
   * How a framework plugin registers itself in `configResolved`, whatever the order of the plugins. The adapter's
   * registration module is one of its `imports`: the adapter is the document's node factory, so it loads before any
   * script (an HTML script in `ghia dev` included) reads the document. `ghia()` chooses when it builds the entry and
   * `virtual:ghia/prelude`, once the entry is final, see `preludeImportsFor`. A registration replaces an earlier one of
   * the same `name`: the same plugin objects resolve again for each environment of a builder and for a server restart.
   */
  registerPreludeCandidate(candidate: PreludeCandidate): void
  /** The app id the runtime gets: the `appId` option, else the package name; undefined when there is neither. Set once the config is resolved. */
  readonly appId: string | undefined
}

export type PreludeCandidate = {
  /** The framework, for the error that names the candidates. */
  readonly name: string
  /** Modules imported right after `@ghia/native/dom-globals`, in order. */
  readonly imports: readonly string[]
  /** Whether the framework compiles this entry (its `include` and `exclude`). */
  compiles(entry: string): boolean
}

/**
 * One framework registered loads its adapter whatever its filter says (a filter that excludes the entry
 * still leaves one adapter to load); several are told apart by the entry. The adapter is the document's node factory and
 * two adapters make `document.createElement` ambiguous, so an entry no one or more than one of them compiles is an error.
 */
function preludeImportsFor(candidates: readonly PreludeCandidate[], entry: string | undefined): readonly string[] {
  if (candidates.length === 0) return []
  if (candidates.length === 1) return candidates[0].imports
  const names = candidates.map((candidate) => candidate.name).join(", ")
  if (entry === undefined) throw new Error(`Several frameworks are registered (${names}) and the app has no entry to tell which one it loads. An app loads one adapter.`)
  const chosen = candidates.filter((candidate) => candidate.compiles(entry))
  if (chosen.length === 1) return chosen[0].imports
  const which = chosen.length === 0 ? "none of them compiles" : `${chosen.map((candidate) => candidate.name).join(" and ")} compile`
  throw new Error(`Several frameworks are registered (${names}) and ${which} the entry ${entry}. An app loads one adapter: set include and exclude so that exactly one framework compiles the entry.`)
}

export const ENTRY_FILE_NAMES: Record<string, string> = {
  [ENVIRONMENT_NAME]: "main.js",
  [SERVER_ENVIRONMENT_NAME]: "server.js",
}

const importOf = (id: string) => `import ${JSON.stringify(id)};`
const DOM_GLOBALS_IMPORT = importOf(DOM_GLOBALS_MODULE)
const APP_ID_IMPORT = importOf(APP_ID_MODULE)
// Read by `@ghia/native` (js/shell/storage.ts) when `localStorage` is first used.
const APP_ID_SLOT_KEY = "@ghia/native/app-id"

const FONT_FILE = /\.(?:ttf|otf|ttc|woff2?)$/i

const UI_CONDITIONS = ["browser", "import", "module", "default"]
const NATIVE_PACKAGE = "@ghia/native"

const inlineFonts = (file: string): boolean | undefined => (FONT_FILE.test(file) ? true : undefined)

const TEST_SETUP_FILE = fileURLToPath(new URL("./test-setup.js", import.meta.url))

/**
 * Defines the `ghia` environment: the UI process of a Ghia app, which behaves like a browser
 * page (browser export conditions, `window`) but runs inside Bun next to the native addon.
 *
 * Under vitest there is no `ghia` environment: the test environment gets the same resolve
 * settings and inlines every dependency, and `@ghia/native/dom-globals` loads before every test file.
 */
export function ghia(options: GhiaOptions = {}): [Plugin<GhiaPluginApi>, Plugin, Plugin, ...ReturnType<typeof cssPlugins>] {
  return [ghiaPlugin(options), workerPlugin([ENVIRONMENT_NAME, SERVER_ENVIRONMENT_NAME]), fontUrlPlugin(), ...cssPlugins(ENVIRONMENT_NAME)]
}

function ghiaPlugin(options: GhiaOptions): Plugin<GhiaPluginApi> {
  const underVitest = process.env.VITEST !== undefined
  let entry: string | undefined
  let serverEntry: string | undefined
  let compileOutfile: string | undefined
  let appId: string | undefined
  const preludeCandidates = new Map<string, PreludeCandidate>()
  const uiChannel = createUiHotChannel()
  const serverChannel = options.server === undefined ? undefined : new WorkerHotChannel()

  return {
    name: PLUGIN_NAME,

    config: {
      // After the other plugins: vite-plugin-solid adds patterns to `test.server.deps.inline`,
      // and merging those into `true` afterwards would leave an array that holds a boolean.
      order: "post",
      handler(userConfig) {
        if (underVitest) {
          // Vitest loads node_modules dependencies with Node's own resolution, so a package with
          // `browser` and `node` builds would run its `node` build. The `ghia` environment inlines
          // every dependency, and the tests must resolve the same way.
          userConfig.test = {
            ...userConfig.test,
            setupFiles: [...(userConfig.test?.setupFiles ?? []), TEST_SETUP_FILE],
            server: { ...userConfig.test?.server, deps: { ...userConfig.test?.server?.deps, inline: true } },
          }
          return
        }
        // `dev()` and `build()` pass an entry from the command line as this very input, in the inline config.
        const input = userConfig.environments?.[ENVIRONMENT_NAME]?.build?.rolldownOptions?.input ?? options.entry
        // A Worker's own build (see `workers.ts`) bundles the Worker file in the server environment too, not the server entry.
        const serverInput = readWorkerBuild(userConfig)?.file ?? SERVER_MAIN_MODULE
        return {
          environments: {
            [ENVIRONMENT_NAME]: {
              // `client` would get Vite's browser HMR client and no dependency externalization.
              consumer: "server",
              dev: {
                moduleRunnerTransform: true,
                createEnvironment: (name, config, context) => {
                  const environment = createRunnableDevEnvironment(name, config, { hot: true, transport: uiChannel })
                  // `ghia dev` is the only server with `ws: false`. This runs before any `configureServer`, so a plugin's `server.ws.on` is never dropped.
                  if (config.server.ws === false) forwardDevSocket(context.ws, environment.hot)
                  return environment
                },
              },
              resolve: {
                conditions: UI_CONDITIONS,
                noExternal: true,
                // The addon has to load natively. External is a prefix match, so the subpaths
                // follow, and the `browser` export (a wasm build) is never picked.
                external: [NATIVE_PACKAGE],
              },
              build: {
                rolldownOptions: { input },
              },
            },
            ...(serverChannel === undefined
              ? {}
              : {
                  [SERVER_ENVIRONMENT_NAME]: {
                    // Vite's server defaults apply: Node/Bun resolution, and dependencies in
                    // node_modules stay external so that Bun loads them natively.
                    consumer: "server" as const,
                    dev: {
                      moduleRunnerTransform: true,
                      createEnvironment: (name: string, config: ResolvedConfig) =>
                        new DevEnvironment(name, config, { hot: true, transport: serverChannel }),
                    },
                    build: {
                      // The `ghia` build runs first and empties the output directory.
                      emptyOutDir: false,
                      rolldownOptions: { input: serverInput },
                    },
                  },
                }),
          },
        }
      },
    },

    // A default the user can override: `config` would win over the user's own values.
    configEnvironment(name, environment) {
      if (underVitest) {
        // The `node` condition vitest adds is dropped: it would win over `browser` in a package whose exports
        // list the node build first. Every other condition other plugins added stays: vite-plugin-solid runs before
        // this hook (it is `enforce: "pre"`) and adds `solid`, which selects a library's JSX source, and
        // `development`, which selects the dev build of `solid-js`.
        const added = (environment.resolve?.conditions ?? []).filter(
          (condition) => condition !== "node" && !UI_CONDITIONS.includes(condition)
        )
        environment.resolve = { ...environment.resolve, conditions: [...UI_CONDITIONS, ...added] }
        return
      }
      if (name === "client") {
        // Vite always creates `client`, though nothing of a Ghia app runs in it (the UI is the `ghia` environment). Its
        // optimizer would scan every `*.html` under the root, and a page for a browser build (`examples/web.html`) pulls in
        // dependencies that the `ghia` environment resolves otherwise, which then fail to prebundle.
        if (environment.optimizeDeps?.noDiscovery !== undefined) return
        return { optimizeDeps: { noDiscovery: true } }
      }
      const entryFileName = ENTRY_FILE_NAMES[name]
      if (entryFileName === undefined) return
      const output = environment.build?.rolldownOptions?.output
      if (Array.isArray(output)) return
      return {
        build: {
          target: environment.build?.target ?? "esnext",
          // The build half of `fontUrlPlugin`: a font in the CSS of the app becomes a data URL, whatever its size.
          assetsInlineLimit: environment.build?.assetsInlineLimit ?? inlineFonts,
          rolldownOptions: {
            // Every chunk beside the entry: a Worker starts `./<name>.worker.js` relative to the chunk that holds the call, and
            // that chunk may be a lazy one.
            output: { entryFileNames: entryFileName, chunkFileNames: "[name]-[hash].js", ...output },
          },
        },
      }
    },

    configResolved(config) {
      const workerBuild = readWorkerBuild(config.inlineConfig)
      const input = config.environments[ENVIRONMENT_NAME]?.build.rolldownOptions?.input ?? options.entry
      // A Worker is not the app entry: no `dom-globals` import in front of it.
      if (input !== undefined && workerBuild === undefined) {
        if (typeof input !== "string") throw new Error(`The "${ENVIRONMENT_NAME}" build takes a single entry file, not ${JSON.stringify(input)}`)
        entry = realpathSync(resolve(config.root, input))
      }
      if (options.server !== undefined) {
        serverEntry = realpathSync(resolve(config.root, options.server))
      }
      if (options.compile?.outfile !== undefined) compileOutfile = resolve(config.root, options.compile.outfile)
      appId = resolveAppId(options.appId, config.root)
    },

    applyToEnvironment(environment) {
      if (underVitest) return true
      return environment.name === ENVIRONMENT_NAME || environment.name === SERVER_ENVIRONMENT_NAME
    },

    resolveId: {
      // Vite's own resolver runs before ordinary plugins, and it must not see the addon's ids.
      order: "pre",
      handler(id) {
        if (underVitest && (id === NATIVE_PACKAGE || id.startsWith(`${NATIVE_PACKAGE}/`))) {
          // Vitest decides what is external from the resolved path, and with the `browser`
          // condition that path is the wasm build. Node's own resolution finds the addon's loader.
          return { id: fileURLToPath(import.meta.resolve(id)), external: true }
        }
        if (id === APP_ID_MODULE && this.environment.name === ENVIRONMENT_NAME) {
          return RESOLVED_PREFIX + id
        }
        if (id === PRELUDE_MODULE && this.environment.name === ENVIRONMENT_NAME) {
          return RESOLVED_PREFIX + id
        }
        if (id === SERVER_PORT_MODULE && this.environment.name === ENVIRONMENT_NAME) {
          return RESOLVED_PREFIX + id
        }
        if (id === SERVER_MAIN_MODULE && this.environment.name === SERVER_ENVIRONMENT_NAME) {
          return RESOLVED_PREFIX + id
        }
      },
    },

    load(id) {
      if (id === RESOLVED_PREFIX + APP_ID_MODULE) {
        return appIdModule(appId)
      }
      if (id === RESOLVED_PREFIX + PRELUDE_MODULE) {
        return [APP_ID_IMPORT, DOM_GLOBALS_IMPORT, ...preludeImportsFor([...preludeCandidates.values()], entry).map(importOf)].join("\n") + "\n"
      }
      if (id === RESOLVED_PREFIX + SERVER_PORT_MODULE) {
        if (serverEntry === undefined) {
          throw new Error(
            `"${SERVER_PORT_MODULE}" was imported, but the ghia() plugin has no "server" option. Set server: "<server entry>" in your Vite config.`
          )
        }
        return this.environment.mode === "dev" ? devServerPortModule() : builtServerPortModule()
      }
      if (id === RESOLVED_PREFIX + SERVER_MAIN_MODULE) {
        if (serverEntry === undefined) throw new Error(`"${SERVER_MAIN_MODULE}" needs the "server" option`)
        return serverMainModule(serverEntry)
      }
    },

    transform: {
      order: "pre",
      handler(code, id) {
        if (this.environment.name !== ENVIRONMENT_NAME || id.split("?")[0] !== entry) return
        // Same line, so the line numbers of the source map stay right. The app id comes first: a module the entry imports may read `localStorage` while it loads.
        const imports = [...(appId === undefined ? [] : [APP_ID_IMPORT]), DOM_GLOBALS_IMPORT, ...preludeImportsFor([...preludeCandidates.values()], entry).map(importOf)]
        return { code: `${imports.join(" ")} ${code}`, map: null }
      },
    },

    api: {
      get entry() {
        return entry
      },
      get server() {
        return serverEntry
      },
      get compileOutfile() {
        return compileOutfile
      },
      registerPreludeCandidate(candidate: PreludeCandidate) {
        preludeCandidates.set(candidate.name, candidate)
      },
      get appId() {
        return appId
      },
      get uiChannel() {
        return uiChannel
      },
      get serverChannel() {
        if (serverChannel === undefined) throw new Error("The ghia() plugin has no \"server\" option")
        return serverChannel
      },
    },
  }
}

/**
 * A font in a `url()` of the CSS of a Ghia app is a `data:` URL, the one address that loads in `ghia dev`, in
 * a build and in the compiled executable (`@font-face` in a sheet reads it, see `docs/fork/stylesheets.md`): the
 * document has no base to resolve `/src/x.ttf` against and `ghia build` emits no assets. A build gets it from
 * `assetsInlineLimit` (see `configEnvironment`); the dev server answers a `url()` with a path from the root, which
 * this reads from the root, or from the public directory, and inlines.
 */
function fontUrlPlugin(): Plugin {
  let roots: string[] = []
  return {
    name: `${PLUGIN_NAME}:font-urls`,
    apply: "serve",
    applyToEnvironment: (environment) => environment.name === ENVIRONMENT_NAME,
    configResolved(config) {
      roots = [config.root, config.publicDir].filter((directory) => directory !== "")
    },
    transform: {
      order: "post",
      filter: { id: /\.(?:css|pcss|postcss|sss|scss|sass|less|styl|stylus)(?:\?|$)/ },
      handler(code) {
        const replaced = inlineDevFontUrls(code, roots)
        return replaced === code ? undefined : { code: replaced, map: null }
      },
    },
  }
}

function resolveAppId(option: string | undefined, root: string): string | undefined {
  if (option !== undefined) {
    assertAppId(option, "The appId option of ghia()")
    return option
  }
  const manifest = join(root, "package.json")
  if (!existsSync(manifest)) return undefined
  const name: unknown = JSON.parse(readFileSync(manifest, "utf8")).name
  if (typeof name !== "string") return undefined
  const id = name.replace(/^@/, "").replace("/", "-")
  assertAppId(id, `The name in ${manifest}, the default appId,`)
  return id
}

function assertAppId(id: string, subject: string): void {
  if (id === "" || id === "." || id === ".." || /[/\\\0]/.test(id)) {
    throw new Error(`${subject} cannot name a directory (${JSON.stringify(id)}): set appId in ghia() to a name without slashes`)
  }
}

/** Sets the slot before `@ghia/native` loads: the app's own modules, and the libraries they import, may read `localStorage` while they load. */
function appIdModule(appId: string | undefined): string {
  if (appId === undefined) return "export {}\n"
  return `globalThis[Symbol.for(${JSON.stringify(APP_ID_SLOT_KEY)})] = ${JSON.stringify(appId)}\n`
}

/** `ghia dev` starts the Worker and parks the UI's end of the channel in a slot before the UI entry loads. */
function devServerPortModule(): string {
  return `const port = globalThis[Symbol.for(${JSON.stringify(SERVER_PORT_SLOT_KEY)})]
if (port === undefined) throw new Error("${SERVER_PORT_MODULE} was loaded outside \`ghia dev\`, which starts the server Worker")
export const serverPort = port
`
}

function builtServerPortModule(): string {
  return `const channel = new MessageChannel()
const worker = new Worker(new URL("./server.js", import.meta.url))
// Without this a Worker that fails to start leaves the UI waiting on a port nobody answers.
worker.addEventListener("error", (event) => reportError(new Error("The server Worker failed: " + event.message)))
worker.postMessage({ serverPort: channel.port2 }, [channel.port2])
export const serverPort = channel.port1
`
}

function serverMainModule(serverEntry: string): string {
  return `import serve from ${JSON.stringify(serverEntry)}
addEventListener("message", (event) => serve(event.data.serverPort), { once: true })
`
}
