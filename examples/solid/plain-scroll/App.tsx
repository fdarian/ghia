// Plain scrolling pages as a web page would write them: an `overflow: auto` div of a fixed height with its content in normal flow,
// Solid and inline style only, no Ghia element. The pages are what profile.tsx measures (feed, settings, chat).
import { For, createSignal } from "solid-js"
import type { HostElement } from "@ghia/solid"

export const WINDOW = { width: 800, height: 600 }

export type FeedFlag = "divider" | "wrapper" | "tall" | "code" | "sticky"
export const FEED_FLAGS: FeedFlag[] = ["divider", "wrapper", "tall", "code", "sticky"]

export type PageHandle = {
  /** The scrolling div (`<html>` for a document page): `scrollTop` and `scrollHeight` are read and written on it as a page's script does. */
  scroller: HostElement
  /** Chat only: appends text to the last message through its signal. */
  appendToLast: (text: string) => void
  /** Chat only: adds a message to the end of the list. */
  appendMessage: (text: string) => void
}

export type AppProps = {
  page: "feed" | "settings" | "chat"
  feedFlags: ReadonlySet<FeedFlag>
  chatMessages: number
  /** The scroller's font family; the default is the system's, a test that pins counts passes the font it loaded. */
  fontFamily?: string
  /** The page is the document's: its content is a child of `<body>` and the window scrolls it, with no scroller of its own. */
  document?: boolean
  /** Called while the App is built; the handle is read after the first render, once the scroller is mounted. */
  onReady: (handle: () => PageHandle) => void
}

/** A seeded generator, so a page is the same on every run. */
function mulberry32(seed: number) {
  let state = seed
  return () => {
    state = (state + 0x6d2b79f5) | 0
    let t = Math.imul(state ^ (state >>> 15), 1 | state)
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296
  }
}

const WORDS = "the quick brown fox jumps over a lazy dog while seven small birds sing under bright morning light and nobody asks why".split(" ")
function sentence(random: () => number, words: number) {
  const out: string[] = []
  for (let i = 0; i < words; i++) out.push(WORDS[Math.floor(random() * WORDS.length)] as string)
  const text = out.join(" ")
  return `${text.charAt(0).toUpperCase()}${text.slice(1)}.`
}

const BLOCK_COLORS = ["#F87171", "#FB923C", "#FBBF24", "#34D399", "#22D3EE", "#60A5FA", "#A78BFA", "#F472B6"]

const scrollerStyle = {
  width: WINDOW.width,
  height: WINDOW.height,
  overflow: "auto",
  backgroundColor: "#FFFFFF",
  fontFamily: "system-ui, sans-serif",
  color: "#18181B",
}

// ── Feed ────────────────────────────────────────────────────────

type CardSpec = { index: number; lines: string[]; blockHeight: number; tall: boolean; code: boolean }

const CARD_CHROME = 24 + 2 + 26 + 8 + 36
const TALL_HEIGHT = 1500

function makeCards(count: number, flags: ReadonlySet<FeedFlag>): CardSpec[] {
  const random = mulberry32(7)
  const cards: CardSpec[] = []
  for (let index = 0; index < count; index++) {
    const target = 120 + Math.floor(random() * 481)
    const lineCount = 2 + Math.floor(random() * 5)
    const lines = Array.from({ length: lineCount }, () => sentence(random, 6 + Math.floor(random() * 4)))
    const tall = flags.has("tall") && index % 10 === 5
    const code = flags.has("code") && index % 5 === 2
    const height = tall ? TALL_HEIGHT : target
    const codeHeight = code ? 3 * 16 + 24 : 0
    cards.push({ index, lines, tall, code, blockHeight: Math.max(8, height - CARD_CHROME - lineCount * 18 - codeHeight) })
  }
  return cards
}

const CODE_LINE = "const result = await fetchTheThingWithAVeryLongName({ identifier, anotherArgument, yetAnotherArgument, andOneMore }).then((value) => value.map((entry) => entry.field)) // a long trailing comment that overflows"

function Card(props: { card: CardSpec }) {
  const card = props.card
  return (
    <div
      style={{
        boxSizing: "border-box",
        padding: 12,
        marginBottom: 12,
        border: "1px solid #E4E4E7",
        borderRadius: 8,
        backgroundColor: card.tall ? "#F4F4F5" : undefined,
      }}
    >
      <h3 style={{ margin: 0, marginBottom: 4, fontSize: 16, lineHeight: "22px" }}>{`Card ${card.index}`}</h3>
      <For each={card.lines}>{(line) => <p style={{ margin: 0, fontSize: 13, lineHeight: "18px" }}>{line}</p>}</For>
      <div style={{ height: card.blockHeight, marginTop: 8, borderRadius: 6, backgroundColor: BLOCK_COLORS[card.index % BLOCK_COLORS.length] }} />
      {card.code ? (
        <pre style={{ margin: 0, marginTop: 8, padding: 4, overflowX: "auto", fontSize: 12, lineHeight: "16px", fontFamily: "monospace", backgroundColor: "#FAFAFA" }}>
          {`${CODE_LINE}\n${CODE_LINE}\n${CODE_LINE}`}
        </pre>
      ) : null}
      <button style={{ marginTop: 8, height: 28, paddingLeft: 12, paddingRight: 12, fontSize: 13 }}>Like</button>
    </div>
  )
}

