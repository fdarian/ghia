import { existsSync, readFileSync } from "node:fs"
import { extname, join } from "node:path"

/** A `url()` of a font by a path from the Vite root, in CSS text or in the CSS of a JS string, where its quotes may be escaped. */
const DEV_FONT_URL = /url\(\s*(\\?["']?)(\/[^"'\\)\s?]+\.(?:ttf|otf|ttc|woff2?))\1\s*\)/gi

/** Replaces each font `url()` whose file is under one of `roots` with a `data:` URL; the rest stays as it is. */
export function inlineDevFontUrls(code: string, roots: readonly string[]): string {
  if (!code.includes("url(")) return code
  return code.replace(DEV_FONT_URL, (match, quote: string, path: string) => {
    const file = roots.map((root) => join(root, path)).find((candidate) => existsSync(candidate))
    if (file === undefined) return match
    return `url(${quote}data:font/${extname(file).slice(1).toLowerCase()};base64,${readFileSync(file).toString("base64")}${quote})`
  })
}
