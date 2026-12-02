// What ghia-bench's apps/ghia-solid-stack/src/main.tsx renders: the StyleX stylesheet in a <style>, then the app. The bench reads
// the CSS from the file its `vite build` extracted; here the Vite config's StyleX plugin hands the same CSS (useCSSLayers, the
// plugin's lightningcss pass) over as a virtual module.
import type { Message } from "./types"
// App first for `ghia dev`: StyleX collects a file's rules when the file is transformed, and there the virtual module reads
// them when it is loaded, after the imports above it. A build fills the CSS in after every file is transformed, in any order.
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
