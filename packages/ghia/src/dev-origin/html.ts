import { createHash } from "node:crypto"
import { join, posix } from "node:path"
import type { Plugin } from "vite"
import type { DefaultTreeAdapterMap } from "parse5"
import { updateStyle } from "@ghia/native/imported-styles"
import { ENVIRONMENT_NAME, PRELUDE_MODULE } from "../plugin.js"

type Element = DefaultTreeAdapterMap["element"]
type ParentNode = DefaultTreeAdapterMap["parentNode"]

const SHELL_URL = "/index.html"
// A custom element, so Vite's dev HTML hook leaves it alone (it pre-transforms the module scripts of a page in the client environment).
const ENTRY_TAG = "ghia-entry"
const SHELL = `<!doctype html><html><head></head><body><${ENTRY_TAG}></${ENTRY_TAG}></body></html>`
const SHELL_TAGS = new Set(["html", "head", "body", ENTRY_TAG])
const INLINE_MODULE_PREFIX = "virtual:ghia/html-inline/"
const RESOLVED_PREFIX = "\0"
const CLASSIC_TYPES = new Set(["", "text/javascript", "application/javascript"])
// What a browser sends for the two kinds of subresource: Vite's transform middleware answers a `.css` URL with raw CSS only when `accept` asks for it.
const SHEET_HEADERS = { accept: "text/css,*/*;q=0.1", "sec-fetch-dest": "style" }
const SCRIPT_HEADERS = { accept: "*/*", "sec-fetch-dest": "script" }

export interface HtmlStart {
  /** Serves the inline module scripts that Vite does not proxy (those of normal and post `transformIndexHtml` hooks) as modules of the `ghia` environment. */
  readonly plugin: Plugin
  /** One start of the app: the first one and each full reload, so that a plugin's tags are evaluated again with the entry, which runs where `<ghia-entry>` stands in the body. */
  start(options: HtmlStartOptions): Promise<void>
}

export interface HtmlStartOptions {
  readonly server: {
    transformIndexHtml(url: string, html: string): Promise<string>
    readonly config: { readonly base: string }
  }
  readonly runner: () => { import(id: string): Promise<unknown> }
  readonly importEntry: () => Promise<unknown>
}

type Step =
  | { readonly kind: "entry" }
  | { readonly kind: "sheet"; readonly element: Element }
  | { readonly kind: "classic"; readonly element: Element }
  | { readonly kind: "deferred"; readonly element: Element }

/**
 * The part of a page load that Vite plugins reach through `transformIndexHtml`: the tags they inject into an empty page, applied the way
 * the browser loading `index.html` from the dev server would.
 */
export function createHtmlStart(): HtmlStart {
  const warned = new Set<string>()
  let warnedMissingEntry = false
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
      inlineModules.clear()
      const html = await options.server.transformIndexHtml(SHELL_URL, SHELL)
      const viteClient = posix.join(options.server.config.base, "/@vite/client")
      const steps = await stepsOf(html, viteClient, warned)
      if (!steps.some((step) => step.kind === "entry")) {
        if (!warnedMissingEntry) {
          warnedMissingEntry = true
          console.warn(`A plugin replaced the page ghia dev gave it and left out <${ENTRY_TAG}>, so the app entry has no position in it; it runs after the last script.`)
        }
        steps.push({ kind: "entry" })
      }
      // An app whose plugins inject nothing starts as before, so a config without the entry transform still sees `window` undefined at load.
      if (steps.length === 1) {
        await options.importEntry()
        return
      }
      // What the entry gets in front of its own code, when the HTML has something to run: a script and a relative `fetch` need `window` and `location`, and the app id comes first.
      // A virtual module, not `runner.import("@ghia/native/dom-globals")`: a direct import has no importer, so Vite does not externalize
      // the bare id, inlines the whole @ghia/native graph into the runner, and the entry's own externalized imports load it a second time.
      await options.runner().import(PRELUDE_MODULE)
      const base = options.server.config.base
      await applySheets(steps)
      let inlineScripts = 0
      const nextInlineName = () => `index.html:inline-script-${inlineScripts++}`
      // A browser runs a classic script as the parser meets it and defers modules until the document is parsed.
      for (const step of steps) if (step.kind === "classic") await runClassic(step.element, nextInlineName)
      const seen = new Map<string, number>()
      let entryError: { readonly error: unknown } | undefined
      try {
        for (const step of steps) {
          if (step.kind === "entry") {
            // The scripts after the entry still run, as they would in a page whose entry threw; the error is for dev() and the reload queue.
            try {
              await options.importEntry()
            } catch (error) {
              entryError = { error }
            }
            continue
          }
          if (step.kind !== "deferred") continue
          await runDeferred(
            step.element,
            base,
            options.runner(),
            (code) => {
              // Named by its text, so a reload reuses the entries and the module graph stays as large as the distinct scripts; the
              // same text twice in one page is two scripts, and the query makes the second a module of its own.
              const id = `${INLINE_MODULE_PREFIX}${createHash("sha1").update(code).digest("hex").slice(0, 16)}.js`
              const repeats = seen.get(id) ?? 0
              seen.set(id, repeats + 1)
              inlineModules.set(id, code)
              return repeats === 0 ? id : `${id}?n=${repeats}`
            },
            nextInlineName
          )
        }
      } catch (error) {
        // A step that throws outside the reported failures stops the walk, but a failed entry stays the error that rejects the start.
        if (entryError === undefined) throw error
        console.error("ghia dev: a tag after the failed entry threw and the rest were skipped", error)
      }
      if (entryError !== undefined) throw entryError.error
    },
  }
}

