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

test("a module a framework plugin adds to preludeImports is imported by the entry and the prelude, after dom-globals", async () => {
  const plugin = await resolvedPlugin()
  expect(transformedEntry(plugin)).toBe(
    'import "virtual:ghia/app-id"; import "@ghia/native/dom-globals"; main()'
  )
  expect(preludeModule(plugin)).toBe('import "virtual:ghia/app-id";\nimport "@ghia/native/dom-globals";\n')

  const api = plugin.api as GhiaPluginApi
  api.preludeImports.push("@fixture/register", "@fixture/second")
  expect(transformedEntry(plugin)).toBe(
    'import "virtual:ghia/app-id"; import "@ghia/native/dom-globals"; import "@fixture/register"; import "@fixture/second"; main()'
  )
  expect(preludeModule(plugin)).toBe(
    'import "virtual:ghia/app-id";\nimport "@ghia/native/dom-globals";\nimport "@fixture/register";\nimport "@fixture/second";\n'
  )
})
