import { For } from 'solid-js'

// The perf gate's second fixture: the idioms an app author writes for a hover, one section each, in a column that does not
// scroll. Every row is a fixed-size box and a coloured swatch, with no text, so the paint counts do not depend on what CoreText
// returns. The styles are a stylesheet, as Tailwind emits them (class rules, `:hover` inside `@media (hover: hover)`, the
// default transition list and its duration read from custom properties); editing it moves the counts in expected-counts.json.

export const SECTION_NAMES = [
  'baseline',
  'positioned-child',
  'positioned-child-static-row',
  'transition-default',
  'transition-all',
  'listener',
  'table-row',
  'row-transition-child',
  'transition-colors-var',
  'scroller-transition',
  'state-variants',
] as const
export type SectionName = (typeof SECTION_NAMES)[number]

export const ROWS_PER_SECTION = 12
export const ROW_HEIGHT = 24
export const SECTION_TOP = 20
export const SECTION_LEFT = 10
export const SECTION_PITCH = 180
/** The window holds this many sections side by side; the next ones start a band below. */
const SECTIONS_PER_BAND = 7
const BAND_PITCH = 320
const SECTION_WIDTH = 176
/** The `div` scroller of `scroller-transition` shows this many of the section's rows, so the pointer's crossings (rows 0 to 9) stay inside it while the 12 rows overflow it. */
const SCROLLER_VISIBLE_ROWS = 10

/** Tailwind v4's `transition-colors` utility: the colour list (v4 names the gradient's custom properties too), the timing function and duration as `var()`s. */
const TAILWIND_TRANSITION_COLORS_PROPERTY =
  'color, background-color, border-color, outline-color, text-decoration-color, fill, stroke, --tw-gradient-from, --tw-gradient-via, --tw-gradient-to'

/** Tailwind v4's `transition` utility: the literal list, and the timing function and duration from variables. */
const TAILWIND_TRANSITION_PROPERTY =
  'color, background-color, border-color, outline-color, text-decoration-color, fill, stroke, --tw-gradient-from, --tw-gradient-via, --tw-gradient-to, opacity, box-shadow, transform, translate, scale, rotate, filter, -webkit-backdrop-filter, backdrop-filter, display, content-visibility, overlay, pointer-events'

const SHEET = `
  :root { --default-transition-duration: 150ms; --default-transition-timing-function: cubic-bezier(0.4, 0, 0.2, 1); --color-gray-100: #E4E4E7 }
  .section { position: absolute; width: ${SECTION_WIDTH}px }
  .row { height: ${ROW_HEIGHT}px; background-color: #FFFFFF }
  .swatch { margin-left: 100px; width: 16px; height: 16px; border-radius: 8px; background-color: #2563EB }
  .relative { position: relative }
  .transition { transition-property: ${TAILWIND_TRANSITION_PROPERTY}; transition-timing-function: var(--tw-ease, var(--default-transition-timing-function)); transition-duration: var(--tw-duration, var(--default-transition-duration)) }
  .transition-colors { transition-property: ${TAILWIND_TRANSITION_COLORS_PROPERTY}; transition-timing-function: var(--tw-ease, var(--default-transition-timing-function)); transition-duration: var(--tw-duration, var(--default-transition-duration)) }
  .transition-all { transition-property: all; transition-duration: 150ms; transition-timing-function: linear }
  table { border-collapse: collapse }
  td { box-sizing: border-box; width: 40px; height: ${ROW_HEIGHT}px; padding: 0; border: 1px solid #E4E4E7 }
  .hover-bg { background-color: #FFFFFF }
  .ghost { height: ${ROW_HEIGHT}px }
  .btn { display: block; margin-left: 100px; width: 40px; height: 16px; padding: 0; border: 0; border-radius: 4px; background-color: #2563EB }
  .btn:active { background-color: #1D4ED8 }
  .btn:disabled { opacity: 0.5 }
  .btn-outline:focus-visible { outline: 2px solid #93C5FD; outline-offset: 2px }
  .btn-ring:focus-visible { --tw-ring-shadow: 0 0 0 calc(2px + var(--tw-ring-offset-width, 0px)) var(--tw-ring-color, #93C5FD); box-shadow: var(--tw-ring-offset-shadow, 0 0 #0000), var(--tw-ring-shadow), var(--tw-shadow, 0 0 #0000) }
  .scroller { height: ${SCROLLER_VISIBLE_ROWS * ROW_HEIGHT}px; overflow: auto }
  @media (hover: hover) {
    .hover-bg:hover { background-color: #E4E4E7 }
    .hover-bg-gray-100:hover { background-color: var(--color-gray-100) }
  }
`

