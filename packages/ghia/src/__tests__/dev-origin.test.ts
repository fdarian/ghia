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

  beforeEach(async () => {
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
      forwardDevSocket(server, fake.hot)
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
      forwardDevSocket(server, fake.hot)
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
    },
    TIMEOUT_MS * 2
  )
})
