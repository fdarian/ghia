/**
 * The CSS an app imports (`import "./app.css"`), as stylesheets every window applies.
 *
 * Imported CSS is app-wide, like each Electron window loading the page's CSS, so a sheet is one
 * `<style>` in the `<head>` of every mounted window's document. A head `<style>` keeps the web
 * cascade: it comes before the `<style>`s the app renders in its body and before adopted sheets.
 */

/** The part of a window's document this module writes to: what `document.createElement` and `document.head` give. */
export type StyleDocument = Pick<Document, "createElement" | "head">

type ImportedStyles = {
  /** Sheet text by id, in the order sheets were first registered: `Map` keeps an id's place when its text is set again. */
  readonly sheets: Map<string, string>
  /** Each mounted document's `<style>` per sheet id. A document leaves when its root unmounts or its window goes. */
  readonly mounted: Map<StyleDocument, Map<string, HTMLStyleElement>>
}

/**
 * Kept on `globalThis`, like the element sources: under `bun --hot` this module is evaluated again
 * while the `<style>`s of the first evaluation are still in the heads.
 */
const IMPORTED_STYLES_KEY = Symbol.for("@ghia/native/imported-styles")
const state: ImportedStyles = (() => {
  const existing = Reflect.get(globalThis, IMPORTED_STYLES_KEY) as ImportedStyles | undefined
  if (existing) return existing
  const created: ImportedStyles = { sheets: new Map(), mounted: new Map() }
  Reflect.set(globalThis, IMPORTED_STYLES_KEY, created)
  return created
})()

function appendSheet(document: StyleDocument, elements: Map<string, HTMLStyleElement>, id: string, css: string): void {
  const head = document.head
  if (head === null) throw new Error("A mounted document has no <head> to hold imported styles")
  const element = document.createElement("style")
  element.textContent = css
  head.appendChild(element)
  elements.set(id, element)
}

/** Adds the sheet `id`, or replaces its text in place: a new id goes last, an existing one keeps its place in the cascade. */
export function updateStyle(id: string, css: string): void {
  state.sheets.set(id, css)
  for (const [document, elements] of state.mounted) {
    const element = elements.get(id)
    if (element === undefined) appendSheet(document, elements, id, css)
    else element.textContent = css
  }
}

export function removeStyle(id: string): void {
  state.sheets.delete(id)
  for (const elements of state.mounted.values()) {
    elements.get(id)?.remove()
    elements.delete(id)
  }
}

/** Removes every sheet, as a full reload does before the entry runs again. */
export function clearImportedStyles(): void {
  for (const id of [...state.sheets.keys()]) removeStyle(id)
}

/** @internal A window's root mounted: its document gets every registered sheet, in order, and every later change. */
export function mountImportedStyles(document: StyleDocument): void {
  const elements = new Map<string, HTMLStyleElement>()
  for (const [id, css] of state.sheets) appendSheet(document, elements, id, css)
  state.mounted.set(document, elements)
}

/** @internal The document's root unmounted or its window is gone: its `<style>`s go with the root, so nothing keeps them up to date. */
export function unmountImportedStyles(document: StyleDocument): void {
  state.mounted.delete(document)
}

/** @internal The registered sheets in cascade order. */
export function importedStyleSnapshot(): Array<{ id: string; css: string }> {
  return [...state.sheets].map((entry) => ({ id: entry[0], css: entry[1] }))
}