async function stepsOf(html: string, viteClient: string, warned: Set<string>): Promise<Step[]> {
  const shell = shellOnly(html, viteClient)
  if (shell !== undefined) return shell.entry ? [{ kind: "entry" }] : []
  // Parsing costs startup time that an app whose plugins inject no tags should not pay.
  const parse5 = await import("parse5")
  const steps: Step[] = []
  for (const element of elementsOf(parse5.parse(html))) {
    const step = classify(element, viteClient, warned)
    if (step !== undefined) steps.push(step)
  }
  return steps
}

/** What `html` holds when every tag in it is the shell's or the one Vite client script, which is dropped anyway; undefined when a plugin injected a tag. */
function shellOnly(html: string, viteClient: string): { readonly entry: boolean } | undefined {
  const escaped = viteClient.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")
  const withoutClient = html.replace(new RegExp(`<script\\b[^>]*\\bsrc="${escaped}"[^>]*></script>`), "")
  let entry = false
  for (const match of withoutClient.matchAll(/<([a-zA-Z][^\s/>]*)/g)) {
    const tag = match[1].toLowerCase()
    if (!SHELL_TAGS.has(tag)) return undefined
    if (tag === ENTRY_TAG) entry = true
  }
  return { entry }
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
    case ENTRY_TAG:
      return { kind: "entry" }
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

/** A tag that did not load: a browser logs it and goes on, and fires `error` at the element, which nothing here can listen on. */
function reportFailure(tag: string, error: unknown): void {
  console.error(`ghia dev: ${tag} failed and was skipped`, error)
}

/** A classic script that threw while evaluating: also an `error` event on `window` (when `window.dispatchEvent` and `ErrorEvent` exist), as in a browser. */
function reportEvaluationError(tag: string, error: unknown): void {
  reportFailure(tag, error)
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

async function runClassic(element: Element, nextInlineName: () => string): Promise<void> {
  const source = attribute(element, "src")
  const located = source === undefined ? undefined : locate(source)
  let code: string
  try {
    code = located === undefined ? textOf(element) : await fetchText(located, SCRIPT_HEADERS)
  } catch (error) {
    return reportFailure(describeScript(element), error)
  }
  try {
    // Indirect eval gives each script a lexical scope of its own: a top-level `const` in the realm's global scope would survive a full reload and throw as a duplicate on the next start.
    (0, eval)(`${code}\n//# sourceURL=${located === undefined ? nextInlineName() : located.url.href}`)
  } catch (error) {
    reportEvaluationError(describeScript(element), error)
  }
}

async function runDeferred(
  element: Element,
  base: string,
  runner: ReturnType<HtmlStartOptions["runner"]>,
  registerInline: (code: string) => string,
  nextInlineName: () => string
): Promise<void> {
  if (attribute(element, "type")?.trim().toLowerCase() !== "module") return runClassic(element, nextInlineName)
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
    // The runner does not say whether its error came from loading the module or from running its code, so no `error` event on `window`.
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
