import { defineConfig } from "vite"
import { ghia } from "ghia"

Reflect.set(globalThis, "__inlined", [])

export default defineConfig({
  plugins: [
    ghia({ entry: "main.ts" }),
    {
      name: "html-identity-fixture",
      // Vite never transforms a module it externalizes, so a @ghia/native file that reaches `transform` is a second copy that the runner inlined.
      transform(_code, id) {
        if (id.includes("/native/dist/")) (Reflect.get(globalThis, "__inlined") as string[]).push(id)
      },
      transformIndexHtml() {
        return [{ tag: "style", children: ".injected { color: red }", injectTo: "head" }]
      },
    },
  ],
})
