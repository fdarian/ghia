import { createBuilder } from "vite"
import { ghia } from "ghia"
import { solid } from "@ghia/solid/vite"

// The same plugin objects, as `createBuilder` with inline plugins resolves them for each environment and as `server.restart` resolves them again.
delete process.env.VITEST
const plugins = [ghia({ entry: "main.tsx" }), solid()]
for (const run of [1, 2]) {
  const builder = await createBuilder({ configFile: false, root: import.meta.dirname, logLevel: "silent", plugins, environments: { ghia: { build: { rolldownOptions: { input: "main.tsx" } } } } })
  await builder.build(builder.environments.ghia)
  console.log(`BUILT ${run}`)
}
