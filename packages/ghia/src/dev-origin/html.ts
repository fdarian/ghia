import { createHash } from "node:crypto"
import { join, posix } from "node:path"
import type { Plugin } from "vite"
import { parse, type DefaultTreeAdapterMap } from "parse5"
import { updateStyle } from "@ghia/native/imported-styles"
import { APP_ID_MODULE, DOM_GLOBALS_MODULE, ENVIRONMENT_NAME } from "../plugin.js"

type Element = DefaultTreeAdapterMap["element"]
type ParentNode = DefaultTreeAdapterMap["parentNode"]

const SHELL_URL = "/index.html"
const SHELL = "<!doctype html><html><head></head><body></body></html>"
const INLINE_MODULE_PREFIX = "virtual:ghia/html-inline/"
const RESOLVED_PREFIX = "\0"
const CLASSIC_TYPES = new Set(["", "text/javascript", "application/javascript"])
// What a browser sends for the two kinds of subresource: Vite's transform middleware answers a `.css` URL with raw CSS only when `accept` asks for it.
const SHEET_HEADERS = { accept: "text/css,*/*;q=0.1", "sec-fetch-dest": "style" }
const SCRIPT_HEADERS = { accept: "*/*", "sec-fetch-dest": "script" }

export interface HtmlStart {
  /** Serves the inline module scripts, which Vite proxies only in the HTML it reads from disk, as modules of the `ghia` environment. */
  readonly plugin: Plugin
  /** Runs before every start of the app: the first one and each full reload, so that a plugin's tags are evaluated again with the entry. */
  start(options: HtmlStartOptions): Promise<void>
}

export interface HtmlStartOptions {
  readonly server: {
    transformIndexHtml(url: string, html: string): Promise<string>
    readonly config: { readonly base: string }
  }
  readonly runner: () => { import(id: string): Promise<unknown> }
}

type Step =
  | { readonly kind: "sheet"; readonly element: Element }
  | { readonly kind: "classic"; readonly element: Element }
  | { readonly kind: "deferred"; readonly element: Element }

/**
 * The part of a page load that Vite plugins reach through `transformIndexHtml`: the tags they inject into an empty page, applied the way
 * the browser loading `index.html` from the dev server would.
 */
export function createHtmlStart(): HtmlStart {
  const warned = new Set<string>()
  const inlineModules = new Map<string, string>()
  const plugin: Plugin = {
    name: "ghia:html-inline-modules",
    apply: "serve",
    applyToEnvironment: (environment) => environment.name === ENVIRONMENT_NAME,
    resolveId: {
      // Vite's own resolver runs before ordinary plugins, and it must not see this id.
      order: "pre",
      handler(id, importer, options) {
        if (id.startsWith(INLINE_MODULE_PREFIX)) return RESOLVED_PREFIX + id
        // A browser resolves what an inline module imports against the document, which is the root's `index.html`.
        if (importer?.startsWith(RESOLVED_PREFIX + INLINE_MODULE_PREFIX) && (id.startsWith("./") || id.startsWith("../"))) {
          return this.resolve(id, join(this.environment.config.root, "index.html"), options)
        }
      },
    },
    load(id) {
      if (!id.startsWith(RESOLVED_PREFIX + INLINE_MODULE_PREFIX)) return
      return inlineModules.get(id.slice(RESOLVED_PREFIX.length).split("?")[0])
    },
  }
  return {
    plugin,
    async start(options) {
      const html = await options.server.transformIndexHtml(SHELL_URL, SHELL)
      const viteClient = posix.join(options.server.config.base, "/@vite/client")
      const steps: Step[] = []
      for (const element of elementsOf(parse(html))) {
        const step = classify(element, viteClient, warned)
        if (step !== undefined) steps.push(step)
      }
      // An app whose plugins inject nothing starts as before, so a config without the entry transform still sees `window` undefined at load.
      if (steps.length === 0) return
      // What the entry gets in front of its own code, when the HTML has something to run: a script and a relative `fetch` need `window` and `location`, and the app id comes first.
      await options.runner().import(APP_ID_MODULE)
      await options.runner().import(DOM_GLOBALS_MODULE)
      const base = options.server.config.base
      await applySheets(steps)
      // A browser runs a classic script as the parser meets it and defers modules until the document is parsed.
      for (const step of steps) if (step.kind === "classic") await runClassic(step.element)
      const seen = new Map<string, number>()
      for (const step of steps) {
        if (step.kind !== "deferred") continue
        await runDeferred(step.element, base, options.runner(), (code) => {
          // Named by its text, so a reload reuses the entries and the map and the module graph stay as large as the distinct scripts; the
          // same text twice in one page is two scripts, and the query makes the second a module of its own.
          const id = `${INLINE_MODULE_PREFIX}${createHash("sha1").update(code).digest("hex").slice(0, 16)}.js`
          const repeats = seen.get(id) ?? 0
          seen.set(id, repeats + 1)
          inlineModules.set(id, code)
          return repeats === 0 ? id : `${id}?n=${repeats}`
        })
      }
    },
  }
}

function elementsOf(parent: ParentNode): Element[] {
  const elements: Element[] = []
  for (const child of parent.childNodes) {
    if (!("tagName" in child)) continue
    elements.push(child, ...elementsOf(child))
  }
  return elements
}

function attribute(element: Element, name: string): string | undefined {
  return element.attrs.find((attr) => attr.name === name)?.value
}

function textOf(element: Element): string {
  return element.childNodes.map((child) => ("value" in child ? child.value : "")).join("")
}

