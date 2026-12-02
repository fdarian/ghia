import type { IncomingMessage } from "node:http"
import { Readable, Writable } from "node:stream"

type HeaderValue = string | number | readonly string[]

export type InProcessRequestInit = {
  readonly url: string
  readonly method: string
  readonly headers: Record<string, string>
  readonly body: Uint8Array | undefined
  /** Called when a middleware destroys the connection of the request (`request.socket.destroy()`). */
  readonly onSocketDestroy: () => void
}

/** What `http-proxy-3`, Vite and connect read of `request.socket` and `request.connection`; no connection is opened. */
export class InProcessSocket {
  readonly remoteAddress = "127.0.0.1"
  readonly remotePort = 0
  readonly encrypted = false
  private gone = false

  constructor(private readonly onDestroy: () => void) {}

  get destroyed(): boolean {
    return this.gone
  }

  destroy(): this {
    if (this.gone) return this
    this.gone = true
    this.onDestroy()
    return this
  }

  setTimeout(): this {
    return this
  }
}

/** The part of `http.IncomingMessage` that Vite's dev middlewares, sirv and `server.proxy` read. */
export class InProcessRequest extends Readable {
  url: string
  readonly originalUrl: string
  readonly method: string
  readonly headers: Record<string, string>
  readonly rawHeaders: string[]
  readonly httpVersion = "1.1"
  readonly httpVersionMajor = 1
  readonly httpVersionMinor = 1
  readonly socket: InProcessSocket
  readonly connection: InProcessSocket

  constructor(init: InProcessRequestInit) {
    super()
    this.url = init.url
    this.originalUrl = init.url
    this.method = init.method
    this.headers = init.headers
    this.rawHeaders = Object.entries(init.headers).flat()
    this.socket = new InProcessSocket(init.onSocketDestroy)
    this.connection = this.socket
    if (init.body !== undefined && init.body.byteLength > 0) this.push(init.body)
    this.push(null)
  }

  override _read(): void {}
}

/**
 * The part of `http.ServerResponse` that Vite's dev middlewares, sirv and `server.proxy` use. The body is a `ReadableStream` fed from `_write`:
 * a write's callback waits until the stream has room, so a reader that stops reading stops the middleware.
 * `headers` is emitted once, when the head is final (`writeHead`, `flushHeaders`, the first write or `end`).
 */
export class InProcessResponse extends Writable {
  statusCode = 200
  statusMessage: string | undefined = undefined
  req: IncomingMessage | undefined = undefined
  readonly body: ReadableStream<Uint8Array>
  private readonly headerEntries = new Map<string, { name: string; value: HeaderValue }>()
  private controller: ReadableStreamDefaultController<Uint8Array> | undefined = undefined
  private pendingWrite: (() => void) | undefined = undefined
  private discarding = false
  private abortReason: unknown = undefined
  private sent = false

  constructor() {
    super()
    this.body = new ReadableStream<Uint8Array>({
      start: (controller) => {
        this.controller = controller
      },
      pull: () => {
        const release = this.pendingWrite
        this.pendingWrite = undefined
        release?.()
      },
      cancel: () => {
        this.destroy()
      },
    })
  }

  get headersSent(): boolean {
    return this.sent || this.writableEnded
  }

  get finished(): boolean {
    return this.writableEnded
  }

  /** For HEAD and the statuses that have no body: what is written is dropped, as Node's `ServerResponse` does. */
  discardBody(): void {
    this.discarding = true
    const release = this.pendingWrite
    this.pendingWrite = undefined
    release?.()
  }

  /** Ends the response as a dropped connection: the body stream errors with `reason`. */
  abort(reason: unknown): void {
    this.abortReason = reason
    this.destroy()
  }

  setHeader(name: string, value: HeaderValue): this {
    if (value === undefined) throw new TypeError(`Invalid value "undefined" for header "${name}"`)
    this.requireHeadersOpen()
    this.headerEntries.set(name.toLowerCase(), { name, value })
    return this
  }

  appendHeader(name: string, value: string | readonly string[]): this {
    this.requireHeadersOpen()
    const key = name.toLowerCase()
    const existing = this.headerEntries.get(key)
    if (existing === undefined) return this.setHeader(name, value)
    const previous = typeof existing.value === "object" ? existing.value : [String(existing.value)]
    this.headerEntries.set(key, { name: existing.name, value: [...previous, ...(typeof value === "string" ? [value] : value)] })
    return this
  }

  getHeader(name: string): HeaderValue | undefined {
    return this.headerEntries.get(name.toLowerCase())?.value
  }

  getHeaders(): Record<string, HeaderValue> {
    const headers: Record<string, HeaderValue> = Object.create(null)
    for (const [key, entry] of this.headerEntries) headers[key] = entry.value
    return headers
  }

  getHeaderNames(): string[] {
    return [...this.headerEntries.keys()]
  }

  hasHeader(name: string): boolean {
    return this.headerEntries.has(name.toLowerCase())
  }

  removeHeader(name: string): void {
    this.requireHeadersOpen()
    this.headerEntries.delete(name.toLowerCase())
  }

  /** Node's forms: `(status, headers?)`, `(status, message, headers?)`, with headers an object, a flat `[name, value, ...]` array or an array of pairs. */
  writeHead(statusCode: number, ...rest: [] | [string | object | undefined] | [string, object | undefined]): this {
    this.requireHeadersOpen()
    this.statusCode = statusCode
    let headers: object | undefined
    if (typeof rest[0] === "string") {
      this.statusMessage = rest[0]
      headers = rest[1]
    } else {
      headers = rest[0]
    }
    if (Array.isArray(headers)) {
      if (headers.length > 0 && Array.isArray(headers[0])) {
        for (const pair of headers as [string, HeaderValue][]) this.appendHeader(pair[0], pair[1] as string)
      } else {
        if (headers.length % 2 !== 0) throw new TypeError("The headers array has to hold names and values in pairs")
        for (let index = 0; index < headers.length; index += 2) this.appendHeader(headers[index] as string, headers[index + 1] as string)
      }
    } else if (headers !== undefined) {
      for (const [name, value] of Object.entries(headers)) this.setHeader(name, value as HeaderValue)
    }
    this.markSent()
    return this
  }

  flushHeaders(): void {
    this.markSent()
  }

  override _write(chunk: Buffer, _encoding: BufferEncoding, callback: (error?: Error | null) => void): void {
    this.markSent()
    const controller = this.controller
    if (this.discarding || controller === undefined) return callback()
    controller.enqueue(chunk)
    if (controller.desiredSize !== null && controller.desiredSize > 0) callback()
    else this.pendingWrite = callback
  }

  override _final(callback: (error?: Error | null) => void): void {
    this.markSent()
    this.controller?.close()
    callback()
  }

  override _destroy(error: Error | null, callback: (error?: Error | null) => void): void {
    if (!this.writableFinished) {
      this.controller?.error(error ?? this.abortReason ?? new TypeError("The response was destroyed before it ended"))
    }
    callback(error)
  }

  private markSent(): void {
    if (this.sent) return
    this.sent = true
    this.emit("headers")
  }

  private requireHeadersOpen(): void {
    if (this.headersSent) throw new Error("Cannot modify the headers of a response after they were sent")
  }
}
