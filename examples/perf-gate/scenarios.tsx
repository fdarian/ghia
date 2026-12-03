import { fileURLToPath } from 'node:url'
import type { JSX } from 'solid-js'
import { createTestRoot } from '@ghia/solid/testing'
import { decodeWireBatchForTest, type TestRenderer } from '@ghia/native/testing'
import { App, type Message } from './app'
import { App as DivListApp } from '../solid/tanstack-virtual/App'
import { makeMessages as makeDivListMessages } from '../solid/tanstack-virtual/messages'
import {
  HoverIdioms,
  ROW_HEIGHT as IDIOM_ROW_HEIGHT,
  sectionLeft,
  sectionTop,
  type SectionName,
} from './hover-idioms'
import { App as PageApp, type FeedFlag, type PageHandle } from '../solid/plain-scroll/App'

const FRAME_MS = 1000 / 120
const MESSAGE_COUNT = 200
const STEPS = 20
const FONT_FILE = fileURLToPath(
  new URL('../../packages/react/src/__tests__/fixtures/inter-text-subset.ttf', import.meta.url),
)
const FONT_FAMILY = 'Inter'
const LIST_X = 430
const ROW_HEIGHT = 72
const FIRST_ROW_Y = 90
/** The warm-up of every scenario that moves the selection presses ArrowDown this often before the span. */
const WARMUP_PRESSES = 2
const VISIBLE_ROWS = 10
const IDLE_MS = 1500
const DIV_LIST_MESSAGES = 2000
/** The overscan of ghia-bench's stack app (examples/solid/mailbox-stack): rows are mounted 720 px past the viewport. */
const DIV_LIST_OVERSCAN = 10
const DIV_LIST_WHEEL_X = 200
const DIV_LIST_WHEEL_Y = 442
const DIV_LIST_WHEEL_DELTA = 30
/** 100 ticks of 30 px down is 3000 px: more than the 2156 px a row travels from entering below the overscan to leaving above it, so the rows that are mounted at the start leave past the region of their recordings. */
const DIV_LIST_TICKS_DOWN = 100
const DIV_LIST_TICKS_UP = 40

const FIRST_NAMES = ['Ada', 'Grace', 'Alan', 'Linus', 'Margaret', 'Dennis', 'Barbara', 'Ken']
const LAST_NAMES = ['Lovelace', 'Hopper', 'Turing', 'Torvalds', 'Hamilton', 'Ritchie', 'Liskov', 'Thompson']
const TOPICS = ['report', 'invoice', 'meeting', 'launch', 'budget', 'travel', 'review', 'roadmap']
const VERBS = ['Update', 'Question', 'Draft', 'Reminder', 'Summary', 'Follow up', 'Notes', 'Schedule']
const SENTENCES = [
  'Thanks for the quick turnaround on this.',
  'Could you take a look before Thursday?',
  'I attached the latest numbers for reference.',
  'Let me know if the timing works for everyone.',
  'We should decide who owns the next step.',
]

/** A fixed message list, so the counts depend on the engine and not on data. */
function makeMessages(): Message[] {
  let seed = 12345
  const next = (bound: number) => {
    seed = (seed * 1103515245 + 12345) % 2147483648
    return Math.floor(seed / 65536) % bound
  }
  return Array.from({ length: MESSAGE_COUNT }, (_, id) => {
    const first = FIRST_NAMES[next(FIRST_NAMES.length)]
    const last = LAST_NAMES[next(LAST_NAMES.length)]
    const topic = TOPICS[next(TOPICS.length)]
    return {
      id,
      fromName: `${first} ${last}`,
      fromEmail: `${first}.${last}@example.com`.toLowerCase(),
      subject: `${VERBS[next(VERBS.length)]}: ${topic} ${id}`,
      snippet: `${SENTENCES[next(SENTENCES.length)]} ${SENTENCES[next(SENTENCES.length)]}`,
      body: [SENTENCES[next(SENTENCES.length)], SENTENCES[next(SENTENCES.length)], SENTENCES[next(SENTENCES.length)]],
      time: `${1 + next(12)}:${String(next(60)).padStart(2, '0')} PM`,
      dateLong: `November ${1 + next(28)}, 2026 at ${1 + next(12)}:00 PM`,
      unread: next(3) === 0,
      labels: [],
    }
  })
}

