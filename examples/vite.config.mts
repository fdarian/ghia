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

// StyleX collects the CSS of the files that import it (and only those: the plugin skips every other file). A build needs nothing
// more: the plugin appends that CSS to a CSS asset the app's bare `import "./x.css"` produced (the web's rule too), and `ghia build`
// turns CSS assets into code. `ghia dev` serves StyleX's dev origin (its runtime, the CSS route and its update event), but the runtime
// writes its `<style>` into `document.head`, which cannot be written before the first `render()`, so an entry that awaits before
// rendering would lose StyleX's CSS until an edit. This bridge stays until the document can be written before the first render: the
// CSS the plugin collected is handed over as a module, `import css from "virtual:stylex-css"` in the file that renders it.
// `ghia dev`'s module runner loads modules in import order, so a file that imports the StyleX files before the virtual module reads
// the CSS whole at load time. A build exports an empty string, since the stylesheet already comes from the CSS asset.
const stylexPlugin = stylex.vite({ useCSSLayers: true })
const STYLEX_CSS_ID = "virtual:stylex-css"
const STYLEX_CSS_MODULE_ID = `\0${STYLEX_CSS_ID}`
function stylexCss(): Plugin {
  return {
    name: "examples:stylex-css",
    resolveId(source) {
      if (source === STYLEX_CSS_ID) return STYLEX_CSS_MODULE_ID
    },
    load(id) {
      if (id !== STYLEX_CSS_MODULE_ID) return
      if (this.environment.mode === "build") return `export default ""`
      const css: string = stylexPlugin.__stylexCollectCss()
      if (css === "") throw new Error(`${STYLEX_CSS_ID} was imported before any StyleX file was transformed`)
      return `export default ${JSON.stringify(css)}`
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