function swatchClass(section: SectionName): string {
  switch (section) {
    case 'positioned-child':
    case 'positioned-child-static-row':
      return 'swatch relative'
    case 'row-transition-child':
      return 'swatch transition'
    default:
      return 'swatch'
  }
}

function rowClass(section: SectionName): string {
  switch (section) {
    case 'positioned-child':
      return 'row hover-bg relative'
    case 'transition-default':
      return 'row hover-bg transition'
    case 'transition-all':
      return 'row hover-bg transition-all'
    case 'scroller-transition':
      return 'row hover-bg transition-colors'
    case 'transition-colors-var':
      // The ghost button: no background at rest, a `var()` colour on hover, `transition-colors`.
      return 'ghost hover-bg-gray-100 transition-colors'
    default:
      return 'row hover-bg'
  }
}

/** `state-variants`: the row that holds a button with Tailwind v4's `focus-visible:ring-2` (a `box-shadow` built from `var()`s), and the one whose button is disabled. */
const RING_BUTTON_ROW = 5
const DISABLED_BUTTON_ROW = 7

function Rows(props: { section: SectionName }) {
  const rows = Array.from({ length: ROWS_PER_SECTION }, (_, index) => index)
  if (props.section === 'state-variants') {
    return (
      <For each={rows}>
        {(index) => (
          <div class="row hover-bg">
            <button class={index === RING_BUTTON_ROW ? 'btn btn-ring' : 'btn btn-outline'} disabled={index === DISABLED_BUTTON_ROW} />
          </div>
        )}
      </For>
    )
  }
  return (
    <For each={rows}>
      {() => (
        <div class={rowClass(props.section)} onMouseEnter={props.section === 'listener' ? () => {} : undefined}>
          <div class={swatchClass(props.section)} />
        </div>
      )}
    </For>
  )
}

function Table() {
  const rows = Array.from({ length: ROWS_PER_SECTION }, (_, index) => index)
  return (
    <table>
      <tbody>
        <For each={rows}>
          {() => (
            <tr class="hover-bg">
              <td />
              <td />
              <td />
              <td />
            </tr>
          )}
        </For>
      </tbody>
    </table>
  )
}

/** The window's x of the left edge of a section's column. */
export function sectionLeft(section: SectionName): number {
  return SECTION_LEFT + (SECTION_NAMES.indexOf(section) % SECTIONS_PER_BAND) * SECTION_PITCH
}

/** The window's y of the top edge of a section's column. */
export function sectionTop(section: SectionName): number {
  return SECTION_TOP + Math.floor(SECTION_NAMES.indexOf(section) / SECTIONS_PER_BAND) * BAND_PITCH
}

export function HoverIdioms() {
  return (
    <div style={{ position: 'relative', width: '100%', height: '100%', backgroundColor: '#FFFFFF' }}>
      <style>{SHEET}</style>
      <For each={SECTION_NAMES}>
        {(section) => (
          <div class="section" style={{ left: `${sectionLeft(section)}px`, top: `${sectionTop(section)}px` }}>
            {section === 'table-row' ? (
              <Table />
            ) : section === 'scroller-transition' ? (
              <div class="scroller">
                <Rows section={section} />
              </div>
            ) : (
              <Rows section={section} />
            )}
          </div>
        )}
      </For>
    </div>
  )
}