type BatchCounts = { calls: number; ops: number; bytes: number }

type Styling = 'inline' | 'sheet' | 'transition'

/**
 * The app a scenario opens: the mailbox, styled as `styling` says, the hover idioms of `hover-idioms.tsx`, or `div-list`
 * (examples/solid/tanstack-virtual, a @tanstack/solid-virtual list in an `overflow-y: auto` div).
 */
type Fixture = { name: 'mailbox'; styling: Styling } | { name: 'hover-idioms' } | { name: 'div-list' }

function mailbox(styling: Styling): Fixture {
  return { name: 'mailbox', styling }
}

type Session = {
  renderer: TestRenderer
  messages: Message[]
  batches: BatchCounts
  mount(): void
  /** What the fixture needs to be in the state its scenarios start from once it has settled: the mailbox focuses its search input. */
  ready(): void
  /** Mounts another app in the window instead of the mailbox. */
  mountPage(page: () => JSX.Element): void
  frame(): void
  dispose(): void
}

function openWindow(fixture: Fixture): Session {
  const root = createTestRoot({ width: 1280, height: 800, scaleFactor: 1, appearance: 'light', fonts: [FONT_FILE] })
  const renderer = root.renderer
  // The accessibility tree holds every list scroll off the scroll-patch fast path, as it does in the profilers.
  renderer.setA11yActive(false)
  const batches: BatchCounts = { calls: 0, ops: 0, bytes: 0 }
  const applyBatch = renderer.applyBatch
  // `readonly` is a type-level promise only; the root calls `renderer.applyBatch` on every flush, so this sees each batch.
  ;(renderer as { applyBatch: typeof applyBatch }).applyBatch = (bytes) => {
    batches.calls++
    batches.ops += decodeWireBatchForTest(bytes).length
    batches.bytes += bytes.length
    return applyBatch(bytes)
  }
  renderer.clockPause()
  renderer.setInlineDraws(false)
  const messages = fixture.name === 'div-list' ? makeDivListMessages(DIV_LIST_MESSAGES) : makeMessages()
  const frame = () => {
    renderer.clockAdvance(FRAME_MS)
    renderer.dispatchNativeEvents()
    renderer.drawFrame()
  }
  return {
    renderer,
    messages,
    batches,
    frame,
    mount() {
      root.render(() => (
        <div style={{ width: '100%', height: '100%', fontFamily: FONT_FAMILY }}>
          {fixture.name === 'mailbox' ? (
            <App messages={messages} styling={fixture.styling} />
          ) : fixture.name === 'div-list' ? (
            <DivListApp messages={messages} overscan={DIV_LIST_OVERSCAN} />
          ) : (
            <HoverIdioms />
          )}
        </div>
      ))
    },
    ready() {
      if (fixture.name === 'hover-idioms') return
      const input = renderer.findByType('input')[0]
      if (!input) throw new Error('the mailbox has no search input')
      if (renderer.getFocusedElementId() !== input.id) {
        renderer.focusElement(input.id)
        frame()
        frame()
      }
      if (renderer.getFocusedElementId() !== input.id) throw new Error('the search input is not focused')
    },
    mountPage: (page) => root.render(page),
    dispose: () => root.unmount(),
  }
}

/** What the app does once it is up, until nothing paints: the focus ring, scrollbar fades, the first caret blink. */
function settle(session: Session) {
  session.mount()
  for (let i = 0; i < 5; i++) session.frame()
  // The motion clock is paused and `clockAdvance` moves only that one; `advanceTime` moves GPUI's own, which is what fires
  // the timers an app starts at mount.
  session.renderer.clockAdvance(3000)
  session.renderer.advanceTime(3000)
  for (let i = 0; i < 5; i++) session.frame()
  session.ready()
}

/** A frame after each input, the way the display link follows an event. */
function press(session: Session, keystrokes: string) {
  session.renderer.simulateKeystrokes(keystrokes)
  session.frame()
}

export type Scenario = {
  name: string
  fixture: Fixture
  /** Opens the session and warms it up. `run` is the measured span; `verify` runs after it, outside the span, and throws if the app did not do what the scenario is for. */
  prepare(session: Session): { run(): void; verify(): void }
}

