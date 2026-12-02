import { createServerHotChannel, type HotChannel, type HotPayload } from "vite"
import type { FullReloadPayload } from "./reload.js"

export type PrunePayload = Extract<HotPayload, { type: "prune" }>

export interface UiHotChannel extends HotChannel {
  /** Receives the `full-reload` payloads instead of the runner. Without it the runner's own handling applies. */
  onFullReload: ((payload: FullReloadPayload) => void) | undefined
  /** Called with each `prune` payload after the runner got it, which runs the pruned modules' `import.meta.hot.prune` callbacks. */
  onPrune: ((payload: PrunePayload) => void) | undefined
}

/** The `ghia` environment's channel to its in-process module runner: Vite's own, except that `full-reload` goes to `onFullReload`, and `onPrune` also sees `prune`. */
export function createUiHotChannel(): UiHotChannel {
  const inner = createServerHotChannel()
  const channel: UiHotChannel = {
    ...inner,
    onFullReload: undefined,
    onPrune: undefined,
    send(payload) {
      if (payload.type === "full-reload" && channel.onFullReload !== undefined) {
        channel.onFullReload(payload)
        return
      }
      inner.send?.(payload)
      if (payload.type === "prune") channel.onPrune?.(payload)
    },
  }
  return channel
}
