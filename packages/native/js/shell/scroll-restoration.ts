/**
 * The scroll restoration of session history entries (HTML standard, "restore scroll position"): each entry keeps the
 * scroll position of the viewport it was left at and the mode (`history.scrollRestoration`) that says whether a
 * traversal back to it puts the viewport there again.
 */
import { globalWindow } from "../events/window-target.js"

export type ScrollRestorationMode = "auto" | "manual"

type Position = { readonly left: number; readonly top: number }

/**
 * The restoration a traversal has asked for and the frame has not run yet. The entry's saved position is its own until
 * then, because the viewport has not moved to it: nothing may save the live scroll over it.
 */
let pending: { readonly handle: number; readonly entry: EntryScroll } | undefined

function cancelPending(): void {
  if (pending === undefined) return
  globalWindow().cancelAnimationFrame(pending.handle)
  pending = undefined
}

export class EntryScroll {
  private position: Position | undefined

  constructor(public mode: ScrollRestorationMode) {}

  /** The scroll restoration of the entry `pushState` makes next to this one: the same mode, no position yet. */
  forNewEntry(): EntryScroll {
    return new EntryScroll(this.mode)
  }

  /**
   * Keeps where the viewport of the global window is, from one read of its offset, for a replacement of this entry or before it is
   * left. A viewport that has no scroller to ask (no root mounted) is no position: the entry keeps the one it had.
   */
  save(): void {
    if (pending !== undefined && pending.entry === this) return
    const offset = globalWindow().scrollOffset
    if (offset === null) return
    this.position = offset
  }

  /** The document is leaving this entry for another: a restoration still waiting for its frame is dropped. */
  leave(): void {
    this.save()
    cancelPending()
  }

  /**
   * The document arrived at this entry. In `auto` mode the viewport goes to the saved position in the next frame, which is
   * after `popstate` was heard and the mutations its handlers made are applied, and a position beyond the range is clamped
   * there, as a `scrollTo` is. The mode is read again in that frame: a handler of `popstate` that sets `manual` takes the
   * restoration back.
   */
  restore(): void {
    if (this.position === undefined) return
    const position = this.position
    const viewport = globalWindow()
    const handle = viewport.requestAnimationFrame(() => {
      pending = undefined
      if (this.mode !== "auto") return
      viewport.scrollTo({ left: position.left, top: position.top, behavior: "instant" })
    })
    pending = { handle, entry: this }
  }
}