function Feed(props: { flags: ReadonlySet<FeedFlag> }) {
  const cards = makeCards(150, props.flags)
  const sectionSize = 10
  const sections = Array.from({ length: Math.ceil(cards.length / sectionSize) }, (_, section) => cards.slice(section * sectionSize, (section + 1) * sectionSize))
  const renderCards = (list: CardSpec[]) => (
    <For each={list}>
      {(card) => (
        <>
          <Card card={card} />
          {props.flags.has("divider") ? <div style={{ height: 1, marginBottom: 12, backgroundColor: "#D4D4D8" }} /> : null}
        </>
      )}
    </For>
  )
  const body = props.flags.has("sticky") ? (
    <For each={sections}>
      {(list, section) => (
        <section>
          <div style={{ position: "sticky", top: 0, height: 32, display: "flex", alignItems: "center", paddingLeft: 12, fontWeight: 600, backgroundColor: "#FFFFFF", borderBottom: "1px solid #E4E4E7" }}>
            {`Section ${section()}`}
          </div>
          {renderCards(list)}
        </section>
      )}
    </For>
  ) : (
    renderCards(cards)
  )
  return props.flags.has("wrapper") ? <div style={{ padding: 12, backgroundColor: "#F6F7F9" }}>{body}</div> : <div style={{ padding: 12 }}>{body}</div>
}

// ── Settings ────────────────────────────────────────────────────

function Settings() {
  const sections = Array.from({ length: 10 }, (_, section) => section)
  const rows = Array.from({ length: 30 }, (_, row) => row)
  return (
    <For each={sections}>
      {(section) => (
        <section>
          <h2 style={{ margin: 0, height: 48, display: "flex", alignItems: "center", paddingLeft: 16, fontSize: 18 }}>{`Section ${section}`}</h2>
          <For each={rows}>
            {(row) => (
              <div style={{ boxSizing: "border-box", height: 40, display: "flex", alignItems: "center", paddingLeft: 16, paddingRight: 16, borderBottom: "1px solid #F4F4F5" }}>
                <span style={{ width: 200, fontSize: 14, fontWeight: 500 }}>{`Setting ${section * 30 + row}`}</span>
                <span style={{ flexGrow: 1, minWidth: 0, fontSize: 12, color: "#71717A", whiteSpace: "nowrap", overflow: "hidden", textOverflow: "ellipsis" }}>
                  {`What setting ${section * 30 + row} changes, in a sentence a user can read`}
                </span>
                <input type="checkbox" />
              </div>
            )}
          </For>
        </section>
      )}
    </For>
  )
}

// ── Chat ────────────────────────────────────────────────────────

type Message = { id: number; mine: boolean; text: () => string; setText: (value: string) => void }

function makeMessage(id: number, text: string): Message {
  const [read, write] = createSignal(text)
  return { id, mine: id % 2 === 0, text: read, setText: write }
}

function Chat(props: { count: number; onReady: (api: { appendToLast: (text: string) => void; appendMessage: (text: string) => void }) => void }) {
  const random = mulberry32(11)
  const initial = Array.from({ length: props.count }, (_, id) => makeMessage(id, `${sentence(random, 3 + Math.floor(random() * 40))}`))
  const [messages, setMessages] = createSignal(initial)
  props.onReady({
    appendToLast(text) {
      const list = messages()
      const last = list[list.length - 1]
      if (!last) throw new Error("no message to append to")
      last.setText(last.text() + text)
    },
    appendMessage(text) {
      const list = messages()
      setMessages([...list, makeMessage(list.length, text)])
    },
  })
  return (
    <div style={{ display: "flex", flexDirection: "column", padding: 12 }}>
      <For each={messages()}>
        {(message) => (
          <div style={{ display: "flex", justifyContent: message.mine ? "flex-end" : "flex-start", marginBottom: 8 }}>
            <div
              style={{
                maxWidth: 480,
                padding: "8px 12px",
                borderRadius: 16,
                fontSize: 14,
                lineHeight: "20px",
                backgroundColor: message.mine ? "#2563EB" : "#E4E4E7",
                color: message.mine ? "#FFFFFF" : "#18181B",
              }}
            >
              {message.text()}
            </div>
          </div>
        )}
      </For>
    </div>
  )
}

export function App(props: AppProps) {
  let scroller: HostElement | undefined
  let chatApi: { appendToLast: (text: string) => void; appendMessage: (text: string) => void } | undefined
  const handle = (): PageHandle => {
    if (!scroller) throw new Error("the scroller is not mounted")
    const api = chatApi
    return {
      scroller,
      appendToLast: (text) => {
        if (!api) throw new Error("appendToLast is for the chat page")
        api.appendToLast(text)
      },
      appendMessage: (text) => {
        if (!api) throw new Error("appendMessage is for the chat page")
        api.appendMessage(text)
      },
    }
  }
  const content =
    props.page === "feed" ? (
      <Feed flags={props.feedFlags} />
    ) : props.page === "settings" ? (
      <Settings />
    ) : (
      <Chat
        count={props.chatMessages}
        onReady={(api) => {
          chatApi = api
        }}
      />
    )
  props.onReady(handle)
  if (props.document) {
    const body = document.body
    body.style.backgroundColor = scrollerStyle.backgroundColor
    body.style.color = scrollerStyle.color
    body.style.fontFamily = props.fontFamily ?? scrollerStyle.fontFamily
    scroller = document.documentElement as HostElement
    return content
  }
  return (
    <div
      testId="scroller"
      ref={(element: HostElement) => {
        scroller = element
      }}
      style={props.fontFamily ? { ...scrollerStyle, fontFamily: props.fontFamily } : scrollerStyle}
    >
      {content}
    </div>
  )
}