function listOf(session: Session) {
  const list = session.renderer.findByType('virtual-list')[0]
  if (!list) throw new Error('the mailbox has no virtual list')
  return list
}

function listScrollTop(session: Session): number {
  const metrics = session.renderer.getScrollMetrics(listOf(session).id)
  if (!metrics) throw new Error('the virtual list has no scroll metrics')
  return metrics[1]
}

/** How many elements show exactly this text. */
function textCount(session: Session, text: string): number {
  return session.renderer.getAllText().filter((candidate) => candidate === text).length
}

function expectTextCount(session: Session, text: string, count: number, what: string) {
  const actual = textCount(session, text)
  if (actual !== count) throw new Error(`${what}: "${text}" is shown ${actual} times, expected ${count}`)
}

/** The list row under the window point: the ancestor of the topmost element there that is a child of the virtual list. */
function rowBackground(session: Session, y: number): string {
  const renderer = session.renderer
  const listId = listOf(session).id
  for (const id of renderer.getElementsAt(LIST_X, y)) {
    let element = renderer.getElement(id)
    while (element && element.parentId !== listId) element = element.parentId === null ? undefined : renderer.getElement(element.parentId)
    if (!element) continue
    const style = renderer.getComputedStyle(element.id, null)
    if (!style) throw new Error('the row has no computed style')
    for (let i = 0; i < style.length; i += 2) {
      if (style[i] === 'background-color') return style[i + 1]
    }
    throw new Error('the row has no computed background-color')
  }
  throw new Error(`no list row at y = ${y}`)
}

/** The row the pointer enters in step `step`: down the visible rows and back up, every move into a row of its own. */
function hoverRow(step: number): number {
  const phase = step % (2 * (VISIBLE_ROWS - 1))
  return phase < VISIBLE_ROWS ? phase : 2 * (VISIBLE_ROWS - 1) - phase
}

function navigate(name: string, styling: Styling): Scenario {
  return {
    name,
    fixture: mailbox(styling),
    prepare(session) {
      settle(session)
      for (let i = 0; i < WARMUP_PRESSES; i++) press(session, 'ArrowDown')
      const subject = (index: number) => session.messages[index].subject
      // The subject is in the detail pane and in its row.
      expectTextCount(session, subject(WARMUP_PRESSES), 2, 'before navigating')
      return {
        run() {
          for (let i = 0; i < STEPS; i++) press(session, 'ArrowDown')
        },
        verify() {
          expectTextCount(session, subject(WARMUP_PRESSES + STEPS), 2, 'after navigating')
          expectTextCount(session, subject(WARMUP_PRESSES), 1, 'after navigating')
        },
      }
    },
  }
}

const mount: Scenario = {
  name: 'mount',
  fixture: mailbox('inline'),
  prepare: (session) => ({
    run() {
      session.mount()
      for (let i = 0; i < 3; i++) session.frame()
    },
    verify() {
      expectTextCount(session, `${MESSAGE_COUNT} conversations`, 1, 'after mounting')
      expectTextCount(session, session.messages[1].subject, 1, 'after mounting')
    },
  }),
}

/** `mount` as the first window of a process, which `cold-mount.test.tsx` measures once with no warm-up. */
export const coldMount: Scenario = { ...mount, name: 'cold-mount' }

/** The pointer crossing the rows, as `hover`: with `transition` styling each crossing starts a transition of the row's background. */
function hover(name: string, styling: Styling): Scenario {
  return {
    name,
    fixture: mailbox(styling),
    prepare(session) {
      settle(session)
      session.renderer.dispatchMouseMove(LIST_X, FIRST_ROW_Y)
      for (let i = 0; i < 3; i++) session.frame()
      const lastY = FIRST_ROW_Y + hoverRow(STEPS) * ROW_HEIGHT
      const before = rowBackground(session, lastY)
      session.frame()
      return {
        run() {
          let previous = 0
          for (let i = 1; i <= STEPS; i++) {
            const row = hoverRow(i)
            session.renderer.dispatchMouseMove(LIST_X, FIRST_ROW_Y + row * ROW_HEIGHT, undefined, {
              x: 0,
              y: (row - previous) * ROW_HEIGHT,
            })
            previous = row
            session.frame()
          }
        },
        verify() {
          // The span ends in the frame that starts the row's transition, which is still at the colour it had.
          if (styling === 'transition') for (let i = 0; i < 6; i++) session.frame()
          const after = rowBackground(session, lastY)
          if (after === before) throw new Error(`the hovered row's background did not change from ${before}`)
        },
      }
    },
  }
}

