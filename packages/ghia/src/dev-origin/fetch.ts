import { STATUS_CODES, type IncomingMessage, type ServerResponse } from "node:http"
import { InProcessRequest, InProcessResponse, InProcessSocket } from "./in-process-http.js"

export interface DevFetchServer {
  readonly middlewares: {
    handle(request: IncomingMessage, response: ServerResponse, out: (error?: unknown) => void): void
  }
}

type RealFetch = typeof globalThis.fetch

type Hop = {
  readonly url: URL
  readonly method: string
  readonly headers: Headers
  readonly body: Uint8Array | undefined
}

const BODYLESS_STATUSES = new Set([204, 205, 304])
const REDIRECT_STATUSES = new Set([301, 302, 303, 307, 308])
const MAX_REDIRECTS = 20
const REQUEST_BODY_HEADERS = ["content-type", "content-length", "content-encoding", "content-language", "content-location"]

/**
 * Makes `fetch` of a URL on the origin of `location` (the native shell's, `http://localhost/` by default) run `server.middlewares` in this process,
 * as a browser's `fetch` reaches the dev server it was loaded from. Any other URL goes to the `fetch` that was installed before. Returns the undo.
 */
export function installDevFetch(server: DevFetchServer): () => void {
  const original = globalThis.fetch
  const devFetch = Object.assign(
    function fetch(input: string | URL | Request, init?: RequestInit): Promise<Response> {
      const url = devOriginUrl(input instanceof Request ? input.url : String(input))
      if (url === undefined) return original(input, init)
      return fetchFromDevOrigin(server, original, url, input, init)
    },
    original
  )
  globalThis.fetch = devFetch
  return () => {
    if (globalThis.fetch === devFetch) globalThis.fetch = original
  }
}

/** The URL `text` points at when it is on the origin of `location`; undefined for another origin, an unparsable URL, or a runtime without `location`. */
function devOriginUrl(text: string): URL | undefined {
  const location = Reflect.get(globalThis, "location") as { readonly href: string } | undefined
  if (location === undefined) return undefined
  const base = location.href
  if (!URL.canParse(text, base)) return undefined
  const url = new URL(text, base)
  return url.origin === new URL(base).origin ? url : undefined
}

async function fetchFromDevOrigin(
  server: DevFetchServer,
  original: RealFetch,
  url: URL,
  input: string | URL | Request,
  init: RequestInit | undefined
): Promise<Response> {
  const request = input instanceof Request ? new Request(input, init) : new Request(url.href, init)
  const hasBody = request.method !== "GET" && request.method !== "HEAD"
  let hop: Hop = {
    url,
    method: request.method,
    headers: new Headers(request.headers),
    body: hasBody ? new Uint8Array(await request.arrayBuffer()) : undefined,
  }
  let redirected = false

  for (let hops = 0; ; hops++) {
    const devUrl = devOriginUrl(hop.url.href)
    const response =
      devUrl === undefined
        ? await original(hop.url.href, { method: hop.method, headers: hop.headers, body: hop.body, redirect: request.redirect, signal: request.signal })
        : await serve(server, hop, request.signal)
    const location = response.headers.get("location")
    if (!REDIRECT_STATUSES.has(response.status) || location === null || request.redirect === "manual") {
      return describe(response, devUrl === undefined ? undefined : hop.url, redirected)
    }
    await response.body?.cancel()
    if (request.redirect === "error") throw new TypeError(`${hop.url.href} redirected to ${location}, and redirect is "error"`)
    if (hops === MAX_REDIRECTS) throw new TypeError(`${request.url} redirected more than ${MAX_REDIRECTS} times`)
    hop = redirectHop(hop, response.status, new URL(location, hop.url))
    redirected = true
  }
}

function redirectHop(previous: Hop, status: number, url: URL): Hop {
  const headers = new Headers(previous.headers)
  if (url.origin !== previous.url.origin) headers.delete("authorization")
  const toGet = (status === 303 && previous.method !== "GET" && previous.method !== "HEAD") || ((status === 301 || status === 302) && previous.method === "POST")
  if (!toGet) return { url, method: previous.method, headers, body: previous.body }
  for (const name of REQUEST_BODY_HEADERS) headers.delete(name)
  return { url, method: "GET", headers, body: undefined }
}

