import { importedStyles } from "@ghia/native/testing"

console.log(`HTML_ORDER ${JSON.stringify([...(globalThis as { __order?: string[] }).__order ?? [], "entry"])}`)
console.log(`HTML_STYLES ${JSON.stringify(importedStyles())}`)
