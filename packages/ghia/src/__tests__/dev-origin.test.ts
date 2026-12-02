import { afterEach, beforeEach, describe, expect, test } from "bun:test"
import { cpSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs"
import { join } from "node:path"
import { createServer, type ViteDevServer } from "vite"
import { installDevFetch } from "../dev-origin/fetch.js"
import { forwardDevSocket } from "../dev-origin/ws.js"

const PACKAGE_ROOT = join(import.meta.dirname, "..", "..")
const CLI = join(PACKAGE_ROOT, "dist", "cli.js")
const SCRATCH_ROOT = join(PACKAGE_ROOT, "fixtures", "tmp")
const TIMEOUT_MS = 30_000

describe("the dev fetch", () => {
  let root: string
  let server: ViteDevServer
  let uninstall: (() => void) | undefined
  const originalFetch = globalThis.fetch
  let streamEnded = false
  let hangClosed = false

  beforeEach(async () => {
    streamEnded = false
    hangClosed = false
    mkdirSync(SCRATCH_ROOT, { recursive: true })
    root = mkdtempSync(join(SCRATCH_ROOT, "dev-fetch-"))
    writeFileSync(join(root, "note.txt"), "static note")
    Object.defineProperty(globalThis, "location", { value: new URL("http://localhost/"), configurable: true })
    server = await createServer({
      root,
      configFile: false,
      logLevel: "silent",
      appType: "custom",
      server: { middlewareMode: true, ws: false },
      plugins: [
        {
          name: "test-middlewares",
          configureServer(devServer) {
            devServer.middlewares.use("/echo", (request, response) => {
              const chunks: Buffer[] = []
              request.on("data", (chunk: Buffer) => chunks.push(chunk))
              request.on("end", () => {
                response.writeHead(201, "Made", { "X-Method": request.method ?? "", "X-Host": request.headers.host ?? "", "X-Url": request.url ?? "" })
                response.end(Buffer.concat(chunks))
              })
            })
            devServer.middlewares.use("/cookies", (_request, response) => {
              response.setHeader("Set-Cookie", ["a=1", "b=2"])
              response.appendHeader("Set-Cookie", "c=3")
              response.writeHead(200, ["Content-Type", "text/plain", "X-Raw", "1"])
              response.write("one ")
              response.end("two")
            })
            devServer.middlewares.use("/none", (_request, response) => {
              response.statusCode = 204
              response.end()
            })
            devServer.middlewares.use("/slow", () => {})
            devServer.middlewares.use("/created", (request, response) => {
              response.statusCode = 201
              response.setHeader("X-Accept", request.headers.accept ?? "")
              response.setHeader("X-Sec-Fetch-Mode", String(request.headers["sec-fetch-mode"]))
              response.end("made")
            })
            devServer.middlewares.use("/body-parser", (request, response) => {
              const hasBody = request.headers["transfer-encoding"] !== undefined || request.headers["content-length"] !== undefined
              const chunks: Buffer[] = []
              request.on("data", (chunk: Buffer) => chunks.push(chunk))
              request.on("end", () => {
                const text = Buffer.concat(chunks).toString()
                response.end(JSON.stringify({ hasBody, length: request.headers["content-length"], parsed: hasBody && text !== "" ? JSON.parse(text) : null }))
              })
            })
            devServer.middlewares.use("/redirect", (request, response) => {
              const kind = request.url?.slice(1) ?? ""
              if (kind === "loop") {
                response.writeHead(302, { Location: "/redirect/loop" })
              } else if (kind === "external") {
                response.writeHead(302, { Location: "http://other.test/landed" })
              } else if (kind === "303" || kind === "301" || kind === "307") {
                response.writeHead(Number(kind), { Location: "/echo/landed?from=" + kind })
              } else {
                response.writeHead(302, { Location: "/echo/landed" })
              }
              response.end("moved")
            })
            devServer.middlewares.use("/sse", (_request, response) => {
              response.writeHead(200, { "Content-Type": "text/event-stream" })
              response.write("data: one\n\n")
              setTimeout(() => {
                response.end("data: two\n\n")
                streamEnded = true
              }, 400)
            })
            devServer.middlewares.use("/hang", (_request, response) => {
              response.writeHead(200, { "Content-Type": "text/plain" })
              response.write("first")
              response.on("close", () => {
                hangClosed = true
              })
            })
          },
        },
      ],
    })
    uninstall = installDevFetch(server)
  })

  afterEach(async () => {
    uninstall?.()
    await server.close()
    Reflect.deleteProperty(globalThis, "location")
    globalThis.fetch = originalFetch
    rmSync(root, { recursive: true, force: true })
  })

  test("serves a relative URL through the middlewares of the server", async () => {
    const response = await fetch("/echo/path?x=1", { method: "POST", body: "payload" })
    expect(response.status).toBe(201)
    expect(response.statusText).toBe("Made")
    expect(await response.text()).toBe("payload")
    expect(response.headers.get("x-method")).toBe("POST")
    expect(response.headers.get("x-host")).toBe("localhost")
    expect(response.headers.get("x-url")).toBe("/path?x=1")
  })

  test("serves an absolute URL and a Request on the origin of location", async () => {
    expect(await (await fetch(new URL("http://localhost/echo"), { method: "PUT", body: "a" })).text()).toBe("a")
    expect(await (await fetch(new Request("http://localhost/echo", { method: "POST", body: "b" }))).text()).toBe("b")
  })

  test("serves a file of the project root through sirv", async () => {
    const response = await fetch("/note.txt")
    expect(response.status).toBe(200)
    expect(response.headers.get("content-type")).toContain("text/plain")
    expect(await response.text()).toBe("static note")
    expect((await fetch("/note.txt", { method: "HEAD" })).status).toBe(200)
  })

  test("keeps repeated headers, and the header forms of writeHead", async () => {
    const response = await fetch("/cookies")
    expect(response.headers.getSetCookie()).toEqual(["a=1", "b=2", "c=3"])
    expect(response.headers.get("x-raw")).toBe("1")
    expect(await response.text()).toBe("one two")
  })

  test("answers 404 when no middleware does", async () => {
    const missing = await fetch("/nothing-here")
    expect(missing.status).toBe(404)
  })

  test("gives a response with no body for 204 and for HEAD", async () => {
    const none = await fetch("/none")
    expect(none.status).toBe(204)
    expect(await none.text()).toBe("")
    expect(await (await fetch("/echo", { method: "HEAD" })).text()).toBe("")
  })

  test("rejects when the signal aborts", async () => {
    const controller = new AbortController()
    const pending = fetch("/slow", { signal: controller.signal })
    controller.abort(new Error("stop"))
    await expect(pending).rejects.toThrow("stop")
    await expect(fetch("/slow", { signal: AbortSignal.abort(new Error("already")) })).rejects.toThrow("already")
  })

  test("gives a request what a browser's fetch sends", async () => {
    const response = await fetch("/created")
    expect(response.status).toBe(201)
    expect(response.statusText).toBe("Created")
    expect(response.headers.get("x-accept")).toBe("*/*")
    expect(response.headers.get("x-sec-fetch-mode")).toBe("cors")
    expect((await fetch("/created", { headers: { accept: "text/css" } })).headers.get("x-accept")).toBe("text/css")
  })

  test("sets content-length when there is a body, so a body parser reads it", async () => {
    const posted = await (await fetch("/body-parser", { method: "POST", body: JSON.stringify({ a: 1 }), headers: { "content-type": "application/json" } })).json()
    expect(posted).toEqual({ hasBody: true, length: "7", parsed: { a: 1 } })
    const empty = await (await fetch("/body-parser", { method: "POST", body: "" })).json()
    expect(empty).toEqual({ hasBody: true, length: "0", parsed: null })
    const none = await (await fetch("/body-parser")).json()
    expect(none).toEqual({ hasBody: false, parsed: null })
    const set = await (await fetch("/body-parser", { method: "POST", body: "{}", headers: { "content-length": "2" } })).json()
    expect(set.length).toBe("2")
  })

  test("follows a redirect of the same origin and reports the final URL", async () => {
    const response = await fetch("/redirect/302")
    expect(response.status).toBe(201)
    expect(response.url).toBe("http://localhost/echo/landed")
    expect(response.redirected).toBe(true)
    expect(response.headers.get("x-method")).toBe("GET")
    const direct = await fetch("/echo/direct", { method: "PUT", body: "x" })
    expect(direct.redirected).toBe(false)
    expect(direct.url).toBe("http://localhost/echo/direct")
  })

  test("switches to GET without a body for 303 and for a 301 of a POST, and keeps the method and body for 307", async () => {
    const see = await fetch("/redirect/303", { method: "PUT", body: "payload" })
    expect(see.headers.get("x-method")).toBe("GET")
    expect(await see.text()).toBe("")
    const moved = await fetch("/redirect/301", { method: "POST", body: "payload" })
    expect(moved.headers.get("x-method")).toBe("GET")
    expect(await moved.text()).toBe("")
    const kept = await fetch("/redirect/307", { method: "POST", body: "payload" })
    expect(kept.headers.get("x-method")).toBe("POST")
    expect(kept.headers.get("x-url")).toBe("/landed?from=307")
    expect(await kept.text()).toBe("payload")
  })

  test("returns the redirect for redirect manual and throws a TypeError for redirect error", async () => {
    const manual = await fetch("/redirect/302", { redirect: "manual" })
    expect(manual.status).toBe(302)
    expect(manual.headers.get("location")).toBe("/echo/landed")
    expect(manual.redirected).toBe(false)
    await expect(fetch("/redirect/302", { redirect: "error" })).rejects.toBeInstanceOf(TypeError)
  })

  test("stops after 20 redirects", async () => {
    await expect(fetch("/redirect/loop")).rejects.toBeInstanceOf(TypeError)
  })

  test("sends a redirect to another origin to the fetch that was installed before", async () => {
    uninstall?.()
    const seen: unknown[][] = []
    const stub = Object.assign(async (...args: unknown[]) => (seen.push(args), new Response("elsewhere")), originalFetch)
    globalThis.fetch = stub as typeof fetch
    uninstall = installDevFetch(server)

    const response = await fetch("/redirect/external", { headers: { authorization: "secret", "x-keep": "1" } })
    expect(await response.text()).toBe("elsewhere")
    expect(response.redirected).toBe(true)
    expect(seen[0]?.[0]).toBe("http://other.test/landed")
    const init = seen[0]?.[1] as { method: string; headers: Headers }
    expect(init.method).toBe("GET")
    expect(init.headers.get("authorization")).toBeNull()
    expect(init.headers.get("x-keep")).toBe("1")
  })

  test("streams a body that is still being written", async () => {
    const response = await fetch("/sse")
    expect(response.headers.get("content-type")).toBe("text/event-stream")
    const reader = response.body!.getReader()
    const decoder = new TextDecoder()
    const first = await reader.read()
    expect(decoder.decode(first.value)).toBe("data: one\n\n")
    expect(streamEnded).toBe(false)
    const second = await reader.read()
    expect(decoder.decode(second.value)).toBe("data: two\n\n")
    expect((await reader.read()).done).toBe(true)
    expect(streamEnded).toBe(true)
  })

  test("errors the stream and stops the response when the signal aborts mid-stream", async () => {
    const controller = new AbortController()
    const response = await fetch("/hang", { signal: controller.signal })
    const reader = response.body!.getReader()
    expect(new TextDecoder().decode((await reader.read()).value)).toBe("first")
    const next = reader.read()
    controller.abort(new Error("enough"))
    await expect(next).rejects.toThrow("enough")
    await Bun.sleep(20)
    expect(hangClosed).toBe(true)
  })

  test("stops the response when the body is cancelled", async () => {
    const response = await fetch("/hang")
    await response.body!.cancel()
    await Bun.sleep(20)
    expect(hangClosed).toBe(true)
  })

  test("leaves another origin to the fetch that was installed before, and restores it", async () => {
    uninstall?.()
    const seen: unknown[][] = []
    const stub = Object.assign(async (...args: unknown[]) => (seen.push(args), new Response("outside")), originalFetch)
    globalThis.fetch = stub as typeof fetch
    uninstall = installDevFetch(server)

    const init = { method: "POST", body: "x" }
    expect(await (await fetch("https://example.com/echo", init)).text()).toBe("outside")
    expect(seen).toEqual([["https://example.com/echo", init]])
    expect(await (await fetch("http://localhost:8080/echo")).text()).toBe("outside")

    uninstall()
    uninstall = undefined
    expect(globalThis.fetch).toBe(stub as typeof fetch)
  })
})

describe("the dev fetch in front of server.proxy", () => {
  const originalFetch = globalThis.fetch
  let root: string
  let server: ViteDevServer
  let uninstall: (() => void) | undefined
  let backend: ReturnType<typeof Bun.serve> | undefined

  async function start(target: string) {
    Object.defineProperty(globalThis, "location", { value: new URL("http://localhost/"), configurable: true })
    server = await createServer({
      root,
      configFile: false,
      logLevel: "silent",
      appType: "custom",
      server: { middlewareMode: true, ws: false, proxy: { "/api": { target, changeOrigin: true, xfwd: true } } },
    })
    uninstall = installDevFetch(server)
  }

  beforeEach(() => {
    mkdirSync(SCRATCH_ROOT, { recursive: true })
    root = mkdtempSync(join(SCRATCH_ROOT, "dev-proxy-"))
  })

  afterEach(async () => {
    uninstall?.()
    uninstall = undefined
    await server?.close()
    await backend?.stop(true)
    backend = undefined
    Reflect.deleteProperty(globalThis, "location")
    globalThis.fetch = originalFetch
    rmSync(root, { recursive: true, force: true })
  })

  test("passes a backend's answer through", async () => {
    backend = Bun.serve({
      port: 0,
      async fetch(request) {
        return new Response(JSON.stringify({ method: request.method, forwardedFor: request.headers.get("x-forwarded-for"), body: await request.text() }), {
          status: 201,
          statusText: "Created",
          headers: { "content-type": "application/json", "x-backend": "yes" },
        })
      },
    })
    await start(`http://127.0.0.1:${backend.port}`)
    const response = await fetch("/api/things", { method: "POST", body: "hello" })
    expect(response.status).toBe(201)
    expect(response.statusText).toBe("Created")
    expect(response.headers.get("x-backend")).toBe("yes")
    expect(await response.json()).toEqual({ method: "POST", forwardedFor: "127.0.0.1", body: "hello" })
  })

  test("answers 502 when the backend is down", async () => {
    backend = Bun.serve({ port: 0, fetch: () => new Response("up") })
    const port = backend.port
    await backend.stop(true)
    backend = undefined
    await start(`http://127.0.0.1:${port}`)
    const response = await fetch("/api/things")
    expect(response.status).toBe(502)
  })
})

describe("the dev fetch with a chain that fails", () => {
  const originalFetch = globalThis.fetch

  afterEach(() => {
    Reflect.deleteProperty(globalThis, "location")
    globalThis.fetch = originalFetch
  })

  test("answers 500 with the message of the error the chain passes on", async () => {
    Object.defineProperty(globalThis, "location", { value: new URL("http://localhost/"), configurable: true })
    const uninstall = installDevFetch({ middlewares: { handle: (_request, _response, out) => out(new Error("boom")) } })
    const response = await fetch("/anything")
    expect(response.status).toBe(500)
    expect(await response.text()).toBe("boom")
    uninstall()
  })

  test("uses the original fetch for everything when there is no location", async () => {
    const stub = Object.assign(async () => new Response("original"), originalFetch)
    globalThis.fetch = stub as typeof fetch
    const uninstall = installDevFetch({ middlewares: { handle: () => { throw new Error("served in-process") } } })
    expect(await (await fetch("http://localhost/x")).text()).toBe("original")
    uninstall()
  })
})

describe("the forwarded dev socket", () => {
  function createHot() {
    const sent: unknown[][] = []
    const listeners: [string, unknown][] = []
    const removed: [string, unknown][] = []
    const hot = {
      send: (...args: unknown[]) => void sent.push(args),
      on: (event: string, listener: unknown) => void listeners.push([event, listener]),
      off: (event: string, listener: unknown) => void removed.push([event, listener]),
    }
    return { hot: hot as never, sent, listeners, removed }
  }

  async function createViteServer(): Promise<ViteDevServer> {
    return createServer({ root: PACKAGE_ROOT, configFile: false, logLevel: "silent", appType: "custom", server: { middlewareMode: true, ws: false } })
  }

  test("forwards custom payloads of send, in both forms, and drops the others", async () => {
    const server = await createViteServer()
    try {
      const fake = createHot()
      const socket = server.ws
      forwardDevSocket(server.ws, fake.hot)
      expect(server.ws).toBe(socket)

      server.ws.send({ type: "custom", event: "x", data: 1 })
      server.ws.send("y", { n: 2 })
      server.ws.send({ type: "full-reload" })
      server.ws.send({ type: "update", updates: [] })
      expect(fake.sent).toEqual([[{ type: "custom", event: "x", data: 1 }], ["y", { n: 2 }]])
    } finally {
      await server.close()
    }
  })

  test("subscribes custom events to the hot channel, and leaves the events of Vite's own socket to it", async () => {
    const server = await createViteServer()
    try {
      const fake = createHot()
      forwardDevSocket(server.ws, fake.hot)
      const listener = () => {}

      server.ws.on("my-event", listener)
      server.ws.off("my-event", listener)
      server.ws.on("connection", listener)
      server.ws.on("vite:client:connect", listener)
      server.ws.off("vite:invalidate", listener)
      expect(fake.listeners).toEqual([["my-event", listener]])
      expect(fake.removed).toEqual([["my-event", listener]])
    } finally {
      await server.close()
    }
  })
})

describe("ghia dev as a dev origin", () => {
  let appDir: string
  let child: Bun.Subprocess<"ignore", "pipe", "pipe"> | undefined

  beforeEach(() => {
    mkdirSync(SCRATCH_ROOT, { recursive: true })
    appDir = mkdtempSync(join(SCRATCH_ROOT, "dev-origin-"))
    cpSync(join(PACKAGE_ROOT, "fixtures", "dev-origin"), appDir, { recursive: true })
  })

  afterEach(async () => {
    child?.kill("SIGKILL")
    await child?.exited
    rmSync(appDir, { recursive: true, force: true })
  })

  test(
    "serves a relative fetch from the middlewares of the server, and carries custom events both ways",
    async () => {
      child = Bun.spawn(["bun", CLI, "dev"], { cwd: appDir, env: process.env, stdin: "ignore", stdout: "pipe", stderr: "pipe" })
      let output = ""
      const collect = async (stream: ReadableStream<Uint8Array>) => {
        const decoder = new TextDecoder()
        for await (const chunk of stream) output += decoder.decode(chunk, { stream: true })
      }
      void collect(child.stdout)
      void collect(child.stderr)

      const deadline = Date.now() + TIMEOUT_MS
      while (!output.includes("APP_RECEIVED")) {
        if (child.exitCode !== null) throw new Error(`ghia dev exited:\n${output}`)
        if (Date.now() > deadline) throw new Error(`timed out:\n${output}`)
        await Bun.sleep(50)
      }
      await Bun.sleep(500)
      // The plugin also sent a full-reload, which describes the browser client and must not re-run the entry.
      expect(output.split("FETCH_HELLO").length - 1).toBe(1)
      expect(output).toContain("FETCH_HELLO 200 hello from GET /?a=1")
      expect(output).toContain("FETCH_MISSING 404")
      expect(output).toContain('PLUGIN_RECEIVED {"n":1}')
      expect(output).toContain('APP_RECEIVED {"n":1}')
      // A listener registered by a `configureServer` of order "pre", before any other plugin's.
      expect(output).toContain('PRE_RECEIVED {"n":2}')
    },
    TIMEOUT_MS * 2
  )
})