function classify(element: Element, viteClient: string, warned: Set<string>): Step | undefined {
  switch (element.tagName) {
    case "html":
    case "head":
    case "body":
      return undefined
    case "style":
      return { kind: "sheet", element }
    case "link": {
      const rel = relOf(element)
      // Browsers apply an alternate stylesheet only when the user picks it.
      if (rel.includes("stylesheet")) return rel.includes("alternate") ? undefined : { kind: "sheet", element }
      break
    }
    case "script":
      return classifyScript(element, viteClient)
  }
  warnNotApplied(element.tagName, warned)
  return undefined
}

function relOf(element: Element): string[] {
  return (attribute(element, "rel") ?? "").toLowerCase().split(/\s+/)
}

function classifyScript(element: Element, viteClient: string): Step | undefined {
  const source = attribute(element, "src")
  // The module runner is the app's HMR client.
  if (source === viteClient) return undefined
  // A browser that runs modules skips these.
  if (attribute(element, "nomodule") !== undefined) return undefined
  const type = (attribute(element, "type") ?? "").trim().toLowerCase()
  if (type === "importmap") throw new Error('ghia dev does not support <script type="importmap"> injected by a plugin')
  if (type === "module") return { kind: "deferred", element }
  if (!CLASSIC_TYPES.has(type)) return undefined
  // `defer` and `async` do nothing to an inline classic script. `async` is run in the deferred phase, not as a browser would
  // (whenever it arrives): there is one JS realm and no network wait to race.
  const deferred = source !== undefined && (attribute(element, "defer") !== undefined || attribute(element, "async") !== undefined)
  return { kind: deferred ? "deferred" : "classic", element }
}

async function applySheets(steps: readonly Step[]): Promise<void> {
  let styles = 0
  for (const step of steps) {
    if (step.kind !== "sheet") continue
    if (step.element.tagName === "style") {
      updateStyle(`html:style:${styles}`, textOf(step.element))
      styles += 1
      continue
    }
    const href = attribute(step.element, "href")
    if (href === undefined) throw new Error('A plugin injected a <link rel="stylesheet"> without an href')
    const located = locate(href)
    try {
      updateStyle(`html:link:${href}`, await fetchText(located, SHEET_HEADERS))
    } catch (error) {
      reportFailure(`<link rel="stylesheet" href="${href}">`, error)
    }
  }
}

type Located = { readonly url: URL; readonly local: boolean }

/** A `src` or `href` as a browser resolves it, against the document URL. */
function locate(value: string): Located {
  const location = Reflect.get(globalThis, "location") as { readonly href: string } | undefined
  if (location === undefined) throw new Error("location is not defined, so the URL of a tag injected into index.html cannot be resolved")
  const url = new URL(value, location.href)
  return { url, local: url.origin === new URL(location.href).origin }
}

/** What the dev fetch takes for a URL: the middlewares run on a path with the base, as they do for a request from a browser. */
function requestTarget(located: Located): string {
  return located.local ? located.url.pathname + located.url.search : located.url.href
}

/** What the module runner takes: a path of the module graph, which has no base. */
function moduleId(located: Located, base: string): string {
  const path = located.url.pathname + located.url.search
  if (base === "/" || !located.url.pathname.startsWith(base)) return path
  return `/${path.slice(base.length)}`
}

async function fetchText(located: Located, headers: Record<string, string>): Promise<string> {
  const target = requestTarget(located)
  const response = await fetch(target, { headers })
  if (!response.ok) throw new Error(`${target} answered ${response.status} ${response.statusText}`)
  return response.text()
}

/** What a browser does with a tag that fails: it logs the error and fires `error` on `window`, and the page goes on. */
function reportFailure(tag: string, error: unknown): void {
  console.error(`ghia dev: ${tag} failed and was skipped`, error)
  const target = Reflect.get(globalThis, "window") as { dispatchEvent?: (event: Event) => boolean } | undefined
  const ErrorEventClass = Reflect.get(globalThis, "ErrorEvent") as (new (type: string, init: object) => Event) | undefined
  if (typeof target?.dispatchEvent !== "function" || ErrorEventClass === undefined) return
  const message = error instanceof Error ? error.message : String(error)
  target.dispatchEvent(new ErrorEventClass("error", { message, error }))
}

function describeScript(element: Element): string {
  const source = attribute(element, "src")
  return source === undefined ? "<script>" : `<script src="${source}">`
}

async function runClassic(element: Element): Promise<void> {
  const source = attribute(element, "src")
  const located = source === undefined ? undefined : locate(source)
  try {
    const code = located === undefined ? textOf(element) : await fetchText(located, SCRIPT_HEADERS)
    ;(0, eval)(code)
  } catch (error) {
    reportFailure(describeScript(element), error)
  }
}

async function runDeferred(
  element: Element,
  base: string,
  runner: ReturnType<HtmlStartOptions["runner"]>,
  registerInline: (code: string) => string
): Promise<void> {
  if (attribute(element, "type")?.trim().toLowerCase() !== "module") return runClassic(element)
  const source = attribute(element, "src")
  let id: string
  if (source === undefined) {
    id = registerInline(textOf(element))
  } else {
    const located = locate(source)
    if (!located.local) throw new Error(`ghia dev cannot load <script type="module" src="${source}">: a module of another origin is not supported`)
    id = moduleId(located, base)
  }
  try {
    await runner.import(id)
  } catch (error) {
    reportFailure(describeScript(element), error)
  }
}

function warnNotApplied(tagName: string, warned: Set<string>): void {
  if (warned.has(tagName)) return
  warned.add(tagName)
  console.warn(
    `A plugin injected a <${tagName}> into index.html; ghia dev applies only scripts, <style> and <link rel="stylesheet"> from it, so it is ignored.`
  )
}
