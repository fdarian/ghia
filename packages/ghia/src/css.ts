import { existsSync, readdirSync } from "node:fs"
import { join, relative, resolve, sep } from "node:path"
import { isCSSRequest, type Plugin, type ResolvedConfig, type Rolldown } from "vite"
import { inlineDevFontUrls } from "./font-urls.js"

const STYLES_MODULE = "@ghia/native/imported-styles"
// A CSS file inside a package that cannot see `@ghia/native` (a strict pnpm layout) would not resolve the bare import from its own
// location; a virtual module resolves it from the app's root instead, like `virtual:ghia/app-id` does for the entry.
const DEV_STYLES_MODULE = "virtual:ghia/imported-styles"
const RESOLVED_PREFIX = "\0"

/** The requests whose result is not a stylesheet to apply: Vite turns them into a string, a URL or a Worker, or serves them as plain CSS text. */
const NOT_A_SHEET = /[?&](?:inline|raw|url|worker|sharedworker|direct)\b|[?&]commonjs-proxy/
const SHEBANG = /^#![^\n]*\n/
const INLINE_SOURCE_MAP = /\/\/# sourceMappingURL=data:application\/json[^\n]*(?=\s*$)/
const PLAIN_CSS_CODE = "export {}"

function isImportedStyle(id: string): boolean {
  return isCSSRequest(id) && !NOT_A_SHEET.test(id)
}