/** A Response from `new Response()` has an empty `url` and `redirected` false; a browser's fetch sets them to the last URL and whether any hop redirected. */
function describe(response: Response, url: URL | undefined, redirected: boolean): Response {
  if (url !== undefined) {
    const final = new URL(url)
    final.hash = ""
    Object.defineProperty(response, "url", { value: final.href, configurable: true })
  }
  if (redirected) Object.defineProperty(response, "redirected", { value: true, configurable: true })
  return response
}

function serve(server: DevFetchServer, hop: Hop, signal: AbortSignal): Promise<Response> {
  const headers: Record<string, string> = {
    accept: "*/*",
    "sec-fetch-dest": "empty",
    "sec-fetch-mode": "cors",
    "sec-fetch-site": "same-origin",
    ...Object.fromEntries(hop.headers),
    host: hop.url.host,
  }
  if (hop.body !== undefined && headers["content-length"] === undefined) headers["content-length"] = String(hop.body.byteLength)
  const target = hop.url.pathname + hop.url.search
  const outgoing = new InProcessResponse()
  const socket = new InProcessSocket((error) => {
    // A response that ended keeps draining what it buffered; the close handler ends the exchange when it finishes.
    if (outgoing.writableEnded) return
    outgoing.abort(
      error === undefined ? new TypeError("The connection was destroyed") : new TypeError("The connection was destroyed with an error", { cause: error })
    )
  })
  const incoming = new InProcessRequest({ url: target, method: hop.method, headers, body: hop.body, socket })
  outgoing.req = incoming as unknown as IncomingMessage
  outgoing.socket = socket
  outgoing.connection = socket

  return new Promise<Response>((resolve, reject) => {
    let answered = false
    const answer = (action: () => Response) => {
      if (answered) return
      answered = true
      try {
        resolve(action())
      } catch (error) {
        reject(error)
      }
    }
    const fail = (error: unknown) => {
      if (answered) return
      answered = true
      reject(error)
    }
    const abort = () => outgoing.abort(signal.reason)
    if (signal.aborted) return reject(signal.reason)
    signal.addEventListener("abort", abort, { once: true })
    outgoing.once("close", () => {
      signal.removeEventListener("abort", abort)
      incoming.endExchange(!outgoing.writableFinished)
      fail(signal.aborted ? signal.reason : (outgoing.failure ?? new TypeError("The connection was closed before a response")))
    })
    outgoing.once("headers", () => answer(() => toResponse(hop.method, outgoing)))
    // Connect hands `out` the error of the chain or, after the last middleware, nothing or null (`next(null)`): any falsy value is no error, what finalhandler turns into a 404 on a real server.
    const out = (error?: unknown) => {
      // Asynchronous as finalhandler's is (Vite's connect calls `out` through setImmediate): `next()` followed by `res.setHeader(...)` in the same tick must not throw, and a head written in that tick is seen by the checks below.
      queueMicrotask(() => {
        if (outgoing.destroyed) return
        if (outgoing.headersSent) {
          if (outgoing.writableEnded) return
          outgoing.abort(
            error ? new TypeError(`${target} failed after its response started`, { cause: error }) : new TypeError(`${target} was not answered`)
          )
          return
        }
        if (!error) answer(() => new Response("Not Found", { status: 404, statusText: "Not Found" }))
        else answer(() => new Response(error instanceof Error ? error.message : String(error), { status: 500, statusText: "Internal Server Error" }))
        // The answer is not the middleware's response: the exchange is over without being dropped, and a long-lived signal keeps no listener.
        signal.removeEventListener("abort", abort)
        incoming.endExchange(false)
        outgoing.end()
      })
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
  if (bodyless) outgoing.discardBody()
  // A status Node has no phrase for gets the empty statusText a browser reports.
  const statusText = outgoing.statusMessage ?? STATUS_CODES[outgoing.statusCode]
  return new Response(bodyless ? null : outgoing.body, { status: outgoing.statusCode, statusText, headers })
}
