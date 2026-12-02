import { afterEach, beforeEach, describe, expect, test } from "bun:test"
import { cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs"
import { join } from "node:path"

const PACKAGE_ROOT = join(import.meta.dirname, "..", "..")
const CLI = join(PACKAGE_ROOT, "dist", "cli.js")
const SCRATCH_ROOT = join(PACKAGE_ROOT, "fixtures", "tmp")
const TIMEOUT_MS = 30_000

interface Sheet {
  readonly id: string
  readonly css: string
}

interface Run {
  readonly process: Bun.Subprocess<"ignore", "pipe", "pipe">
  readonly output: () => string
  waitFor(predicate: (output: string) => boolean, description: string): Promise<void>
}

const running: Bun.Subprocess[] = []
let appDir: string

function spawn(command: string[], cwd: string): Run {
  const child = Bun.spawn(command, { cwd, env: process.env, stdin: "ignore", stdout: "pipe", stderr: "pipe" })
  running.push(child)
  let output = ""
  const collect = async (stream: ReadableStream<Uint8Array>) => {
    const decoder = new TextDecoder()
    for await (const chunk of stream) output += decoder.decode(chunk, { stream: true })
  }
  void collect(child.stdout)
  void collect(child.stderr)
  return {
    process: child,
    output: () => output,
    async waitFor(predicate, description) {
      const deadline = Date.now() + TIMEOUT_MS
      while (!predicate(output)) {
        if (child.exitCode !== null) throw new Error(`exited before ${description}:\n${output}`)
        if (Date.now() > deadline) throw new Error(`timed out waiting for ${description}:\n${output}`)
        await Bun.sleep(50)
      }
    },
  }
}

async function runToExit(command: string[], cwd: string): Promise<string> {
  const run = spawn(command, cwd)
  const code = await run.process.exited
  if (code !== 0) throw new Error(`${command.join(" ")} exited ${code}:\n${run.output()}`)
  return run.output()
}

async function runToFailure(command: string[], cwd: string): Promise<string> {
  const run = spawn(command, cwd)
  const code = await run.process.exited
  if (code === 0) throw new Error(`${command.join(" ")} succeeded, but was expected to fail:\n${run.output()}`)
  return run.output()
}

const BASE64 = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"

/** The 1-based source line of the first mapped segment on each generated line (undefined for a line without one). */
function sourceLines(mappings: string): (number | undefined)[] {
  let sourceLine = 0
  return mappings.split(";").map((group) => {
    let first: number | undefined
    for (const segment of group.split(",")) {
      if (segment === "") continue
      const fields: number[] = []
      let value = 0
      let shift = 0
      for (const character of segment) {
        const digit = BASE64.indexOf(character)
        value += (digit & 31) << shift
        if (digit & 32) {
          shift += 5
          continue
        }
        fields.push(value & 1 ? -(value >> 1) : value >> 1)
        value = 0
        shift = 0
      }
      if (fields.length < 4) continue
      sourceLine += fields[2] ?? 0
      first ??= sourceLine + 1
    }
    return first
  })
}

function lines(output: string, prefix: string): string[] {
  return output
    .split("\n")
    .filter((line) => line.startsWith(prefix))
    .map((line) => line.slice(prefix.length))
}

function snapshots(output: string): Sheet[][] {
  return lines(output, "CSS_STYLES ").map((line) => JSON.parse(line) as Sheet[])
}

function lastSnapshot(output: string): Sheet[] | undefined {
  return snapshots(output).at(-1)
}

function classes(output: string): Record<string, string> {
  const [line] = lines(output, "CSS_CLASSES ")
  if (line === undefined) throw new Error(`the entry printed no class map:\n${output}`)
  return JSON.parse(line) as Record<string, string>
}

function sheetEnding(sheets: readonly Sheet[], suffix: string): Sheet | undefined {
  return sheets.find((sheet) => sheet.id.endsWith(suffix))
}

function copyFixture(name: string): string {
  mkdirSync(SCRATCH_ROOT, { recursive: true })
  const directory = mkdtempSync(join(SCRATCH_ROOT, `${name}-`))
  cpSync(join(PACKAGE_ROOT, "fixtures", name), directory, {
    recursive: true,
    filter: (source) => !source.endsWith("/dist"),
  })
  return directory
}

beforeEach(() => {
  appDir = copyFixture("css")
})

afterEach(async () => {
  for (const child of running.splice(0)) {
    child.kill("SIGKILL")
    await child.exited
  }
  rmSync(appDir, { recursive: true, force: true })
})

describe("ghia dev with imported CSS", () => {
  test(
    "applies a plain sheet and a CSS module",
    async () => {
      const run = spawn(["bun", CLI, "dev"], appDir)
      await run.waitFor((output) => lastSnapshot(output) !== undefined, "the imported styles")

      const sheets = lastSnapshot(run.output())
      expect(sheets?.length).toBe(2)
      expect(sheetEnding(sheets ?? [], "/app.css")?.css).toContain("color: red")
      const card = sheetEnding(sheets ?? [], "/card.module.css")
      expect(card?.css).toContain(`.${classes(run.output()).card}`)
    },
    TIMEOUT_MS * 2
  )

  test(
    "updates a sheet in place when its file is edited, without running the entry again",
    async () => {
      const run = spawn(["bun", CLI, "dev"], appDir)
      await run.waitFor((output) => lastSnapshot(output) !== undefined, "the imported styles")

      const file = join(appDir, "app.css")
      writeFileSync(file, readFileSync(file, "utf8").replace("red", "blue"))
      await run.waitFor((output) => sheetEnding(lastSnapshot(output) ?? [], "/app.css")?.css.includes("blue") === true, "the edited sheet")

      const sheets = lastSnapshot(run.output())
      expect(sheets?.map((sheet) => sheet.id.split("/").at(-1))).toEqual(["app.css", "card.module.css"])
      expect(lines(run.output(), "CSS_ENTRY_RUN")).toHaveLength(1)
    },
    TIMEOUT_MS * 2
  )

  test(
    "removes a sheet the entry no longer imports when the entry is edited",
    async () => {
      const run = spawn(["bun", CLI, "dev"], appDir)
      await run.waitFor((output) => lastSnapshot(output) !== undefined, "the imported styles")

      const entry = join(appDir, "main.ts")
      writeFileSync(entry, readFileSync(entry, "utf8").replace('import "./app.css"\n', ""))
      await run.waitFor((output) => lines(output, "CSS_ENTRY_RUN").length === 2, "the second entry run")
      await run.waitFor((output) => lastSnapshot(output)?.length === 1, "the sheets of the second run")

      const sheets = lastSnapshot(run.output())
      expect(sheets?.map((sheet) => sheet.id.split("/").at(-1))).toEqual(["card.module.css"])
    },
    TIMEOUT_MS * 2
  )

  test(
    "applies a sheet again when an import that was dropped comes back, without running the entry again",
    async () => {
      const entry = join(appDir, "main.ts")
      writeFileSync(entry, `import "./widget.ts"\n${readFileSync(entry, "utf8")}`)
      writeFileSync(join(appDir, "extra.css"), ".extra {\n  color: green;\n}\n")
      const widget = join(appDir, "widget.ts")
      const withImport = 'import "./extra.css"\nif (import.meta.hot) import.meta.hot.accept()\n'
      writeFileSync(widget, withImport)

      const run = spawn(["bun", CLI, "dev"], appDir)
      await run.waitFor((output) => sheetEnding(lastSnapshot(output) ?? [], "/extra.css") !== undefined, "the sheet of the widget")

      writeFileSync(widget, withImport.replace('import "./extra.css"\n', ""))
      await run.waitFor((output) => sheetEnding(lastSnapshot(output) ?? [], "/extra.css") === undefined, "the sheet to be removed")

      writeFileSync(widget, withImport)
      await run.waitFor((output) => sheetEnding(lastSnapshot(output) ?? [], "/extra.css") !== undefined, "the sheet to come back")
      expect(lines(run.output(), "CSS_ENTRY_RUN")).toHaveLength(1)
    },
    TIMEOUT_MS * 2
  )
})

describe("ghia build with imported CSS", () => {
  test(
    "writes no CSS file, and the bundle applies the minified CSS when it runs",
    async () => {
      await runToExit(["bun", CLI, "build", "--no-compile"], appDir)
      const dist = join(appDir, "dist")
      expect(readdirSync(dist, { recursive: true }).filter((file) => String(file).endsWith(".css"))).toEqual([])
      expect(existsSync(join(dist, "main.js"))).toBe(true)

      const output = await runToExit(["bun", join(dist, "main.js")], appDir)
      const sheets = lastSnapshot(output) ?? []
      expect(sheets).toHaveLength(1)
      const css = sheets[0]?.css ?? ""
      expect(css).toContain(".app{color:red}")
      expect(css).toContain(`.${classes(output).card}{padding:4px}`)
    },
    TIMEOUT_MS * 2
  )
  test(
    "fails when a stylesheet is only imported dynamically, because no chunk would apply it",
    async () => {
      writeFileSync(join(appDir, "lazy.css"), ".lazy { color: blue; }\n")
      const entry = join(appDir, "main.ts")
      writeFileSync(entry, `${readFileSync(entry, "utf8")}\nvoid import("./lazy.css")\n`)

      const failure = await runToFailure(["bun", CLI, "build", "--no-compile"], appDir)
      expect(failure).toContain("The build produced CSS that no chunk applies")
      expect(failure).toContain("Import the CSS statically from a module")
    },
    TIMEOUT_MS * 2
  )

  test(
    "fails when build.cssCodeSplit is false, because the one CSS file is applied by no chunk",
    async () => {
      writeFileSync(
        join(appDir, "vite.config.ts"),
        `import { defineConfig } from "vite"
import { ghia } from "ghia"

export default defineConfig({
  plugins: [ghia({ entry: "main.ts" })],
  environments: { ghia: { build: { cssCodeSplit: false } } },
})
`
      )

      const failure = await runToFailure(["bun", CLI, "build", "--no-compile"], appDir)
      expect(failure).toContain("The build produced CSS that no chunk applies")
    },
    TIMEOUT_MS * 2
  )

  test(
    "keeps a stylesheet that a module imports as a URL",
    async () => {
      writeFileSync(join(appDir, "theme.css"), ".theme { color: blue; }\n")
      const entry = join(appDir, "main.ts")
      writeFileSync(entry, `import themeUrl from "./theme.css?url"\nconsole.log(themeUrl)\n${readFileSync(entry, "utf8")}`)

      await runToExit(["bun", CLI, "build", "--no-compile"], appDir)
      expect(readdirSync(join(appDir, "dist", "assets")).filter((file) => file.endsWith(".css"))).toHaveLength(1)
    },
    TIMEOUT_MS * 2
  )
  test(
    "builds twice in a row when a module starts a Worker and imports a CSS file as a URL",
    async () => {
      writeFileSync(join(appDir, "theme.css"), ".theme { color: blue; }\n")
      writeFileSync(join(appDir, "worker.ts"), "self.postMessage(1)\n")
      const entry = join(appDir, "main.ts")
      writeFileSync(
        entry,
        `import themeUrl from "./theme.css?url"\nconsole.log(themeUrl)\nvoid new Worker(new URL("./worker.ts", import.meta.url))\n${readFileSync(entry, "utf8")}`
      )

      await runToExit(["bun", CLI, "build", "--no-compile"], appDir)
      await runToExit(["bun", CLI, "build", "--no-compile"], appDir)
    },
    TIMEOUT_MS * 3
  )

  test(
    "copies a CSS file of the public directory without failing the build",
    async () => {
      mkdirSync(join(appDir, "public"))
      writeFileSync(join(appDir, "public", "x.css"), ".x { color: blue; }\n")

      await runToExit(["bun", CLI, "build", "--no-compile"], appDir)
      expect(existsSync(join(appDir, "dist", "x.css"))).toBe(true)
    },
    TIMEOUT_MS * 2
  )

  test(
    "fails when a plugin writes a CSS file to the output directory itself",
    async () => {
      writeFileSync(
        join(appDir, "vite.config.ts"),
        `import { mkdirSync, writeFileSync } from "node:fs"
import { join } from "node:path"
import { defineConfig } from "vite"
import { ghia } from "ghia"

export default defineConfig({
  plugins: [
    ghia({ entry: "main.ts" }),
    {
      name: "writes-css",
      writeBundle(options) {
        mkdirSync(join(options.dir, "assets"), { recursive: true })
        writeFileSync(join(options.dir, "assets", "written.css"), ".written{}")
      },
    },
  ],
})
`
      )

      const failure = await runToFailure(["bun", CLI, "build", "--no-compile"], appDir)
      expect(failure).toContain("A plugin wrote CSS to the output directory")
      expect(failure).toContain("assets/written.css")
    },
    TIMEOUT_MS * 2
  )
  function inlineMapText(code: string): string {
    const encoded = /\/\/# sourceMappingURL=data:application\/json;(?:charset=utf-8;)?base64,(\S+)\s*$/.exec(code)?.[1]
    if (encoded === undefined) throw new Error(`the chunk has no inline source map:\n${code}`)
    return Buffer.from(encoded, "base64").toString("utf8")
  }

  for (const sourcemap of ["true", '"inline"']) {
    test(
      `keeps the lines of the source map on the code they came from with sourcemap: ${sourcemap}`,
      async () => {
        writeFileSync(
          join(appDir, "vite.config.ts"),
          `import { defineConfig } from "vite"
import { ghia } from "ghia"

export default defineConfig({
  plugins: [ghia({ entry: "main.ts" })],
  environments: { ghia: { build: { sourcemap: ${sourcemap} } } },
})
`
        )
        await runToExit(["bun", CLI, "build", "--no-compile"], appDir)

        const code = readFileSync(join(appDir, "dist", "main.js"), "utf8")
        const mapText = sourcemap === "true" ? readFileSync(join(appDir, "dist", "main.js.map"), "utf8") : inlineMapText(code)
        const map = JSON.parse(mapText) as { mappings: string }
        const generatedLine = code.split("\n").findIndex((line) => line.includes('console.log("CSS_ENTRY_RUN")'))
        const original = readFileSync(join(appDir, "main.ts"), "utf8").split("\n")
        expect(sourceLines(map.mappings)[generatedLine]).toBe(original.findIndex((line) => line.includes('console.log("CSS_ENTRY_RUN")')) + 1)
      },
      TIMEOUT_MS * 2
    )
  }
})
