import { Readable, Writable } from "node:stream"

type HeaderValue = string | number | readonly string[]

export interface InProcessRequestInit {
  readonly url: string
  readonly method: string
  readonly headers: Record<string, string>
  readonly body: Uint8Array | undefined
}

/** The part of `http.IncomingMessage` that Vite's dev middlewares and sirv read. */
export class InProcessRequest extends Readable {
  url: string
  readonly originalUrl: string
  readonly method: string
  readonly headers: Record<string, string>
  readonly httpVersion = "1.1"

  constructor(init: InProcessRequestInit) {
    super()
    this.url = init.url
    this.originalUrl = init.url
    this.method = init.method
    this.headers = init.headers
    if (init.body !== undefined && init.body.byteLength > 0) this.push(init.body)
    this.push(null)
  }

  override _read(): void {}
}

/** The part of `http.ServerResponse` that Vite's dev middlewares and sirv use, with the body kept in memory. */
export class InProcessResponse extends Writable {
  statusCode = 200
  statusMessage: string | undefined = undefined
  private readonly headerEntries = new Map<string, { name: string; value: HeaderValue }>()
  private readonly chunks: Buffer[] = []
  private sent = false

  get headersSent(): boolean {
    return this.sent || this.writableEnded
  }

  get finished(): boolean {
    return this.writableEnded
  }

  get body(): Buffer {
    return Buffer.concat(this.chunks)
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
    this.sent = true
    return this
  }

  override _write(chunk: Buffer, _encoding: BufferEncoding, callback: (error?: Error | null) => void): void {
    this.sent = true
    this.chunks.push(chunk)
    callback()
  }

  override _final(callback: (error?: Error | null) => void): void {
    this.sent = true
    callback()
  }

  private requireHeadersOpen(): void {
    if (this.headersSent) throw new Error("Cannot modify the headers of a response after they were sent")
  }
}
