import { afterEach, beforeEach, describe, expect, spyOn, test } from "bun:test"
import { appendFileSync, cpSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs"
import { join } from "node:path"
import { clearImportedStyles, importedStyleSnapshot } from "@ghia/native/imported-styles"
import { createRunnableDevEnvironment, createServer, type Plugin } from "vite"
import { dev } from "../../dist/index.js"
import { installDevFetch } from "../dev-origin/fetch.js"
import { createHtmlStart, type HtmlStartOptions } from "../dev-origin/html.js"
import { ENVIRONMENT_NAME, PRELUDE_MODULE } from "../plugin.js"

const PACKAGE_ROOT = join(import.meta.dirname, "..", "..")
const CLI = join(PACKAGE_ROOT, "dist", "cli.js")
const SCRATCH_ROOT = join(PACKAGE_ROOT, "fixtures", "tmp")
const TIMEOUT_MS = 30_000

describe("the tags a plugin injects with transformIndexHtml, in ghia dev", () => {
  let appDir: string
  let child: Bun.Subprocess<"ignore", "pipe", "pipe"> | undefined

  beforeEach(() => {
    mkdirSync(SCRATCH_ROOT, { recursive: true })
    appDir = mkdtempSync(join(SCRATCH_ROOT, "dev-html-"))
    cpSync(join(PACKAGE_ROOT, "fixtures", "html-tags"), appDir, { recursive: true })
  })

  afterEach(async () => {
    child?.kill("SIGKILL")
    await child?.exited
    rmSync(appDir, { recursive: true, force: true })
  })

  test(
    "run in a browser's order before the entry, and again with it on a full reload",
    async () => {
      child = Bun.spawn(["bun", CLI, "dev"], { cwd: appDir, env: process.env, stdin: "ignore", stdout: "pipe", stderr: "pipe" })
      let output = ""
      const collect = async (stream: ReadableStream<Uint8Array>) => {
        const decoder = new TextDecoder()
        for await (const chunk of stream) output += decoder.decode(chunk, { stream: true })
      }
      void collect(child.stdout)
      void collect(child.stderr)
      const waitForRuns = async (count: number) => {
        const deadline = Date.now() + TIMEOUT_MS
        while (output.split("HTML_STYLES").length - 1 < count) {
          if (child?.exitCode !== null) throw new Error(`ghia dev exited:\n${output}`)
          if (Date.now() > deadline) throw new Error(`timed out:\n${output}`)
          await Bun.sleep(50)
        }
      }

      const order = 'HTML_ORDER ["classic-inline","classic-src","module-src","module-inline","module-inline","entry"]'
      const styles =
        'HTML_STYLES [{"id":"html:style:0","css":".style-sheet { color: red }"},{"id":"html:link:/injected.css","css":".link-sheet { color: blue }"}]'
      await waitForRuns(1)
      expect(output).toContain(`${order}\n${styles}`)
      expect(output.split("<meta>").length - 1).toBe(1)

      appendFileSync(join(appDir, "main.ts"), "\n// edited\n")
      await waitForRuns(2)
      expect(output.split(order).length - 1).toBe(2)
      // The sheets of the first run were cleared, not stacked.
      expect(output.split(styles).length - 1).toBe(2)
      expect(output.split("<meta>").length - 1).toBe(1)
    },
    TIMEOUT_MS * 2
  )
})

describe("the modules of @ghia/native in a page with injected tags", () => {
  let appDir: string

  beforeEach(() => {
    mkdirSync(SCRATCH_ROOT, { recursive: true })
    appDir = mkdtempSync(join(SCRATCH_ROOT, "dev-html-identity-"))
    cpSync(join(PACKAGE_ROOT, "fixtures", "html-identity"), appDir, { recursive: true })
  })

  afterEach(() => {
    rmSync(appDir, { recursive: true, force: true })
  })

  test(
    "load once, from the package, so the DOM runtime the prelude set up is the entry's",
    async () => {
      const log = spyOn(console, "log")
      const handle = await dev({ root: appDir })
      try {
        const lines = log.mock.calls.map((call) => String(call[0]))
        expect(lines).toContain("IDENTITY_INLINED 0")
        expect(lines).toContain("IDENTITY_OWNER true")
      } finally {
        log.mockRestore()
        await handle.close()
      }
    },
    TIMEOUT_MS
  )
})

describe("the walk over the injected tags", () => {
  const originalFetch = globalThis.fetch
  let imported: string[]
  let evaluated: string[]
  let warn: ReturnType<typeof spyOn>
  let error: ReturnType<typeof spyOn>

  beforeEach(() => {
    imported = []
    evaluated = []
    Object.defineProperty(globalThis, "__html_test_log", { value: evaluated, configurable: true })
    Object.defineProperty(globalThis, "location", { value: new URL("http://localhost/"), configurable: true })
    warn = spyOn(console, "warn").mockImplementation(() => {})
    error = spyOn(console, "error").mockImplementation(() => {})
    clearImportedStyles()
  })

  afterEach(() => {
    globalThis.fetch = originalFetch
    Reflect.deleteProperty(globalThis, "__html_test_log")
    Reflect.deleteProperty(globalThis, "location")
    Reflect.deleteProperty(globalThis, "window")
    warn.mockRestore()
    error.mockRestore()
    clearImportedStyles()
  })

  const ENTRY = "ghia-entry"

  function options(html: string): HtmlStartOptions {
    return {
      // What Vite's transforms leave of the shell: the placeholder, where the page's own tags are put around.
      server: { transformIndexHtml: async () => `${html}<ghia-entry></ghia-entry>`, config: { base: "/" } },
      runner: () => ({
        import: async (id) => {
          imported.push(id)
          return undefined
        },
      }),
      importEntry: async () => void imported.push(ENTRY),
    }
  }

  let fetched: { url: string; headers: Record<string, string> }[]

  function stubFetch(responses: Record<string, Response>): void {
    fetched = []
    globalThis.fetch = Object.assign(async (input: string | URL | Request, init?: RequestInit) => {
      fetched.push({ url: String(input), headers: Object.fromEntries(new Headers(init?.headers)) })
      const response = responses[String(input)]
      if (response === undefined) throw new Error(`unexpected fetch of ${String(input)}`)
      return response.clone()
    }, originalFetch)
  }

  const run = (html: string) => createHtmlStart().start(options(html))
  const log = (name: string) => `<script>__html_test_log.push("${name}")</script>`

  test("drops the Vite client, which the module runner replaces", async () => {
    await run('<head><script type="module" src="/@vite/client"></script><script type="module" src="/@id/a"></script></head>')
    expect(imported.filter((id) => id.startsWith("/"))).toEqual(["/@id/a"])
  })

  test("drops the Vite client of a base path", async () => {
    const start = createHtmlStart()
    const base = options('<head><script type="module" src="/app/@vite/client"></script></head>')
    await start.start({ ...base, server: { ...base.server, config: { base: "/app/" } } })
    expect(imported.filter((id) => id.startsWith("/"))).toEqual([])
  })

  test("runs classic scripts as met, then modules and deferred scripts in document order", async () => {
    stubFetch({
      "/deferred.js": new Response('__html_test_log.push("deferred-src")'),
      "/async.js": new Response('__html_test_log.push("async-src")'),
      "/plain.js": new Response('__html_test_log.push("plain-src")'),
    })
    await run(
      `<head><script type="module" src="/m1"></script>${log("inline-1")}<script defer src="/deferred.js"></script>` +
        `<script src="/plain.js"></script><script async src="/async.js"></script><script type="module" src="/m2"></script></head><body>${log("inline-2")}</body>`
    )
    expect(evaluated).toEqual(["inline-1", "plain-src", "inline-2", "deferred-src", "async-src"])
    expect(imported.filter((id) => id.startsWith("/"))).toEqual(["/m1", "/m2"])
  })

  test("runs an inline module as a module of its own", async () => {
    await run('<head><script type="module">export {}</script></head>')
    expect(imported.filter((id) => id.startsWith("virtual:ghia/html-inline/"))).toHaveLength(1)
  })

  test("names an inline module by its text, and gives the same text twice two modules", async () => {
    const html = '<head><script type="module">export const a = 1</script><script type="module">export const a = 1</script><script type="module">export const b = 2</script></head>'
    const start = createHtmlStart()
    await start.start(options(html))
    const first = imported.filter((id) => id.startsWith("virtual:ghia/html-inline/"))
    imported.length = 0
    await start.start(options(html))
    expect(imported.filter((id) => id.startsWith("virtual:ghia/html-inline/"))).toEqual(first)
    expect(first).toHaveLength(3)
    expect(first[0]).toMatch(/^virtual:ghia\/html-inline\/[0-9a-f]{16}\.js$/)
    expect(first[1]).toBe(`${first[0]}?n=1`)
    expect(first[2]).not.toContain("?")
  })

  test("ignores a script of another type", async () => {
    await run('<head><script type="application/json">{"a":1}</script><script type="text/x-template">x</script></head>')
    expect(evaluated).toEqual([])
  })

  test("rejects an import map", async () => {
    await expect(run('<head><script type="importmap">{}</script></head>')).rejects.toThrow("importmap")
  })

  test("reports a classic script that throws, fires error on window, and runs the rest", async () => {
    const events: string[] = []
    Object.defineProperty(globalThis, "window", { value: globalThis, configurable: true })
    const listener = (event: Event) => events.push((event as ErrorEvent).message)
    globalThis.addEventListener("error", listener)
    try {
      await run(`<head><script>throw new Error("from script")</script>${log("after")}<script type="module" src="/m1"></script></head>`)
    } finally {
      globalThis.removeEventListener("error", listener)
    }
    expect(evaluated).toEqual(["after"])
    expect(imported.filter((id) => id.startsWith("/"))).toEqual(["/m1"])
    expect(events).toEqual(["from script"])
    expect(String(error.mock.calls[0][0])).toContain("<script>")
  })

  test("reports a script whose source does not load, and a module that fails to load", async () => {
    stubFetch({ "/gone.js": new Response("nope", { status: 404, statusText: "Not Found" }) })
    const failing: HtmlStartOptions = {
      server: {
        transformIndexHtml: async () =>
          '<head><script src="/gone.js"></script><script type="module" src="/bad"></script><script type="module" src="/good"></script></head><ghia-entry></ghia-entry>',
        config: { base: "/" },
      },
      runner: () => ({
        import: async (id) => {
          imported.push(id)
          if (id === "/bad") throw new Error("bad module")
        },
      }),
      importEntry: async () => void imported.push(ENTRY),
    }
    await createHtmlStart().start(failing)
    expect(imported.filter((id) => id.startsWith("/"))).toEqual(["/bad", "/good"])
    const reported = error.mock.calls.map((call: unknown[]) => String(call[0]))
    expect(reported).toHaveLength(2)
    expect(reported[0]).toContain('<script src="/gone.js">')
    expect(reported[1]).toContain('<script src="/bad">')
  })

  test("fetches a script with the headers of a script, and a link with those of a stylesheet", async () => {
    stubFetch({ "/s.js": new Response(""), "/a.css": new Response("a{}") })
    await run('<head><script src="/s.js"></script><link rel="stylesheet" href="/a.css"></head>')
    expect(fetched).toEqual([
      { url: "/a.css", headers: { accept: "text/css,*/*;q=0.1", "sec-fetch-dest": "style" } },
      { url: "/s.js", headers: { accept: "*/*", "sec-fetch-dest": "script" } },
    ])
  })

  test("registers style and link sheets in document order, before any script", async () => {
    stubFetch({ "/a.css": new Response("a{}"), "/b.css": new Response("b{}") })
    await run(
      `<head>${log("script")}<link rel="stylesheet" href="/a.css"><style>s0{}</style><link rel="Preload STYLESHEET" href="/b.css"><style>s1{}</style></head>`
    )
    expect(importedStyleSnapshot()).toEqual([
      { id: "html:link:/a.css", css: "a{}" },
      { id: "html:style:0", css: "s0{}" },
      { id: "html:link:/b.css", css: "b{}" },
      { id: "html:style:1", css: "s1{}" },
    ])
  })

  test("reports a link that does not answer 200 and keeps the other sheets", async () => {
    stubFetch({ "/missing.css": new Response("nope", { status: 404, statusText: "Not Found" }), "/b.css": new Response("b{}") })
    await run('<head><link rel="stylesheet" href="/missing.css"><link rel="stylesheet" href="/b.css"></head>')
    expect(importedStyleSnapshot()).toEqual([{ id: "html:link:/b.css", css: "b{}" }])
    expect(String(error.mock.calls[0][0])).toContain('<link rel="stylesheet" href="/missing.css">')
    expect(String(error.mock.calls[0][1])).toContain("/missing.css answered 404")
  })

  test("reports a link whose fetch rejects", async () => {
    globalThis.fetch = Object.assign(async () => {
      throw new TypeError("network down")
    }, originalFetch)
    await run('<head><link rel="stylesheet" href="/a.css"></head>')
    expect(importedStyleSnapshot()).toEqual([])
    expect(error).toHaveBeenCalledTimes(1)
  })

  test("resolves a src as a browser does: relative to location, with the base stripped for the module graph", async () => {
    stubFetch({ "/app/classic.js": new Response('__html_test_log.push("classic")'), "https://cdn.test/x.js": new Response('__html_test_log.push("cdn")') })
    const start = createHtmlStart()
    const base = options(
      '<head><script type="module" src="src/x.ts?v=1"></script><script type="module" src="/app/@id/y"></script><script type="module" src="/other/z"></script>' +
        '<script src="/app/classic.js"></script><script src="https://cdn.test/x.js"></script></head>'
    )
    await start.start({ ...base, server: { ...base.server, config: { base: "/app/" } } })
    expect(imported.filter((id) => id.startsWith("/"))).toEqual(["/src/x.ts?v=1", "/@id/y", "/other/z"])
    expect(evaluated).toEqual(["classic", "cdn"])
    expect(fetched.map((request) => request.url)).toEqual(["/app/classic.js", "https://cdn.test/x.js"])
  })

  test("leaves a base of / alone and resolves against the document URL", async () => {
    await run('<head><script type="module" src="src/x.ts"></script></head>')
    expect(imported.filter((id) => id.startsWith("/"))).toEqual(["/src/x.ts"])
  })

  test("rejects a module script of another origin", async () => {
    await expect(run('<head><script type="module" src="https://cdn.test/m.js"></script></head>')).rejects.toThrow("another origin")
  })

  test("skips a nomodule script and an alternate stylesheet", async () => {
    stubFetch({ "/a.css": new Response("a{}") })
    await run(`<head><script nomodule>__html_test_log.push("nomodule")</script><script nomodule type="module" src="/m"></script>${log("kept")}<link rel="alternate stylesheet" href="/alt.css"><link rel="stylesheet" href="/a.css"></head>`)
    expect(evaluated).toEqual(["kept"])
    expect(imported.filter((id) => id.startsWith("/"))).toEqual([])
    expect(fetched.map((request) => request.url)).toEqual(["/a.css"])
    expect(warn).not.toHaveBeenCalled()
  })

  test("names a classic script after its source in stack traces", async () => {
    stubFetch({ "/b.js": new Response('throw new Error("from b")') })
    await run(`<head><script src="/b.js"></script><script>throw new Error("from inline")</script></head>`)
    const stacks = error.mock.calls.map((call: unknown[]) => String((call[1] as Error).stack))
    expect(stacks[0]).toContain("http://localhost/b.js")
    expect(stacks[1]).toContain("index.html:inline-script-0")
  })

  test("gives each classic script a lexical scope of its own, so a full reload does not redeclare a const, and shares var", async () => {
    stubFetch({ "/b.js": new Response('__html_test_log.push("b sees " + SHARED_BY_A); const THEME = 2') })
    const start = createHtmlStart()
    try {
      for (let starts = 0; starts < 2; starts++) {
        await start.start(options('<head><script>const THEME = 1; var SHARED_BY_A = 5</script><script src="/b.js"></script></head>'))
      }
    } finally {
      Reflect.deleteProperty(globalThis, "SHARED_BY_A")
    }
    expect(evaluated).toEqual(["b sees 5", "b sees 5"])
    expect(error).not.toHaveBeenCalled()
  })

  test("fires error on window for a script that throws, and not for a failure to load", async () => {
    const events: string[] = []
    Object.defineProperty(globalThis, "window", { value: globalThis, configurable: true })
    const listener = (event: Event) => events.push((event as ErrorEvent).message)
    globalThis.addEventListener("error", listener)
    stubFetch({ "/gone.js": new Response("nope", { status: 404, statusText: "Not Found" }), "/gone.css": new Response("nope", { status: 500 }) })
    const failing: HtmlStartOptions = {
      ...options('<head><script src="/gone.js"></script><link rel="stylesheet" href="/gone.css"><script type="module" src="/bad"></script><script type="module" src="/throws"></script></head>'),
      runner: () => ({
        import: async (id) => {
          if (id === "/bad") throw new Error("failed to load")
          if (id === "/throws") throw new Error("thrown by the module")
        },
      }),
    }
    try {
      await createHtmlStart().start(failing)
    } finally {
      globalThis.removeEventListener("error", listener)
    }
    expect(events).toEqual([])
    expect(error).toHaveBeenCalledTimes(4)
  })

  test("runs the entry where the placeholder stands: head and body-prepend modules before it, body modules after it", async () => {
    const html =
      '<head><script type="module" src="/head"></script></head><body><script type="module" src="/prepended"></script><ghia-entry></ghia-entry><script type="module" src="/appended"></script></body>'
    const base = options("")
    await createHtmlStart().start({ ...base, server: { ...base.server, transformIndexHtml: async () => html } })
    expect(imported.filter((id) => id.startsWith("/") || id === ENTRY)).toEqual(["/head", "/prepended", ENTRY, "/appended"])
  })

  test("imports the entry without the app id and DOM globals when the page holds nothing to run", async () => {
    const start = createHtmlStart()
    const base = options("")
    for (const html of [
      "<!doctype html><html><head></head><body><ghia-entry></ghia-entry></body></html>",
      '<!doctype html><html><head><script type="module" src="/@vite/client"></script></head><body><ghia-entry></ghia-entry></body></html>',
      '<html><head><meta name="x"></head><body><ghia-entry></ghia-entry></body></html>',
    ]) {
      imported.length = 0
      await start.start({ ...base, server: { ...base.server, transformIndexHtml: async () => html } })
      expect(imported).toEqual([ENTRY])
    }
  })

  test("warns once per session and runs the entry last when a plugin returned a page without the placeholder", async () => {
    const start = createHtmlStart()
    const base = options("")
    const page = (html: string) => ({ ...base, server: { ...base.server, transformIndexHtml: async () => html } })
    for (let starts = 0; starts < 2; starts++) {
      imported.length = 0
      await start.start(page('<html><head><script type="module" src="/a"></script></head><body><script type="module" src="/b"></script></body></html>'))
      expect(imported.filter((id) => id.startsWith("/") || id === ENTRY)).toEqual(["/a", "/b", ENTRY])
    }
    expect(warn).toHaveBeenCalledTimes(1)
    expect(String(warn.mock.calls[0][0])).toContain("ghia-entry")
  })

  test("warns once and imports the entry when a page without the placeholder holds nothing to run", async () => {
    const start = createHtmlStart()
    const base = options("")
    for (let starts = 0; starts < 2; starts++) {
      imported.length = 0
      await start.start({ ...base, server: { ...base.server, transformIndexHtml: async () => "<html><head></head><body></body></html>" } })
      expect(imported).toEqual([ENTRY])
    }
    expect(warn).toHaveBeenCalledTimes(1)
    expect(String(warn.mock.calls[0][0])).toContain("ghia-entry")
  })

  test("runs the scripts after the entry when the entry throws, then rethrows its error", async () => {
    const base = options("")
    const failure = new Error("entry failed")
    const html = '<head><script type="module" src="/head"></script></head><body><ghia-entry></ghia-entry><script type="module" src="/appended"></script></body>'
    await expect(
      createHtmlStart().start({
        ...base,
        server: { ...base.server, transformIndexHtml: async () => html },
        importEntry: async () => {
          imported.push(ENTRY)
          throw failure
        },
      })
    ).rejects.toBe(failure)
    expect(imported.filter((id) => id.startsWith("/") || id === ENTRY)).toEqual(["/head", ENTRY, "/appended"])
  })

  test("rejects with the error of the entry when a later step throws as well, and logs the later one", async () => {
    const base = options("")
    const failure = new Error("entry failed")
    const html = '<body><ghia-entry></ghia-entry><script type="module" src="http://other.example/x.js"></script></body>'
    await expect(
      createHtmlStart().start({
        ...base,
        server: { ...base.server, transformIndexHtml: async () => html },
        importEntry: async () => {
          throw failure
        },
      })
    ).rejects.toBe(failure)
    expect(String(error.mock.calls[0][1])).toContain("another origin")
  })

  test("forgets the inline modules of the previous start", async () => {
    const start = createHtmlStart()
    await start.start(options('<head><script type="module">export const a = 1</script></head>'))
    const first = imported.find((id) => id.startsWith("virtual:ghia/html-inline/"))!
    await start.start(options('<head><script type="module">export const a = 2</script></head>'))
    const second = imported.filter((id) => id.startsWith("virtual:ghia/html-inline/"))[1]
    const load = (id: string) => (start.plugin.load as (id: string) => unknown)(`\0${id}`)
    expect(load(first)).toBeUndefined()
    expect(load(second)).toBe("export const a = 2")
  })

  test("warns once per tag name, for every tag it does not apply", async () => {
    const start = createHtmlStart()
    const html = '<head><meta name="a"><meta name="b"><title>t</title><link rel="icon" href="/i.png"><!-- comment --></head><body><div></div></body>'
    await start.start(options(html))
    await start.start(options(html))
    const names = warn.mock.calls.map((call: unknown[]) => /<(\w+)>/.exec(String(call[0]))?.[1])
    expect(names).toEqual(["meta", "title", "link", "div"])
  })
})

describe("the injected tags against a real Vite server", () => {
  const originalFetch = globalThis.fetch
  let root: string
  let uninstall: (() => void) | undefined
  let close: (() => Promise<void>) | undefined

  beforeEach(() => {
    mkdirSync(SCRATCH_ROOT, { recursive: true })
    root = mkdtempSync(join(SCRATCH_ROOT, "dev-html-server-"))
    Object.defineProperty(globalThis, "location", { value: new URL("http://localhost/"), configurable: true })
    clearImportedStyles()
  })

  afterEach(async () => {
    uninstall?.()
    uninstall = undefined
    await close?.()
    close = undefined
    globalThis.fetch = originalFetch
    Reflect.deleteProperty(globalThis, "location")
    Reflect.deleteProperty(globalThis, "__html_server_log")
    Reflect.deleteProperty(globalThis, "__html_order")
    rmSync(root, { recursive: true, force: true })
    clearImportedStyles()
  })

  async function start(injected: Plugin): Promise<void> {
    Reflect.set(globalThis, "__html_order", [])
    const htmlStart = createHtmlStart()
    const server = await createServer({
      root,
      configFile: false,
      logLevel: "silent",
      appType: "custom",
      server: { middlewareMode: true, ws: false },
      plugins: [htmlStart.plugin, injected],
      environments: {
        [ENVIRONMENT_NAME]: { consumer: "server", dev: { createEnvironment: (name, config) => createRunnableDevEnvironment(name, config) } },
      },
    })
    close = () => server.close()
    uninstall = installDevFetch(server)
    const environment = server.environments[ENVIRONMENT_NAME]
    if (environment === undefined || !("runner" in environment)) throw new Error("no runnable environment")
    const runnable = environment as ReturnType<typeof createRunnableDevEnvironment>
    await htmlStart.start({
      server,
      // The prelude module belongs to the ghia plugin, which this server does not have.
      runner: () => ({ import: (id) => (id === PRELUDE_MODULE ? Promise.resolve() : runnable.runner.import(id)) }),
      importEntry: async () => void Reflect.get(globalThis, "__html_order").push("entry"),
    })
  }

  test("fetches a stylesheet of the root as CSS, not as the module Vite makes of it for a script", async () => {
    writeFileSync(join(root, "global.css"), ".from-file { color: green }\n")
    await start({
      name: "inject-link",
      transformIndexHtml: () => [{ tag: "link", attrs: { rel: "stylesheet", href: "/global.css" }, injectTo: "head" }],
    })
    expect(importedStyleSnapshot()).toEqual([{ id: "html:link:/global.css", css: ".from-file { color: green }\n" }])
  })

  test("resolves the relative imports of an injected inline module against the root's index.html", async () => {
    mkdirSync(join(root, "src"))
    writeFileSync(join(root, "src", "setup.ts"), 'Reflect.set(globalThis, "__html_server_log", "setup ran")\n')
    await start({
      name: "inject-module",
      transformIndexHtml: () => [{ tag: "script", attrs: { type: "module" }, children: 'import "./src/setup.ts"', injectTo: "head" }],
    })
    expect(Reflect.get(globalThis, "__html_server_log")).toBe("setup ran")
  })

  test("puts the injected tags of the head and of body-prepend before the entry, and those of body after it", async () => {
    const push = (name: string) => `globalThis.__html_order.push("${name}")`
    await start({
      name: "inject-order",
      transformIndexHtml: () => [
        { tag: "script", attrs: { type: "module" }, children: push("head"), injectTo: "head" },
        { tag: "script", attrs: { type: "module" }, children: push("body"), injectTo: "body" },
        { tag: "script", attrs: { type: "module" }, children: push("body-prepend"), injectTo: "body-prepend" },
        { tag: "script", attrs: { type: "module" }, children: push("head-prepend"), injectTo: "head-prepend" },
      ],
    })
    expect(Reflect.get(globalThis, "__html_order")).toEqual(["head-prepend", "head", "body-prepend", "entry", "body"])
  })

  test("runs the inline module of a pre hook, which Vite proxies, and imports the entry once", async () => {
    await start({
      name: "inject-pre",
      transformIndexHtml: {
        order: "pre",
        handler: () => [{ tag: "script", attrs: { type: "module" }, children: 'globalThis.__html_order.push("pre")', injectTo: "head" }],
      },
    })
    expect(Reflect.get(globalThis, "__html_order")).toEqual(["pre", "entry"])
  })

  test("starts with the entry alone when nothing is injected", async () => {
    await start({ name: "inject-nothing" })
    expect(Reflect.get(globalThis, "__html_order")).toEqual(["entry"])
  })
})
