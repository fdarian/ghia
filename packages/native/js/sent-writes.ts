import { sameMutationValue } from "./mutations.js"
import type { MutationValue } from "./mutations.js"

const NO_STYLE = "{}"
const NO_STYLE_SNAPSHOT = Object.freeze({})
const NOT_SNAPSHOTTABLE = Symbol("not snapshottable")

/**
 * A copy of a tree of plain objects, arrays and primitives that later changes to the original do
 * not reach. `NOT_SNAPSHOTTABLE` for anything JSON treats by a rule of its own (a function, a
 * class instance, a bigint), whose comparison is left to the JSON.
 */
function snapshotOf(value: unknown): unknown {
  if (typeof value === "function" || typeof value === "bigint" || typeof value === "symbol") return NOT_SNAPSHOTTABLE
  if (typeof value !== "object" || value === null) return value
  if (Array.isArray(value)) {
    const copy: unknown[] = new Array(value.length)
    for (let index = 0; index < value.length; index++) {
      const item = snapshotOf(value[index])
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
  private style = NO_STYLE
  /** A copy of the style whose JSON is `style`, so that an equal style is known without stringifying it; undefined when the style cannot be copied. */
  private styleSnapshot: unknown = NO_STYLE_SNAPSHOT
  private props: Map<string, string> | undefined
  private attributes: Map<string, string> | undefined

  /** Call when the native element is created: it holds no style and no prop. */
  reset(): void {
    this.style = NO_STYLE
    this.styleSnapshot = NO_STYLE_SNAPSHOT
    this.props = undefined
    this.attributes = undefined
  }

  /** The JSON of the style written last: what `writesStyle` compared, and what native is sent. */
  get styleJson(): string {
    return this.style
  }

  /** Whether `style` is not the style written last; remembers it when it is not. */
  writesStyle(style: object): boolean {
    // Equal as a tree is equal as JSON, so the common re-set of an unchanged style costs no stringify.
    if (this.styleSnapshot !== undefined && sameMutationValue(this.styleSnapshot, style)) return false
    const json = JSON.stringify(style)
    const snapshot = snapshotOf(style)
    this.styleSnapshot = snapshot === NOT_SNAPSHOTTABLE ? undefined : snapshot
    if (json === this.style) return false
    this.style = json
    return true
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
