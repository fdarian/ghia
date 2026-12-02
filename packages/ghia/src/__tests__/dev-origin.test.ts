import { afterEach, beforeEach, describe, expect, test } from "bun:test"
import { getEventListeners } from "node:events"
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
  let ticks = 0
  let requestClosed = false
  let socketClosed = false
  let finished = false
  let passedOnClosed = false
  let destroyErrors: Error[] = []
  let missingAborted: boolean | undefined

  beforeEach(async () => {
    streamEnded = false
    hangClosed = false
    ticks = 0
    requestClosed = false
    socketClosed = false
    finished = false
    passedOnClosed = false
    destroyErrors = []
    missingAborted = undefined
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
            devServer.middlewares.use("/ticker", (request, response) => {
              response.writeHead(200, { "Content-Type": "text/event-stream" })
              response.write("tick\n\n")
              const timer = setInterval(() => {
                ticks += 1
                response.write("tick\n\n")
              }, 5)
              request.on("close", () => {
                clearInterval(timer)
                requestClosed = true
              })
            })
            devServer.middlewares.use("/socket", (request, response) => {
              request.socket.on("close", () => {
                socketClosed = true
              })
              request.connection.on("close", () => {})
              response.socket?.setNoDelay(true)
              response.socket?.setKeepAlive(true)
              response.socket?.ref()
              response.socket?.unref()
              response.setHeader("X-Shared", String(response.socket === request.socket && response.connection === request.socket))
              response.setHeader("X-Complete", String(request.complete))
              response.end("ok")
            })
            devServer.middlewares.use("/finish", (_request, response) => {
              response.on("finish", () => {
                finished = true
              })
              response.end("small")
            })
            devServer.middlewares.use("/big", (_request, response) => {
              response.write(Buffer.alloc(200_000, "x"), () => {
                finished = true
              })
            })
            devServer.middlewares.use("/reuse", (_request, response) => {
              const buffer = Buffer.from("aaaa")
              response.write(buffer)
              buffer.fill("z")
              response.end(buffer)
            })
            devServer.middlewares.use("/gone", (_request, response, next) => {
              response.on("close", () => {
                passedOnClosed = true
              })
              next()
            })
            devServer.middlewares.use("/destroy-early", (request, response) => {
              if (request.url === "/handled") response.on("error", (error) => destroyErrors.push(error))
              response.destroy(new Error("early"))
            })
            devServer.middlewares.use("/destroy-late", (request, response) => {
              response.writeHead(200)
              response.write("head")
              if (request.url === "/handled") response.on("error", (error) => destroyErrors.push(error))
              setTimeout(() => response.destroy(new Error("late")), 20)
            })
            devServer.middlewares.use("/destroy-request", (request, response) => {
              if (request.url === "/handled") request.on("error", (error) => destroyErrors.push(error))
              request.on("end", () => {
                request.destroy(new Error("request"))
                response.end("still answered")
              })
              request.resume()
            })
            devServer.middlewares.use("/destroy-unread", (request) => {
              request.destroy(request.url === "/error" ? new Error("x") : undefined)
            })
            devServer.middlewares.use("/destroy-after-end", (request, response) => {
              response.statusCode = 413
              response.end("Payload Too Large")
              if (request.url === "/socket") request.socket.destroy()
              else request.destroy()
            })
            devServer.middlewares.use("/destroy-then-next", (request, response, next) => {
              if (request.url === "/request") request.destroy()
              else response.destroy()
              next()
            })
            devServer.middlewares.use("/next-then-header", (_request, response, next) => {
              next()
              response.setHeader("x-late", "1")
            })
            devServer.middlewares.use("/missing-aborted", (request, _response, next) => {
              request.on("close", () => {
                missingAborted = request.aborted
              })
              next()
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

  test("turns response.destroy(error) before the head into a network error with the error as its cause, with or without an error listener", async () => {
    for (const path of ["/destroy-early/unhandled", "/destroy-early/handled"]) {
      const failure = await fetch(path).then(
        () => undefined,
        (error: unknown) => error
      )
      expect(failure).toBeInstanceOf(TypeError)
      expect(((failure as TypeError).cause as Error).message).toBe("early")
    }
    expect(destroyErrors.map((error) => error.message)).toEqual(["early"])
  })

  test("errors the body when response.destroy(error) comes after the head", async () => {
    for (const path of ["/destroy-late/unhandled", "/destroy-late/handled"]) {
      const response = await fetch(path)
      const reader = response.body!.getReader()
      expect(new TextDecoder().decode((await reader.read()).value)).toBe("head")
      const failure = await reader.read().then(
        () => undefined,
        (error: unknown) => error
      )
      expect(failure).toBeInstanceOf(TypeError)
      expect(((failure as TypeError).cause as Error).message).toBe("late")
    }
    expect(destroyErrors.map((error) => error.message)).toEqual(["late"])
  })

  test("turns request.destroy() before the body was read into a network error, with the error as its cause", async () => {
    for (const [path, message] of [["/destroy-unread/plain", undefined], ["/destroy-unread/error", "x"]] as const) {
      const failure = await fetch(path).then(
        () => undefined,
        (error: unknown) => error
      )
      expect(failure).toBeInstanceOf(TypeError)
      expect(((failure as TypeError).cause as Error | undefined)?.message).toBe(message)
    }
  })

  test("keeps the body of a response that ended before request.destroy() or request.socket.destroy()", async () => {
    for (const path of ["/destroy-after-end/request", "/destroy-after-end/socket"]) {
      const response = await fetch(path)
      expect(response.status).toBe(413)
      expect(await response.text()).toBe("Payload Too Large")
    }
  })

  test("rejects with a network error when a middleware destroys the request or the response and then calls next()", async () => {
    for (const path of ["/destroy-then-next/request", "/destroy-then-next/response"]) {
      const failure = await fetch(path).then(
        () => undefined,
        (error: unknown) => error
      )
      expect(failure).toBeInstanceOf(TypeError)
    }
  })

  test("answers 404 after next() without throwing from a setHeader in the same tick", async () => {
    expect((await fetch("/next-then-header/x")).status).toBe(404)
  })

  test("lets a middleware destroy a request it has read with an error without crashing, and still answer", async () => {
    expect(await (await fetch("/destroy-request/unhandled")).text()).toBe("still answered")
    expect(await (await fetch("/destroy-request/handled")).text()).toBe("still answered")
    await Bun.sleep(20)
    expect(destroyErrors.map((error) => error.message)).toEqual(["request"])
  })

  test("closes the request when the body is cancelled, so the SSE idiom stops its timer", async () => {
    const response = await fetch("/ticker")
    const reader = response.body!.getReader()
    await reader.read()
    await reader.cancel()
    await Bun.sleep(30)
    expect(requestClosed).toBe(true)
    const stopped = ticks
    await Bun.sleep(30)
    expect(ticks).toBe(stopped)
  })

  test("closes the request when the signal aborts", async () => {
    const controller = new AbortController()
    const response = await fetch("/ticker", { signal: controller.signal })
    await response.body!.getReader().read()
    controller.abort(new Error("stop"))
    await Bun.sleep(30)
    expect(requestClosed).toBe(true)
    const stopped = ticks
    await Bun.sleep(30)
    expect(ticks).toBe(stopped)
  })

  test("gives the request and the response one socket that emits close when the exchange ends", async () => {
    const response = await fetch("/socket")
    expect(response.headers.get("x-shared")).toBe("true")
    expect(response.headers.get("x-complete")).toBe("true")
    expect(await response.text()).toBe("ok")
    await Bun.sleep(20)
    expect(socketClosed).toBe(true)
  })

  test("finishes a small response nobody reads, and holds a big one until it is read", async () => {
    await fetch("/finish")
    await Bun.sleep(20)
    expect(finished).toBe(true)

    finished = false
    const response = await fetch("/big")
    await Bun.sleep(20)
    expect(finished).toBe(false)
    const reader = response.body!.getReader()
    await reader.read()
    await Bun.sleep(20)
    expect(finished).toBe(true)
    await reader.cancel()
  })

  test("copies what is written, so a middleware can reuse its buffer", async () => {
    expect(await (await fetch("/reuse")).text()).toBe("aaaazzzz")
  })

  test("releases a signal's abort listener, and the response, when no middleware answers", async () => {
    const controller = new AbortController()
    const before = getEventListeners(controller.signal, "abort").length
    const response = await fetch("/gone/missing", { signal: controller.signal })
    expect(response.status).toBe(404)
    await Bun.sleep(20)
    expect(passedOnClosed).toBe(true)
    expect(getEventListeners(controller.signal, "abort")).toHaveLength(before)
  })

  test("ends the exchange of a 404 as finished, not as aborted", async () => {
    const response = await fetch("/missing-aborted/nothing")
    expect(response.status).toBe(404)
    await Bun.sleep(20)
    expect(missingAborted).toBe(false)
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

  function withTimeout<T>(promise: Promise<T>, ms: number): Promise<T> {
    return new Promise<T>((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error("fetch hung")), ms)
      promise.then(
        (value) => {
          clearTimeout(timer)
          resolve(value)
        },
        (error: unknown) => {
          clearTimeout(timer)
          reject(error)
        }
      )
    })
  }

  test("answers 500 with the message of the error the chain passes on", async () => {
    Object.defineProperty(globalThis, "location", { value: new URL("http://localhost/"), configurable: true })
    const uninstall = installDevFetch({ middlewares: { handle: (_request, _response, out) => out(new Error("boom")) } })
    const response = await fetch("/anything")
    expect(response.status).toBe(500)
    expect(await response.text()).toBe("boom")
    uninstall()
  })

  test("ends the exchange of a 500 as finished, and errors a body the chain fails after the head with the error as its cause", async () => {
    Object.defineProperty(globalThis, "location", { value: new URL("http://localhost/"), configurable: true })
    let aborted: boolean | undefined
    const uninstall = installDevFetch({
      middlewares: {
        handle: (request, response, out) => {
          if (request.url === "/late") {
            response.writeHead(200)
            response.write("head")
            setTimeout(() => out(new Error("late")), 20)
            return
          }
          request.on("close", () => {
            aborted = (request as unknown as { aborted: boolean }).aborted
          })
          out(new Error("boom"))
        },
      },
    })
    expect((await fetch("/early")).status).toBe(500)
    await Bun.sleep(20)
    expect(aborted).toBe(false)

    const reader = (await fetch("/late")).body!.getReader()
    expect(new TextDecoder().decode((await reader.read()).value)).toBe("head")
    const failure = await reader.read().then(
      () => undefined,
      (error: unknown) => error
    )
    expect(failure).toBeInstanceOf(TypeError)
    expect(((failure as TypeError).cause as Error).message).toBe("late")
    uninstall()
  })

  test("answers asynchronously when the chain calls out synchronously", async () => {
    Object.defineProperty(globalThis, "location", { value: new URL("http://localhost/"), configurable: true })

    const destroyed = installDevFetch({
      middlewares: {
        handle: (request, _response, out) => {
          request.destroy()
          out()
        },
      },
    })
    const destroyedFailure = await withTimeout(fetch("/destroyed"), 1000).then(
      () => undefined,
      (error: unknown) => error
    )
    expect(destroyedFailure).toBeInstanceOf(TypeError)
    destroyed()

    const notFound = installDevFetch({
      middlewares: {
        handle: (_request, response, out) => {
          out()
          response.setHeader("x", "1")
        },
      },
    })
    expect((await withTimeout(fetch("/missing"), 1000)).status).toBe(404)
    notFound()

    const failed = installDevFetch({
      middlewares: {
        handle: (_request, response, out) => {
          out(new Error("boom"))
          response.writeHead(200)
        },
      },
    })
    // The head is answered by writeHead; the error after it aborts the body instead of leaving it open.
    const response = await withTimeout(fetch("/failed"), 1000)
    const failure = await withTimeout(response.text(), 1000).then(
      () => undefined,
      (error: unknown) => error
    )
    expect(failure).toBeInstanceOf(TypeError)
    failed()
  })

  test("answers 404 when the chain calls out with null, as connect does for next(null)", async () => {
    Object.defineProperty(globalThis, "location", { value: new URL("http://localhost/"), configurable: true })

    const nullNext = installDevFetch({
      middlewares: {
        handle: (_request, _response, out) => {
          out(null)
        },
      },
    })
    expect((await withTimeout(fetch("/null"), 1000)).status).toBe(404)
    nullNext()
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