const IDIOM_TRANSITION_FRAMES = 24

function idiomPoint(section: SectionName, row: number): { x: number; y: number } {
  return { x: sectionLeft(section) + 4, y: sectionTop(section) + row * IDIOM_ROW_HEIGHT + IDIOM_ROW_HEIGHT / 2 }
}

/** The background colour of the row (`div`, or the `tr` of a table) under the window point. */
function idiomRowBackground(session: Session, x: number, y: number): string {
  const renderer = session.renderer
  const hit = renderer.getElementsAt(x, y)[0]
  let element = hit === undefined ? undefined : renderer.getElement(hit)
  while (element && element.type !== 'div' && element.type !== 'tr') {
    element = element.parentId === null ? undefined : renderer.getElement(element.parentId)
  }
  if (!element) throw new Error(`no row at (${x}, ${y})`)
  const style = renderer.getComputedStyle(element.id, null)
  if (!style) throw new Error('the row has no computed style')
  for (let i = 0; i < style.length; i += 2) {
    if (style[i] === 'background-color') return style[i + 1]
  }
  throw new Error('the row has no computed background-color')
}

/** The patch counters as numbers: the patched frames, and how many frames were built whole for each reason (`unpatchable`). */
function patchOutcome(session: Session): { patchedFrames: number; unpatchable: Record<string, number> } {
  const counters = session.renderer.getPatchCounters()
  return { patchedFrames: counters.patchedFrames, unpatchable: JSON.parse(counters.unpatchable) }
}

function sortedEntries(counts: Record<string, number>): [string, number][] {
  return Object.entries(counts).sort(([left], [right]) => left.localeCompare(right))
}

/** What the crossings of a section are drawn as, by `patch.patchedFrames` and `patch.unpatchable` over the span: `'patched'` is
 *  every crossing a patched frame at least and none declined; an object is exactly that many patched frames and exactly those
 *  frames built whole for each reason (every reason that moved is in it), so a recording that accepts the counts of a section
 *  that patches more or less than it should cannot pass. */
type Crossings = 'patched' | { patched: number; whole: Record<string, number> }

/** `hover` over the rows of one section of `hover-idioms.tsx`; `transitions` says the section's rows transition their colour.
 *  `crossings` says how the span is drawn: every hover-idiom scenario names it, so a regression to whole frames fails here instead of being
 *  re-recorded (a `patch.unpatchable` reason names the frames that were built whole). */
function idiomHover(name: string, section: SectionName, transitions: boolean, crossings: Crossings): Scenario {
  return {
    name,
    fixture: { name: 'hover-idioms' },
    prepare(session) {
      settle(session)
      const at = (row: number) => idiomPoint(section, row)
      const first = at(0)
      session.renderer.dispatchMouseMove(first.x, first.y)
      for (let i = 0; i < 3; i++) session.frame()
      const last = at(hoverRow(STEPS))
      const before = idiomRowBackground(session, last.x, last.y)
      session.frame()
      const outcomeBefore = patchOutcome(session)
      return {
        run() {
          let previous = 0
          for (let i = 1; i <= STEPS; i++) {
            const row = hoverRow(i)
            const point = at(row)
            session.renderer.dispatchMouseMove(point.x, point.y, undefined, { x: 0, y: (row - previous) * IDIOM_ROW_HEIGHT })
            previous = row
            session.frame()
          }
        },
        verify() {
          const outcome = patchOutcome(session)
          const patched = outcome.patchedFrames - outcomeBefore.patchedFrames
          const whole: Record<string, number> = {}
          for (const [reason, count] of Object.entries(outcome.unpatchable)) {
            const moved = count - (outcomeBefore.unpatchable[reason] ?? 0)
            if (moved !== 0) whole[reason] = moved
          }
          if (crossings === 'patched') {
            if (patched < STEPS) throw new Error(`${name}: ${patched} frames of the span were patched, expected at least ${STEPS}`)
            if (Object.keys(whole).length > 0) throw new Error(`${name}: frames were built whole: ${JSON.stringify(whole)}`)
          } else if (patched !== crossings.patched || JSON.stringify(sortedEntries(whole)) !== JSON.stringify(sortedEntries(crossings.whole))) {
            throw new Error(
              `${name}: ${patched} frames of the span were patched and ${JSON.stringify(whole)} built whole, expected ${crossings.patched} and ${JSON.stringify(crossings.whole)}`,
            )
          }
          // Outside the span: the runs that the crossings started finish.
          if (transitions) for (let i = 0; i < IDIOM_TRANSITION_FRAMES; i++) session.frame()
          const hovered = idiomRowBackground(session, last.x, last.y)
          if (hovered === before) throw new Error(`the hovered row's background did not change from ${before}`)
          const left = at(hoverRow(STEPS - 1))
          const behind = idiomRowBackground(session, left.x, left.y)
          if (behind !== before) throw new Error(`the row the pointer left is ${behind}, expected ${before}`)
        },
      }
    },
  }
}

