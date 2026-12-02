import { createServerHotChannel, type HotChannel, type PrunePayload } from "vite"
import type { FullReloadPayload } from "./reload.js"

export interface UiHotChannel extends HotChannel {
  /** Receives the `full-reload` payloads instead of the runner. Without it the runner's own handling applies. */
  onFullReload: ((payload: FullReloadPayload) => void) | undefined
  /**
   * Called with each `prune` payload when it is queued: `send` of the inner channel only queues it for the runner's HMR queue, so this runs before
   * the pruned modules' `import.meta.hot.prune` callbacks do. The prune and dispose maps are keyed by path and each callback keeps its own closure,
   * so invalidating the module here does not lose them, and an update or import queued behind the prune fetches the module again.
   */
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
