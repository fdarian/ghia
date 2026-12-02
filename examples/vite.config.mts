import { defineConfig, type Plugin } from "vite"
import { ghia } from "ghia"
import { react } from "@ghia/react/vite"
import { solid } from "@ghia/solid/vite"
import stylex from "@stylexjs/unplugin"

// Both frameworks compile .tsx, and they cannot both claim a file: Solid takes examples/solid,
// React takes every other example. They share one `ghia` environment, so the split is by file.
const solidFiles = [`${import.meta.dirname}/solid/**`, /\/lexical\/[^/]*\.solid\.tsx$/]

/** `import icon from "./icon.svg" with { type: "text" }` is what Bun reads; Vite reads `?raw`. */
function textImports(): Plugin {
  return {
    name: "examples:text-imports",
    resolveId: {
      order: "pre",
      async handler(source, importer, options) {
        // An entry point has no import attributes.
        if (options.attributes?.type !== "text") return
        return this.resolve(`${source}?raw`, importer, options)
      },
    },
  }
}

// StyleX collects the CSS of the files that import it (and only those: the plugin skips every other file). It serves that CSS
// to a page over HTTP, which `ghia dev` (a Vite server in middleware mode, no listener) never reaches, so the same CSS the
// plugin would write at build time is handed over as a module: `import css from "virtual:stylex-css"` in the file that renders it.
// The CSS is complete only once every StyleX file is transformed, and when that is differs by mode. `ghia dev`'s module runner
// loads modules in import order, so a file that imports the StyleX files before the virtual module reads it whole at load time.
// A build loads modules in parallel (the virtual module is loaded while the StyleX files are still being transformed), so the
// module exports a placeholder there and `generateBundle`, after every transform, writes the CSS over its literal in the chunks.
const stylexPlugin = stylex.vite({ useCSSLayers: true })
const STYLEX_CSS_ID = "virtual:stylex-css"
const STYLEX_CSS_PLACEHOLDER = "__GHIA_STYLEX_CSS_PLACEHOLDER__"
const STYLEX_CSS_PLACEHOLDER_LITERAL = new RegExp(`(["'\`])${STYLEX_CSS_PLACEHOLDER}\\1`, "g")
const STYLEX_CSS_MODULE_ID = `\0${STYLEX_CSS_ID}`
function stylexCss(): Plugin {
  return {
    name: "examples:stylex-css",
    resolveId(source) {
      if (source === STYLEX_CSS_ID) return STYLEX_CSS_MODULE_ID
    },
    load(id) {
      if (id !== STYLEX_CSS_MODULE_ID) return
      if (this.environment.mode === "build") return `export default ${JSON.stringify(STYLEX_CSS_PLACEHOLDER)}`
      const css: string = stylexPlugin.__stylexCollectCss()
      if (css === "") throw new Error(`${STYLEX_CSS_ID} was imported before any StyleX file was transformed`)
      return `export default ${JSON.stringify(css)}`
    },
    generateBundle(_options, bundle) {
      const chunks = Object.values(bundle).filter((item) => item.type === "chunk" && item.moduleIds.includes(STYLEX_CSS_MODULE_ID))
      if (chunks.length === 0) return
      const css: string = stylexPlugin.__stylexCollectCss()
      if (css === "") throw new Error(`${STYLEX_CSS_ID} was imported, but no StyleX file was transformed`)
      const literal = JSON.stringify(css)
      for (const chunk of chunks) {
        if (chunk.type !== "chunk") continue
        const code = chunk.code.replace(STYLEX_CSS_PLACEHOLDER_LITERAL, () => literal)
        if (code === chunk.code) throw new Error(`${STYLEX_CSS_ID} is in ${chunk.fileName}, but its placeholder is not in the chunk's code`)
        // Assigning marks the chunk as modified in Rolldown, which empties its `modules`; only a chunk that changed is assigned.
        chunk.code = code
      }
    },
  }
}

// The entry comes from the command line: `ghia dev chat.main.tsx`, `ghia dev solid/main.tsx`.
export default defineConfig({
  environments: {
    ghia: {
      resolve: {
        // The `ghia` environment inlines every dependency, which suits packages written for a page.
        // safe-mdx's tree is written for Node: a CommonJS member Vite's module runner cannot run,
        // and a `browser` build of decode-named-character-reference that calls document.createElement.
        external: ["safe-mdx"],
      },
    },
  },
  plugins: [
    ghia(),
    textImports(),
    stylexPlugin,
    stylexCss(),
    react({ exclude: [/\/node_modules\//, ...solidFiles] }),
    solid({ include: solidFiles }),
  ],
})