const PAGE_TICKS = 120
const PAGE_WHEEL_DELTA = 60
const PAGE_WHEEL_AT = { x: 400, y: 300 }

/**
 * An ordinary `overflow: auto` page of examples/solid/plain-scroll wheeled down PAGE_TICKS ticks and back, a frame after each:
 * 7200 px each way, four of the 1800 px overscans of its retained cards. The fixture is the profile's own App, so the counts
 * and the profile describe one page. `document`: the page is the window's (its content a child of `<body>`, scrolled through `<html>`).
 */
function plainPage(name: string, page: 'feed' | 'chat', feedFlags: FeedFlag[], chatMessages: number, document = false): Scenario {
  return {
    name,
    fixture: mailbox('inline'),
    prepare(session) {
      const renderer = session.renderer
      let handle: (() => PageHandle) | undefined
      session.mountPage(() => (
        <PageApp page={page} feedFlags={new Set(feedFlags)} chatMessages={chatMessages} fontFamily={FONT_FAMILY} document={document} onReady={(ready) => (handle = ready)} />
      ))
      for (let i = 0; i < 5; i++) session.frame()
      renderer.clockAdvance(3000)
      renderer.advanceTime(3000)
      for (let i = 0; i < 5; i++) session.frame()
      if (!handle) throw new Error('the page did not call onReady')
      const scroller = document ? renderer.findByType('html')[0] : renderer.findByTestId('scroller')
      if (!scroller) throw new Error('the page has no scroller')
      const metrics = () => {
        const read = renderer.getScrollMetrics(scroller.id)
        if (!read) throw new Error('the scroller has no scroll metrics')
        return read
      }
      const wheel = (delta: number) => {
        renderer.dispatchScrollWheel(PAGE_WHEEL_AT.x, PAGE_WHEEL_AT.y, 0, delta, undefined, 'moved')
        session.frame()
      }
      renderer.dispatchMouseMove(PAGE_WHEEL_AT.x, PAGE_WHEEL_AT.y)
      for (let i = 0; i < 3; i++) session.frame()
      const startTop = metrics()[1]
      const reach = metrics()[3] - metrics()[5]
      if (reach < PAGE_TICKS * PAGE_WHEEL_DELTA) throw new Error(`${name}: the page scrolls ${reach} px, the span wheels ${PAGE_TICKS * PAGE_WHEEL_DELTA}`)
      const patchedBefore = renderer.getPatchCounters().scrollPatch.patched
      return {
        run() {
          for (let i = 0; i < PAGE_TICKS; i++) wheel(PAGE_WHEEL_DELTA)
          for (let i = 0; i < PAGE_TICKS; i++) wheel(-PAGE_WHEEL_DELTA)
        },
        verify() {
          if (metrics()[1] !== startTop) throw new Error(`${name}: the page ended at ${metrics()[1]}, not where it started (${startTop})`)
          // A page that only ever drew whole frames would end where it began too; how many ticks translate is what the counts pin.
          if (renderer.getPatchCounters().scrollPatch.patched <= patchedBefore) throw new Error(`${name}: the wheel was not carried by the scroll patch`)
        },
      }
    },
  }
}

