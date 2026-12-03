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

// StyleX collects the CSS of the files that import it (and only those: the plugin skips every other file). A build appends it to a
// CSS asset the app's bare `import "./x.css"` produced (the web's rule too), and `ghia build` turns CSS assets into code. `ghia dev`
// runs StyleX's dev runtime as a page would: it fetches `/virtual:stylex.css` and writes a `<style>` into the head.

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
    stylex.vite({ useCSSLayers: true }),
    react({ exclude: [/\/node_modules\//, ...solidFiles] }),
    solid({ include: solidFiles }),
  ],
})
