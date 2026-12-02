import { defineConfig } from "vite"
import { ghia } from "ghia"

const VIRTUAL = "virtual:html-tags-head"

export default defineConfig({
  plugins: [
    ghia({ entry: "main.ts" }),
    {
      name: "html-tags-fixture",
      resolveId(id) {
        if (id === VIRTUAL) return `\0${VIRTUAL}`
      },
      load(id) {
        if (id === `\0${VIRTUAL}`) return 'globalThis.__order.push("module-src")'
      },
      configureServer(server) {
        server.middlewares.use("/injected.css", (_request, response) => {
          response.setHeader("Content-Type", "text/css")
          response.end(".link-sheet { color: blue }")
        })
        server.middlewares.use("/classic.js", (_request, response) => {
          response.setHeader("Content-Type", "text/javascript")
          response.end('globalThis.__order.push("classic-src")')
        })
      },
      transformIndexHtml() {
        return [
          { tag: "script", attrs: { type: "module", src: `/@id/${VIRTUAL}` }, injectTo: "head" },
          { tag: "script", attrs: { type: "module" }, children: 'globalThis.__order.push("module-inline")', injectTo: "head" },
          { tag: "script", attrs: { type: "module" }, children: 'globalThis.__order.push("module-inline")', injectTo: "head" },
          { tag: "script", children: 'globalThis.__order = ["classic-inline"]', injectTo: "head-prepend" },
          { tag: "script", attrs: { src: "/classic.js" }, injectTo: "head" },
          { tag: "style", children: ".style-sheet { color: red }", injectTo: "head" },
          { tag: "link", attrs: { rel: "stylesheet", href: "/injected.css" }, injectTo: "head" },
          { tag: "meta", attrs: { name: "injected" }, injectTo: "head" },
          { tag: "meta", attrs: { name: "injected-again" }, injectTo: "head" },
        ]
      },
    },
  ],
})