export const scenarios: Scenario[] = [
  mount,
  {
    name: 'mount-css',
    fixture: mailbox('sheet'),
    prepare: (session) => ({
      run() {
        session.mount()
        for (let i = 0; i < 3; i++) session.frame()
      },
      verify() {
        expectTextCount(session, `${MESSAGE_COUNT} conversations`, 1, 'after mounting')
        expectTextCount(session, session.messages[1].subject, 1, 'after mounting')
      },
    }),
  },
  navigate('navigate', 'inline'),
  navigate('navigate-css', 'sheet'),
  {
    name: 'type',
    fixture: mailbox('inline'),
    prepare(session) {
      settle(session)
      press(session, 'r')
      press(session, 'Backspace')
      const query = 'report'
      const matches = session.messages.filter((message) =>
        `${message.fromName} ${message.subject} ${message.snippet}`.toLowerCase().includes(query),
      ).length
      if (matches === 0 || matches === MESSAGE_COUNT) throw new Error(`"${query}" matches ${matches} of ${MESSAGE_COUNT} messages, so typing it proves nothing`)
      expectTextCount(session, `${MESSAGE_COUNT} conversations`, 1, 'before typing')
      return {
        run() {
          for (const key of query) press(session, key)
        },
        verify() {
          expectTextCount(session, `${matches} conversations`, 1, 'after typing')
          expectTextCount(session, `${MESSAGE_COUNT} conversations`, 0, 'after typing')
        },
      }
    },
  },
  {
    name: 'scroll',
    fixture: mailbox('inline'),
    prepare(session) {
      settle(session)
      session.renderer.dispatchMouseMove(LIST_X, 442)
      session.frame()
      const wheel = () => {
        session.renderer.dispatchScrollWheel(LIST_X, 442, 0, 120, undefined, 'moved')
        session.frame()
      }
      for (let i = 0; i < 3; i++) wheel()
      // Reading the scroll offset can flush and lay out, so the reads sit outside the span and a frame follows them.
      const top = listScrollTop(session)
      // Message 1 is a row of the first window and nowhere else; it is unmounted once the window start moves.
      const probe = session.messages[1].subject
      expectTextCount(session, probe, 1, 'before scrolling')
      session.frame()
      return {
        run() {
          for (let i = 0; i < STEPS; i++) wheel()
        },
        verify() {
          if (listScrollTop(session) <= top) throw new Error('the list did not scroll')
          expectTextCount(session, probe, 0, 'after scrolling, the window start did not move')
        },
      }
    },
  },
  {
    name: 'scroll-div',
    fixture: { name: 'div-list' },
    prepare(session) {
      settle(session)
      const list = session.renderer.findByTestId('list')
      if (!list) throw new Error('the div list has no scroller')
      const wheel = (dy: number) => {
        session.renderer.dispatchScrollWheel(DIV_LIST_WHEEL_X, DIV_LIST_WHEEL_Y, 0, dy, undefined, 'moved')
        session.frame()
      }
      session.renderer.dispatchMouseMove(DIV_LIST_WHEEL_X, DIV_LIST_WHEEL_Y)
      session.frame()
      for (let i = 0; i < 3; i++) wheel(DIV_LIST_WHEEL_DELTA)
      // Reading the scroll offset can flush and lay out, so the reads sit outside the span and a frame follows them.
      const offset = (): number => {
        const scrolled = session.renderer.getScrollOffset(list.id)
        if (!scrolled) throw new Error('the div list has no scroll offset')
        return scrolled[1]
      }
      const top = offset()
      // The subject of message 0 is shown by the first row alone, which leaves the window once the list is a screen down.
      const first = session.messages[0].subject
      expectTextCount(session, first, 1, 'before scrolling')
      session.frame()
      return {
        // Down far enough that every row mounted at the start leaves past the region of its recording (a Region miss of a root that is clipped away), most ticks a pure move and one in 2.4 a row entering and one leaving; then back up.
        run() {
          for (let i = 0; i < DIV_LIST_TICKS_DOWN; i++) wheel(DIV_LIST_WHEEL_DELTA)
          for (let i = 0; i < DIV_LIST_TICKS_UP; i++) wheel(-DIV_LIST_WHEEL_DELTA)
        },
        verify() {
          const moved = (DIV_LIST_TICKS_DOWN - DIV_LIST_TICKS_UP) * DIV_LIST_WHEEL_DELTA
          if (offset() !== top + moved) throw new Error(`the div list is at ${offset()}, expected ${top + moved}`)
          expectTextCount(session, first, 0, 'after scrolling, the first row was not unmounted')
          const visible = session.messages[Math.floor((top + moved) / ROW_HEIGHT) + 2].subject
          expectTextCount(session, visible, 1, 'after scrolling, the row at the top of the list is not mounted')
        },
      }
    },
  },
  hover('hover', 'inline'),
  hover('hover-transition', 'transition'),
  idiomHover('hover-idiom-baseline', 'baseline', false, 'patched'),
  idiomHover('hover-positioned-child', 'positioned-child', false, { patched: STEPS - 1, whole: { Hover: 1 } }),
  idiomHover('hover-positioned-child-static-row', 'positioned-child-static-row', false, { patched: 0, whole: { Hover: STEPS } }),
  idiomHover('hover-transition-default', 'transition-default', true, 'patched'),
  idiomHover('hover-transition-all', 'transition-all', true, 'patched'),
  idiomHover('hover-listener', 'listener', false, 'patched'),
  // A table with collapsed borders (Tailwind's preflight): its rows are patch roots, as in a separate table.
  idiomHover('hover-table-row', 'table-row', false, 'patched'),
  idiomHover('hover-row-transition-child', 'row-transition-child', false, 'patched'),
  idiomHover('hover-transition-colors-var', 'transition-colors-var', true, 'patched'),
  // The rows of a `div` scroller run a colour transition: a crossing is a patched frame, and so is each tick of the run it starts.
  idiomHover('hover-scroller-transition', 'scroller-transition', true, 'patched'),
  // The rows hold design-system buttons (`:focus-visible`, `:active`, `:disabled` blocks), and a row is a patch root while its button is enabled. Whole: the first
  // crossing (the section lifts the disabled row out, so no root holds the rows it restyles, as for `hover-positioned-child`) and the four that enter or leave the
  // row of the disabled button (steps 7, 8, 11 and 12: that button's opacity lifts out of its row).
  idiomHover('hover-state-variants', 'state-variants', false, { patched: STEPS - 5, whole: { Hover: 5 } }),
  plainPage('scroll-feed', 'feed', ['divider', 'wrapper'], 0),
  plainPage('scroll-chat', 'chat', [], 200),
  // A sticky header every 10 cards: each header is a root the translate builds where it is stuck, and the pinned decline reasons stay empty.
  plainPage('scroll-feed-sticky', 'feed', ['sticky'], 0),
  // The same pages as the document's: no scroller of their own, `<body>` holds them and `<html>` scrolls. A wheel tick is a translate as in a `div` scroller.
  plainPage('scroll-doc-feed', 'feed', [], 0, true),
  plainPage('scroll-doc-feed-sticky', 'feed', ['sticky'], 0, true),
  {
    name: 'idle',
    fixture: mailbox('inline'),
    prepare(session) {
      settle(session)
      return {
        // GPUI's clock advances too; the window blinks the focused input's caret on a layer, so the frames do no work.
        run() {
          for (let i = 0; i < STEPS; i++) {
            session.renderer.advanceTime(IDLE_MS / STEPS)
            session.frame()
          }
        },
        verify() {
          const input = session.renderer.findByType('input')[0]
          if (!input || session.renderer.getFocusedElementId() !== input.id) throw new Error('the search input lost focus while idle')
        },
      }
    },
  },
]

