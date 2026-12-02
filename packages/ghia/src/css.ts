import { isCSSRequest, type Plugin, type ResolvedConfig, type Rolldown } from "vite"
import { inlineDevFontUrls } from "./font-urls.js"

const STYLES_MODULE = "@ghia/native/imported-styles"

/** The requests whose result is not a stylesheet to apply: Vite turns them into a string, a URL or a Worker, or serves them as plain CSS text. */
const NOT_A_SHEET = /[?&](?:inline|raw|url|worker|sharedworker|direct)\b|[?&]commonjs-proxy/
const CSS_MODULE = /\.module\.\w+(?:\?|$)/

function isImportedStyle(id: string): boolean {
  return isCSSRequest(id) && !NOT_A_SHEET.test(id)
}

/**
 * Makes a bare `import "./x.css"` (any CSS language Vite handles, CSS modules too) apply as a stylesheet
 * in the `ghia` environment, through `updateStyle` of `@ghia/native/imported-styles`: in dev from a module
 * that updates the sheet on HMR, in a build from a call at the top of each chunk, so that `ghia build`
 * still emits JavaScript only.
 */
export function cssPlugins(environmentName: string): [Plugin, Plugin, Plugin] {
  const compiled = new Map<string, string>()
  let fontRoots: string[] = []
  const applyToEnvironment = (environment: { name: string }) => environment.name === environmentName

  // A normal-order transform runs after `vite:css` and before `vite:css-post`, which replaces the text with `export {}`
  // (or the class map of a CSS module) for a server consumer.
  const capture: Plugin = {
    name: "ghia:css-capture",
    apply: "serve",
    applyToEnvironment,
    configResolved(config: ResolvedConfig) {
      fontRoots = [config.root, config.publicDir].filter((directory) => directory !== "")
    },
    transform(css, id) {
      if (!isImportedStyle(id)) return
      // `fontUrlPlugin` rewrites CSS text only after `vite:css-post`, when a sheet is already `export {}`.
      compiled.set(id, inlineDevFontUrls(css, fontRoots))
    },
  }

  const install: Plugin = {
    name: "ghia:css-install",
    // After `vite:css-post` and before `vite:css-analysis` and `vite:import-analysis`, which read the code this appends. A hook
    // `order: "post"` would run after them, and import analysis would then have marked the module as not self-accepting.
    enforce: "post",
    apply: "serve",
    applyToEnvironment,
    transform: {
      handler(code, id) {
        if (!isImportedStyle(id)) return
        const css = compiled.get(id)
        if (css === undefined) throw new Error(`The CSS of ${id} was not captured before vite:css-post ran`)
        compiled.delete(id)
        // Vite's own client does the same for a browser: a plain sheet accepts itself, a CSS module leaves the update to the
        // modules that import its class map. `vite:css-analysis` marks plain CSS as self-accepting, and the runner needs the
        // `accept()` to know what to re-import.
        const hot = CSS_MODULE.test(id) ? "" : "import.meta.hot.accept()\n  "
        const idJson = JSON.stringify(id)
        return {
          code: `${code}
import { updateStyle as __ghia_updateStyle, removeStyle as __ghia_removeStyle } from ${JSON.stringify(STYLES_MODULE)}
__ghia_updateStyle(${idJson}, ${JSON.stringify(css)})
if (import.meta.hot) {
  ${hot}import.meta.hot.prune(() => __ghia_removeStyle(${idJson}))
}
`,
          map: null,
        }
      },
    },
  }

  const build: Plugin = {
    name: "ghia:css-build",
    apply: "build",
    applyToEnvironment,
    configEnvironment(name, environment) {
      if (name !== environmentName) return
      // `vite:asset` deletes every asset of a server consumer's build unless this is on, and the per-chunk CSS assets of
      // `vite:css-post` (which a plugin such as StyleX also appends to) are among them. `generateBundle` below turns them into code.
      return { build: { emitAssets: environment.build?.emitAssets ?? true } }
    },
    generateBundle: {
      order: "post",
      handler(_options, bundle) {
        const consumed = new Set<string>()
        for (const chunk of Object.values(bundle)) {
          if (chunk.type !== "chunk") continue
          const files = chunk.viteMetadata?.importedCss
          if (files === undefined || files.size === 0) continue
          const calls: string[] = []
          for (const file of files) {
            const asset = bundle[file]
            if (asset === undefined || asset.type !== "asset") {
              throw new Error(`${chunk.fileName} imports the CSS file ${file}, but the build did not emit it`)
            }
            const css = typeof asset.source === "string" ? asset.source : new TextDecoder().decode(asset.source)
            calls.push(`__ghia_updateStyle(${JSON.stringify(file)}, ${JSON.stringify(css)});`)
            consumed.add(file)
          }
          // Aliased like the dev module: a server build is not minified, and the chunk may bind `updateStyle` itself.
          // No newline: the lines of the chunk, and with them its source map, stay where they are.
          chunk.code = `import { updateStyle as __ghia_updateStyle } from ${JSON.stringify(STYLES_MODULE)}; ${calls.join(" ")} ${chunk.code}`
        }
        for (const file of consumed) delete bundle[file]
        assertNoStrayCss(bundle)
      },
    },
  }

  return [capture, install, build]
}

/**
 * CSS that no chunk applies is dropped by the build without a trace: a sheet only `import()`ed lives in a chunk of CSS
 * that Vite deletes (a server consumer gets `Promise.resolve({})`), and `build.cssCodeSplit: false` gathers every sheet
 * in one file that no chunk lists. The CSS a module takes as a URL (`?url`) is the exception: that is a file, written on purpose.
 */
function assertNoStrayCss(bundle: Rolldown.OutputBundle): void {
  const urlAssets = new Set<string>()
  for (const chunk of Object.values(bundle)) {
    if (chunk.type !== "chunk" || chunk.viteMetadata === undefined) continue
    for (const file of chunk.viteMetadata.importedAssets) urlAssets.add(file)
  }
  const stray = Object.values(bundle).filter(
    (output) => output.type === "asset" && output.fileName.endsWith(".css") && !urlAssets.has(output.fileName)
  )
  if (stray.length === 0) return
  throw new Error(
    `The build produced CSS that no chunk applies: ${stray.map((asset) => asset.fileName).join(", ")}. ` +
      "A stylesheet applies only where a module imports it statically (`import \"./x.css\"`), not through `import(\"./x.css\")` or a single `build.cssCodeSplit: false` file. " +
      "Import the CSS statically from a module."
  )
}
