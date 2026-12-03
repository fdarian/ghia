import type { HotPayload, NormalizedHotChannel, WebSocketServer } from "vite"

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
 * `ws` is changed in place, not replaced: plugins captured `server` in `configureServer` and read `.ws` when they use it. With `server.ws: false`
 * Vite makes this one object for the server and hands it to every environment, and the `client` environment keeps it as its hot channel
 * (`server.environments.client.hot === server.ws`). So an environment-aware plugin that sends to every environment reaches the app twice, once
 * through `ghia` and once through `client`, and a listener on `environments.client.hot` receives the app's messages. It runs when the `ghia`
 * environment is created, which is before any plugin's `configureServer`, so every `server.ws.on` a plugin registers there reaches the app.
 */
export function forwardDevSocket(socket: WebSocketServer, hot: NormalizedHotChannel): void {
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
