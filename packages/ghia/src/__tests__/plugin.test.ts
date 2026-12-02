import { expect, test } from "bun:test"
import type { Plugin } from "vite"
import { join } from "node:path"
import { ghia, type GhiaPluginApi } from "../../dist/index.js"

function clientDefaults(userValue: boolean | undefined) {
  const plugin = ghia({ entry: "main.ts" })[0] as Plugin
  const hook = plugin.configEnvironment
  if (typeof hook !== "function") throw new Error("configEnvironment is a function hook")
  const environment = userValue === undefined ? {} : { optimizeDeps: { noDiscovery: userValue } }
  return hook.call({} as never, "client", environment, { command: "serve", mode: "development" })
}

test("the client environment skips dependency discovery unless the config says otherwise", () => {
  expect(clientDefaults(undefined)).toEqual({ optimizeDeps: { noDiscovery: true } })
  expect(clientDefaults(false)).toBeUndefined()
  expect(clientDefaults(true)).toBeUndefined()
})

const APP_ROOT = join(import.meta.dirname, "..", "..", "fixtures", "app")

async function resolvedPlugin(): Promise<Plugin<GhiaPluginApi>> {
  const plugin = ghia({ entry: "main.ts", appId: "fixture" })[0]
  const configResolved = plugin.configResolved
  if (typeof configResolved !== "function") throw new Error("configResolved is a function hook")
  await configResolved.call({} as never, { root: APP_ROOT, inlineConfig: {}, environments: { ghia: { build: {} } } } as never)
  return plugin
}

function transformedEntry(plugin: Plugin<GhiaPluginApi>): string {
  const hook = plugin.transform as { handler: Function }
  const result = hook.handler.call({ environment: { name: "ghia" } }, "main()", join(APP_ROOT, "main.ts"))
  return result.code
}

function preludeModule(plugin: Plugin<GhiaPluginApi>): string {
  return (plugin.load as Function).call({ environment: { name: "ghia" } }, "\0virtual:ghia/prelude")
}

const entryFile = join(APP_ROOT, "main.ts")
const framework = (name: string, imports: string[], compiles: (entry: string) => boolean) => ({ name, imports, compiles })
const entryAfter = (...imports: string[]) =>
  `import "virtual:ghia/app-id"; import "@ghia/native/dom-globals"; ${imports.map((id) => `import "${id}"; `).join("")}main()`
const preludeAfter = (...imports: string[]) =>
  `import "virtual:ghia/app-id";\nimport "@ghia/native/dom-globals";\n${imports.map((id) => `import "${id}";\n`).join("")}`

test("the modules of a registered framework are imported by the entry and the prelude, after dom-globals, in order", async () => {
  const plugin = await resolvedPlugin()
  expect(transformedEntry(plugin)).toBe(entryAfter())
  expect(preludeModule(plugin)).toBe(preludeAfter())

  const api = plugin.api as GhiaPluginApi
  api.registerPreludeCandidate(framework("fixture", ["@fixture/register", "@fixture/second"], () => true))
  expect(transformedEntry(plugin)).toBe(entryAfter("@fixture/register", "@fixture/second"))
  expect(preludeModule(plugin)).toBe(preludeAfter("@fixture/register", "@fixture/second"))
})

test("a single framework loads its adapter even when its filter does not match the entry", async () => {
  const plugin = await resolvedPlugin()
  const api = plugin.api as GhiaPluginApi
  api.registerPreludeCandidate(framework("only", ["@only/register"], () => false))
  expect(transformedEntry(plugin)).toBe(entryAfter("@only/register"))
  expect(preludeModule(plugin)).toBe(preludeAfter("@only/register"))
})

test("several frameworks are told apart by the entry, whatever order they registered in", async () => {
  const plugin = await resolvedPlugin()
  const api = plugin.api as GhiaPluginApi
  api.registerPreludeCandidate(framework("first", ["@first/register"], (entry) => entry !== entryFile))
  api.registerPreludeCandidate(framework("second", ["@second/register"], (entry) => entry === entryFile))
  expect(transformedEntry(plugin)).toBe(entryAfter("@second/register"))
  expect(preludeModule(plugin)).toBe(preludeAfter("@second/register"))
})

test("an entry that several frameworks compile, or none of them, is an error that names them", async () => {
  const plugin = await resolvedPlugin()
  const api = plugin.api as GhiaPluginApi
  api.registerPreludeCandidate(framework("first", ["@first/register"], () => true))
  api.registerPreludeCandidate(framework("second", ["@second/register"], () => true))
  expect(() => transformedEntry(plugin)).toThrow(/first and second compile the entry .*main\.ts.*loads one adapter/)
  expect(() => preludeModule(plugin)).toThrow(/first and second compile/)

  api.registerPreludeCandidate(framework("first", [], () => false))
  api.registerPreludeCandidate(framework("second", [], () => false))
  expect(() => transformedEntry(plugin)).toThrow(/none of them compiles the entry/)
})

test("a framework registered again under its name replaces the earlier registration, as a second resolve of the same plugin does", async () => {
  const plugin = await resolvedPlugin()
  const api = plugin.api as GhiaPluginApi
  api.registerPreludeCandidate(framework("solid()", ["@old/register"], () => true))
  api.registerPreludeCandidate(framework("solid()", ["@new/register"], () => true))
  expect(transformedEntry(plugin)).toBe(entryAfter("@new/register"))
  expect(preludeModule(plugin)).toBe(preludeAfter("@new/register"))
})
