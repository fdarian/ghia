import { sameMutationValue } from "./mutations.js"
import type { MutationValue } from "./mutations.js"

const NO_STYLE_SNAPSHOT: object = Object.freeze({})
const NOT_SNAPSHOTTABLE = Symbol("not snapshottable")

/**
 * A copy of a tree of plain objects, arrays and primitives that later changes to the original do
 * not reach, holding what `JSON.stringify` would write of it: a key holding `undefined` is absent,
 * and a hole, an `undefined` item or a non-finite number is `null`. Two trees are then equal to
 * `sameMutationValue` exactly when their JSON is. `NOT_SNAPSHOTTABLE` for anything JSON treats by
 * a rule of its own (a function, a class instance, a bigint), whose comparison is left to the JSON.
 */
function snapshotOf(value: unknown): unknown {
  if (typeof value === "function" || typeof value === "bigint" || typeof value === "symbol") return NOT_SNAPSHOTTABLE
  if (typeof value === "number") return Number.isFinite(value) ? value : null
  if (typeof value !== "object" || value === null) return value
  if (Array.isArray(value)) {
    const copy: unknown[] = new Array(value.length)
    for (let index = 0; index < value.length; index++) {
      const item = value[index] === undefined ? null : snapshotOf(value[index])
      if (item === NOT_SNAPSHOTTABLE) return NOT_SNAPSHOTTABLE
      copy[index] = item
    }
    return copy
  }
  const proto = Object.getPrototypeOf(value)
  if (proto !== Object.prototype && proto !== null) return NOT_SNAPSHOTTABLE
  const copy: Record<string, unknown> = {}
  for (const key in value) {
    const item: unknown = Reflect.get(value, key)
    if (item === undefined) continue
    const copied = snapshotOf(item)
    if (copied === NOT_SNAPSHOTTABLE) return NOT_SNAPSHOTTABLE
    copy[key] = copied
  }
  return copy
}

/**
 * What a host last wrote for one element, so that writing it again queues nothing: the DOM
 * does nothing for `el.title = el.title`, and every op costs JSON, a parse and a compare in
 * native.
 *
 * A write is remembered as the JSON that native would be sent, so two writes are equal exactly
 * when native would be sent the same thing (`undefined` keys absent, key order kept, since of a
 * shorthand and a longhand the later one wins), and a style object changed in place and passed
 * again is not taken for the one written before.
 *
 * Only the host's own writes are known here. A value native can change by itself (a text
 * control's `value`) is not restored by writing it again, as in React DOM's `commitUpdate`.
 */
export class SentWrites {
  /** The style written last, as a copy: an equal style is known without stringifying either. Undefined when that style cannot be copied, and `styleText` holds it. */
  private styleSnapshot: object | undefined = NO_STYLE_SNAPSHOT
  /** The JSON of a style that cannot be copied; one of the two is held, never both, so an element keeps one form of its style. */
  private styleText: string | undefined
  private props: Map<string, string> | undefined
  private attributes: Map<string, string> | undefined

  /** Call when the native element is created: it holds no style and no prop. */
  reset(): void {
    this.styleSnapshot = NO_STYLE_SNAPSHOT
    this.styleText = undefined
    this.props = undefined
    this.attributes = undefined
  }

  /** The JSON of the style written last: what `writesStyle` compared, and what native is sent. */
  get styleJson(): string {
    return this.styleText ?? JSON.stringify(this.styleSnapshot)
  }

  /** Whether `style` is not the style written last; remembers it when it is not. */
  writesStyle(style: object): boolean {
    const held = this.styleSnapshot
    // The common re-set of an unchanged style costs no copy and no stringify.
    if (held !== undefined && sameMutationValue(held, style)) return false
    const next = snapshotOf(style)
    if (next === NOT_SNAPSHOTTABLE) {
      const json = JSON.stringify(style)
      const before = held === undefined ? this.styleText : JSON.stringify(held)
      this.styleSnapshot = undefined
      this.styleText = json
      return json !== before
    }
    const snapshot = next as object
    if (held !== undefined) {
      // Not equal as written, but a value JSON spells the same (NaN and null) is not a change.
      if (sameMutationValue(held, snapshot)) return false
      this.styleSnapshot = snapshot
      return true
    }
    const unchanged = JSON.stringify(snapshot) === this.styleText
    this.styleSnapshot = snapshot
    this.styleText = undefined
    return !unchanged
  }

  /**
   * Whether `value` is not the value written last for `name`; remembers it when it is not. A
   * prop never written is always written, even as `null`.
   */
  writesProp(name: string, value: MutationValue): boolean {
    this.props ??= new Map()
    const json = JSON.stringify(value)
    if (this.props.get(name) === json) return false
    this.props.set(name, json)
    return true
  }

  /** Records the attributes native holds for the element, which the host did not write through `writesAttribute`. It owns `attributes`. */
  rememberAttributes(attributes: Map<string, string>): void {
    this.attributes = attributes.size > 0 ? attributes : undefined
  }

  /**
   * Whether `value` is not what the attribute `name` holds in native; remembers it when it is
   * not. An attribute never written holds nothing, so removing it writes nothing.
   */
  writesAttribute(name: string, value: string | null): boolean {
    if (value === null) return this.attributes?.delete(name) ?? false
    this.attributes ??= new Map()
    if (this.attributes.get(name) === value) return false
    this.attributes.set(name, value)
    return true
  }
}
