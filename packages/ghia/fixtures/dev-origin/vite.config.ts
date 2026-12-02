import { defineConfig } from "vite"
import { ghia } from "ghia"

export default defineConfig({
  plugins: [
    {
      name: "dev-origin-fixture-first",
      configureServer: {
        order: "pre",
        handler(server) {
          server.ws.on("pre-ping", (data) => console.log(`PRE_RECEIVED ${JSON.stringify(data)}`))
        },
      },
    },
    ghia({ entry: "main.ts" }),
    {
      name: "dev-origin-fixture",
      configureServer(server) {
        server.middlewares.use("/hello", (request, response) => {
          response.statusCode = 200
          response.setHeader("Content-Type", "text/plain")
          response.end(`hello from ${request.method} ${request.url}`)
        })
        server.ws.on("ping-from-app", (data) => {
          console.log(`PLUGIN_RECEIVED ${JSON.stringify(data)}`)
          server.ws.send({ type: "custom", event: "pong-from-plugin", data })
          server.ws.send({ type: "full-reload" })
        })
      },
    },
  ],
})
