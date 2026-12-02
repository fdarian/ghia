import type { HotPayload, NormalizedHotChannel, Plugin, ViteDevServer } from "vite"
import { ENVIRONMENT_NAME } from "../plugin.js"

type Listener = (data: unknown, client: unknown) => void

// Events of Vite's own socket server, and the `vite:` events Vite's HMR protocol sends between its client and the server: these describe the browser
// client environment, which ghia dev does not have, so they stay with the object Vite made.
const VITE_EVENTS = new Set(["connection", "error", "headers", "listening", "message"])

function isViteEvent(event: string): boolean {
  return VITE_EVENTS.has(event) || event.startsWith("vite:")
}

/**
 * Lets a plugin talk to the app through `server.ws` as it does to a browser: `server.ws.send({ type: "custom", ... })` reaches the app's
 * `import.meta.hot.on`, and the app's `import.meta.hot.send` reaches `server.ws.on`. Payloads of any other type are dropped, as before.
 *
 * `server.ws` is changed in place, not replaced: plugins captured `server` in `configureServer` and read `.ws` when they use it, and with
 * `server.ws: false` Vite makes this object for this server alone and nothing else uses it, because the app's `ghia` environment (`hot`) is the
 * only client `ghia dev` has.
 */
export function forwardDevSocket(server: Pick<ViteDevServer, "ws">, hot: NormalizedHotChannel): void {
  const socket = server.ws
  const viteOn: (event: string, listener: Listener) => void = socket.on.bind(socket)
  const viteOff: (event: string, listener: Listener) => void = socket.off.bind(socket)

  socket.send = (...args: unknown[]) => {
    const first = args[0]
    if (typeof first === "string") {
      hot.send(first, args[1])
      return
    }
    const payload = first as HotPayload
    if (payload.type === "custom") hot.send(payload)
  }
  socket.on = ((event: string, listener: Listener) => {
    if (isViteEvent(event)) viteOn(event, listener)
    else hot.on(event, listener)
  }) as typeof socket.on
  socket.off = ((event: string, listener: Listener) => {
    if (isViteEvent(event)) viteOff(event, listener)
    else hot.off(event, listener)
  }) as typeof socket.off
}

/**
 * Forwards the socket before the `configureServer` hooks of the other plugins run: a plugin registers its `server.ws.on` listeners there, and
 * Vite's noop `on` would drop them if the socket were changed after `createServer` returned.
 */
export function devSocketPlugin(): Plugin {
  return {
    name: "ghia:dev-socket",
    configureServer: {
      order: "pre",
      handler(server) {
        const environment = server.environments[ENVIRONMENT_NAME]
        if (environment === undefined) throw new Error(`The "${ENVIRONMENT_NAME}" environment is missing`)
        forwardDevSocket(server, environment.hot)
      },
    },
  }
}