export type Counts = Record<string, number>

/** Every numeric field of the object, keyed `prefix.path`; the JSON and string fields are left out. */
function collectNumbers(prefix: string, value: unknown, into: Counts) {
  if (typeof value === 'number') into[prefix] = value
  else if (typeof value === 'object' && value !== null) {
    for (const entry of Object.entries(value)) collectNumbers(`${prefix}.${entry[0]}`, entry[1], into)
  }
}

/** Fields that are not a count the engine controls: ticks a session slept through depend on the wall clock of the host, and
 *  rasterized glyphs on the user's AppleFontSmoothing setting, which is in the glyph atlas key. `build.declaredMismatches` is
 *  not a count either: it is 0 or the gate fails (`expectNoDeclaredMismatches`). */
const EXCLUDED = new Set(['frameWork.dormantTicks', 'frameWork.rasterizedGlyphs', 'build.declaredMismatches'])

/** A counter that the renderer reports as a JSON object of reason -> count: why a tick was drawn whole, or a recording could not be replayed. */
function collectReasons(prefix: string, json: string, into: Counts) {
  const parsed: unknown = JSON.parse(json)
  if (typeof parsed !== 'object' || parsed === null) throw new Error(`${prefix} is not a JSON object: ${json}`)
  for (const entry of Object.entries(parsed)) {
    if (typeof entry[1] !== 'number') throw new Error(`${prefix}.${entry[0]} is not a number: ${json}`)
    into[`${prefix}.${entry[0]}`] = entry[1]
  }
}

