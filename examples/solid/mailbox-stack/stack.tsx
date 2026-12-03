// What ghia-bench's apps/ghia-solid-stack/src/main.tsx renders: the StyleX stylesheet, then the app. The bench reads the CSS from
// the file its `vite build` extracted. Here a build applies it as StyleX appends it to the CSS asset of `app.css`, like the web
// build, and `ghia dev` runs StyleX's own dev runtime (its `<style id="__stylex_virtual__">` in the head).
import type { Message } from "./types"
import "./app.css"
import { App } from "./App"

export function StackApp(props: { messages: Message[] }) {
  return <App messages={props.messages} />
}
