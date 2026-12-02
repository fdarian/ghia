// What ghia-bench's apps/ghia-solid-stack/src/main.tsx renders: the StyleX stylesheet, then the app. The bench reads the CSS from
// the file its `vite build` extracted. Here a build applies it as StyleX appends it to the CSS asset of `app.css`, like the web
// build; `ghia dev` needs the Vite config's StyleX plugin to hand the same CSS (useCSSLayers, the plugin's lightningcss pass)
// over as a virtual module, rendered in a <style>.
import type { Message } from "./types"
import "./app.css"
// App first for `ghia dev`: StyleX collects a file's rules when the file is transformed, and there the virtual module reads
// them when it is loaded, after the imports above it.
import { App } from "./App"
import stylesheet from "virtual:stylex-css"

export function StackApp(props: { messages: Message[] }) {
  return (
    <>
      <style>{stylesheet}</style>
      <App messages={props.messages} />
    </>
  )
}