/** The fields that `collectReasons` reads, as `prefix.reason`. A reason is in the object once it was counted, so one can be
 *  absent before a span and present after it. */
const REASON_PREFIXES = ['patch.declines', 'patch.unpatchable', 'retained.nonReusable', 'retained.nonRelocatable', 'retained.relocationMisses']

function isReason(field: string): boolean {
  return REASON_PREFIXES.some((prefix) => field.startsWith(`${prefix}.`))
}

function snapshot(session: Session): Counts {
  const renderer = session.renderer
  const counts: Counts = {}
  collectNumbers('build', renderer.getBuildCounters(), counts)
  collectNumbers('layout', renderer.getLayoutCounters(), counts)
  collectNumbers('frameWork', renderer.getFrameWorkCounters(), counts)
  const retained = renderer.getRetainedCounters()
  const patch = renderer.getPatchCounters()
  collectNumbers('retained', retained, counts)
  collectNumbers('patch', patch, counts)
  collectNumbers('applyBatch', session.batches, counts)
  collectReasons('patch.declines', patch.declines, counts)
  collectReasons('patch.unpatchable', patch.unpatchable, counts)
  collectReasons('retained.nonReusable', retained.nonReusable, counts)
  collectReasons('retained.nonRelocatable', retained.nonRelocatable, counts)
  collectReasons('retained.relocationMisses', retained.relocationMisses, counts)
  counts.paintedFrames = renderer.getPaintedFrameCount()
  counts.layoutPasses = renderer.getLayoutPassCount()
  counts.culledSubtrees = renderer.getCulledSubtreeCount()
  for (const name of EXCLUDED) delete counts[name]
  return counts
}

function difference(before: Counts, after: Counts): Counts {
  const delta: Counts = {}
  for (const name of Object.keys(after).sort()) {
    const change = after[name] - (name in before ? before[name] : reasonBaseline(name))
    if (!Number.isFinite(change)) throw new Error(`${name} went from ${before[name]} to ${after[name]}`)
    // Reasons that never happened are left out, so a scenario lists only the reasons it hit and a new one is a new field.
    if (isReason(name) && change === 0) continue
    delta[name] = change
  }
  for (const name of Object.keys(before)) {
    if (!(name in after)) throw new Error(`${name} was read before the span but not after it`)
  }
  return delta
}

function reasonBaseline(name: string): number {
  if (!isReason(name)) throw new Error(`${name} is measured after the span but was not read before it`)
  return 0
}

/** The build excluded no element for other reasons than the tree declares of it (`Exclusion::declared`), or the other way round. */
function expectNoDeclaredMismatches(session: Session, when: string) {
  const mismatches = session.renderer.getBuildCounters().declaredMismatches
  if (mismatches !== 0) throw new Error(`${mismatches} elements built ${when} were excluded for reasons that the tree does not declare of them (see "[retain]" on stderr)`)
}

/** The counts one scenario's measured span adds, from a session of its own. */
export function measure(scenario: Scenario): Counts {
  const session = openWindow(scenario.fixture)
  try {
    const step = scenario.prepare(session)
    expectNoDeclaredMismatches(session, 'while preparing')
    session.renderer.resetBuildCounters()
    const before = snapshot(session)
    step.run()
    const after = snapshot(session)
    step.verify()
    expectNoDeclaredMismatches(session, 'in the measured span')
    return difference(before, after)
  } finally {
    session.dispose()
  }
}