/**
 * Makes a bare `import "./x.css"` (any CSS language Vite handles, CSS modules too) apply as a stylesheet
 * in the `ghia` environment, through `updateStyle` of `@ghia/native/imported-styles`: in dev from a module
 * that updates the sheet on HMR, in a build from a call at the top of each chunk. The CSS becomes code, so no `.css`
 * file is written; the other assets a build emits that are not inlined are written to `dist/assets`, though nothing in
 * Ghia serves their `/assets/...` URLs.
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
    resolveId: {
      // Vite's own resolver runs before ordinary plugins, and it must not see this id.
      order: "pre",
      handler(id) {
        if (id === DEV_STYLES_MODULE) return RESOLVED_PREFIX + id
      },
    },
    load(id) {
      if (id === RESOLVED_PREFIX + DEV_STYLES_MODULE) return `export { updateStyle, removeStyle } from ${JSON.stringify(STYLES_MODULE)}`
    },
    transform: {
      handler(code, id) {
        if (!isImportedStyle(id)) return
        const css = compiled.get(id)
        if (css === undefined) throw new Error(`The CSS of ${id} was not captured before vite:css-post ran`)
        compiled.delete(id)
        // Vite's own client does the same for a browser: a plain sheet accepts itself, a CSS module leaves the update to the
        // modules that import its class map. `vite:css-post` gives a plain sheet exactly `export {}` for a server consumer
        // and a CSS module its class map, whatever the file is called (`css.modules` can match any name). `vite:css-analysis`
        // marks plain CSS as self-accepting, and the runner needs the `accept()` to know what to re-import.
        const hot = code.trim() === PLAIN_CSS_CODE ? "import.meta.hot.accept()\n  " : ""
        const idJson = JSON.stringify(id)
        return {
          code: `${code}
import { updateStyle as __ghia_updateStyle, removeStyle as __ghia_removeStyle } from ${JSON.stringify(DEV_STYLES_MODULE)}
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

  let outputDirectory = ""
  let assetsDirectory = ""
  let urlAssets: ReadonlySet<string> = new Set()
  let generated = false
  let cssBeforeWrite: ReadonlySet<string> | undefined
  const cssFilesOfOutput = (): string[] =>
    [outputDirectory, join(outputDirectory, assetsDirectory)]
      .flatMap((directory) => (existsSync(directory) ? readdirSync(directory, { withFileTypes: true }) : []))
      .filter((entry) => entry.isFile() && entry.name.endsWith(".css"))
      .map((entry) => relative(outputDirectory, join(entry.parentPath, entry.name)).split(sep).join("/"))
  const build: Plugin = {
    name: "ghia:css-build",
    apply: "build",
    applyToEnvironment,
    configResolved(config: ResolvedConfig) {
      const options = config.environments[environmentName]?.build
      if (options === undefined) return
      outputDirectory = resolve(config.root, options.outDir)
      assetsDirectory = options.assetsDir
    },
    configEnvironment(name, environment) {
      if (name !== environmentName) return
      // `vite:asset` deletes every asset of a server consumer's build unless this is on, and the per-chunk CSS assets of
      // `vite:css-post` (which a plugin such as StyleX also appends to) are among them. `generateBundle` below turns them into code.
      return { build: { emitAssets: environment.build?.emitAssets ?? true } }
    },
    // The CSS files the output directory holds once Vite has emptied it and copied the public directory in, which is
    // before this hook: `vite:prepare-out-dir` runs its `renderStart` with `order: "pre"`. A build that does not write
    // (a Worker's nested build bundles in memory but shares the output directory) leaves nothing to compare.
    renderStart() {
      generated = false
      cssBeforeWrite = this.environment.config.build.write ? new Set(cssFilesOfOutput()) : undefined
    },
    // A plugin that writes a `.css` file itself after the bundle is generated (StyleX does when no CSS asset exists to
    // append to) is beyond `generateBundle`: the file lands in the output directory and nothing applies it.
    closeBundle() {
      const before = cssBeforeWrite
      cssBeforeWrite = undefined
      // After a failed build `closeBundle` still runs, without `generateBundle` having run: its error is the one to report.
      if (before === undefined || !generated) return
      const written = cssFilesOfOutput().filter((file) => !before.has(file) && !urlAssets.has(file))
      if (written.length === 0) return
      throw new Error(
        `A plugin wrote CSS to the output directory, where nothing applies it: ${written.join(", ")}. ` +
          "Import a CSS file from a module, so that the plugin appends its CSS to that file instead."
      )
    },
    generateBundle: {
      order: "post",
      handler(_options, bundle) {
        generated = true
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
            const css = assetText(asset)
            calls.push(`__ghia_updateStyle(${JSON.stringify(file)}, ${JSON.stringify(css)});`)
            consumed.add(file)
          }
          // Aliased like the dev module: a server build is not minified, and the chunk may bind `updateStyle` itself.
          const prefix = `import { updateStyle as __ghia_updateStyle } from ${JSON.stringify(STYLES_MODULE)}; ${calls.join(" ")}\n`
          const shebang = SHEBANG.exec(chunk.code)?.[0] ?? ""
          chunk.code = shebang + prefix + chunk.code.slice(shebang.length)
          // The prefix is a line of its own: the source map gets an unmapped line after the shebang, or at the top.
          const map = chunk.map
          if (map !== undefined && map !== null) {
            map.mappings = insertUnmappedLine(map.mappings, shebang !== "")
            // `sourcemap: "inline"` keeps the map as a comment in the code, which Rolldown wrote before this hook.
            if (INLINE_SOURCE_MAP.test(chunk.code)) chunk.code = chunk.code.replace(INLINE_SOURCE_MAP, `//# sourceMappingURL=${map.toUrl()}`)
          }
          if (chunk.sourcemapFileName !== null) {
            const mapAsset = bundle[chunk.sourcemapFileName]
            if (mapAsset !== undefined && mapAsset.type === "asset") {
              // Rolldown serialized the map before `generateBundle`; the file written is this string, not `chunk.map`.
              const written = JSON.parse(assetText(mapAsset)) as { mappings: string }
              written.mappings = insertUnmappedLine(written.mappings, shebang !== "")
              mapAsset.source = JSON.stringify(written)
            }
          }
        }
        for (const file of consumed) delete bundle[file]
        urlAssets = importedAssets(bundle)
        assertNoStrayCss(bundle, urlAssets)
      },
    },
  }

  return [capture, install, build]
}

function assetText(asset: Rolldown.OutputAsset): string {
  return typeof asset.source === "string" ? asset.source : new TextDecoder().decode(asset.source)
}

function insertUnmappedLine(mappings: string, afterFirstLine: boolean): string {
  if (!afterFirstLine) return `;${mappings}`
  const firstLineEnd = mappings.indexOf(";")
  return firstLineEnd === -1 ? `${mappings};` : `${mappings.slice(0, firstLineEnd)};${mappings.slice(firstLineEnd)}`
}

function importedAssets(bundle: Rolldown.OutputBundle): Set<string> {
  const files = new Set<string>()
  for (const chunk of Object.values(bundle)) {
    if (chunk.type !== "chunk" || chunk.viteMetadata === undefined) continue
    for (const file of chunk.viteMetadata.importedAssets) files.add(file)
  }
  return files
}

/**
 * CSS that no chunk applies is dropped by the build without a trace: a sheet only `import()`ed lives in a chunk of CSS
 * that Vite deletes (a server consumer gets `Promise.resolve({})`), and `build.cssCodeSplit: false` gathers every sheet
 * in one file that no chunk lists. The CSS a module takes as a URL (`?url`) is the exception: that is a file, written on purpose.
 */
function assertNoStrayCss(bundle: Rolldown.OutputBundle, urlAssets: ReadonlySet<string>): void {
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
