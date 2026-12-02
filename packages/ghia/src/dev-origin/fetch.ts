import type { IncomingMessage, ServerResponse } from "node:http"
import { InProcessRequest, InProcessResponse } from "./in-process-http.js"

export interface DevFetchServer {
  readonly middlewares: {
    handle(request: IncomingMessage, response: ServerResponse, out: (error?: unknown) => void): void
  }
}

const BODYLESS_STATUSES = new Set([204, 205, 304])

/**
 * Makes `fetch` of a URL on the origin of `location` (the native shell's, `http://localhost/` by default) run `server.middlewares` in this process,
 * as a browser's `fetch` reaches the dev server it was loaded from. Any other URL goes to the `fetch` that was installed before. Returns the undo.
 */
export function installDevFetch(server: DevFetchServer): () => void {
  const original = globalThis.fetch
  const devFetch = Object.assign(
    function fetch(input: string | URL | Request, init?: RequestInit): Promise<Response> {
      const url = devOriginUrl(input)
      if (url === undefined) return original(input, init)
      return serve(server, url, input instanceof Request ? new Request(input, init) : new Request(url.href, init))
    },
    original
  )
  globalThis.fetch = devFetch
  return () => {
    if (globalThis.fetch === devFetch) globalThis.fetch = original
  }
}

/** The URL `input` points at when it is on the origin of `location`; undefined for another origin, an unparsable URL, or a runtime without `location`. */
function devOriginUrl(input: string | URL | Request): URL | undefined {
  const location = Reflect.get(globalThis, "location") as { readonly href: string } | undefined
  if (location === undefined) return undefined
  const base = location.href
  const text = input instanceof Request ? input.url : String(input)
  if (!URL.canParse(text, base)) return undefined
  const url = new URL(text, base)
  return url.origin === new URL(base).origin ? url : undefined
}

async function serve(server: DevFetchServer, url: URL, request: Request): Promise<Response> {
  const hasBody = request.method !== "GET" && request.method !== "HEAD"
  const body = hasBody ? new Uint8Array(await request.arrayBuffer()) : undefined
  const headers: Record<string, string> = {
    "sec-fetch-dest": "empty",
    "sec-fetch-mode": "cors",
    "sec-fetch-site": "same-origin",
    ...Object.fromEntries(request.headers),
    host: url.host,
  }
  const target = url.pathname + url.search
  const incoming = new InProcessRequest({ url: target, method: request.method, headers, body })
  const outgoing = new InProcessResponse()

  return new Promise<Response>((resolve, reject) => {
    const signal = request.signal
    const abort = () => {
      outgoing.destroy()
      reject(signal.reason)
    }
    if (signal.aborted) return abort()
    signal.addEventListener("abort", abort, { once: true })
    const settle = (action: () => void) => {
      signal.removeEventListener("abort", abort)
      action()
    }
    outgoing.once("finish", () => settle(() => resolve(toResponse(request.method, outgoing))))
    outgoing.once("error", (error) => settle(() => reject(error)))
    // Connect hands `out` the error of the chain or, after the last middleware, nothing: what finalhandler turns into a 500 or a 404 on a real server.
    const out = (error?: unknown) => {
      if (outgoing.headersSent) return settle(() => reject(error ?? new Error(`${target} was not answered`)))
      if (error === undefined) return settle(() => resolve(new Response("Not Found", { status: 404, statusText: "Not Found" })))
      const message = error instanceof Error ? error.message : String(error)
      settle(() => resolve(new Response(message, { status: 500, statusText: "Internal Server Error" })))
    }
    // The in-process pair implements what the middlewares use of the Node types, not all of them.
    server.middlewares.handle(incoming as unknown as IncomingMessage, outgoing as unknown as ServerResponse, out)
  })
}

function toResponse(method: string, outgoing: InProcessResponse): Response {
  const headers = new Headers()
  for (const [name, value] of Object.entries(outgoing.getHeaders())) {
    if (typeof value === "object") for (const item of value) headers.append(name, item)
    else headers.set(name, String(value))
  }
  const bodyless = method === "HEAD" || BODYLESS_STATUSES.has(outgoing.statusCode)
  return new Response(bodyless ? null : outgoing.body, { status: outgoing.statusCode, statusText: outgoing.statusMessage, headers })
}
