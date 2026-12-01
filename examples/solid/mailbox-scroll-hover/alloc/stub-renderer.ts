import { createRenderer } from "solid-js/universal"

export interface StubNode {
  tag: string
  parent: StubNode | null
  children: StubNode[]
  text: string
}
export const byName = new Map<string, number>()
export const stats = { elements: 0, texts: 0, inserts: 0, setProps: 0, removes: 0 }
export const handlers: Record<string, (event: unknown) => void> = {}

class StubElement implements StubNode {
  tag: string
  parent: StubNode | null = null
  children: StubNode[] = []
  text = ""
  scrollTop = 0
  clientHeight = 600
  constructor(tag: string) {
    this.tag = tag
  }
  scrollTo() {}
}

const runtime = createRenderer<StubNode>({
  createElement(tag) {
    stats.elements++
    return new StubElement(tag)
  },
  createTextNode(value) {
    stats.texts++
    const node = new StubElement("#text")
    node.text = String(value)
    return node
  },
  replaceText(node, value) {
    node.text = String(value)
  },
  setProperty(node, name, value) {
    stats.setProps++
    byName.set(name, (byName.get(name) ?? 0) + 1)
    if (name === "onInput" || name === "onKeyDown") handlers[name] = value as (event: unknown) => void
  },
  insertNode(parent, node, anchor) {
    stats.inserts++
    if (node.parent) {
      const index = node.parent.children.indexOf(node)
      if (index >= 0) node.parent.children.splice(index, 1)
    }
    const at = anchor ? parent.children.indexOf(anchor) : parent.children.length
    parent.children.splice(at, 0, node)
    node.parent = parent
  },
  isTextNode(node) {
    return node.tag === "#text"
  },
  removeNode(parent, node) {
    stats.removes++
    const index = parent.children.indexOf(node)
    if (index >= 0) parent.children.splice(index, 1)
    node.parent = null
  },
  getParentNode(node) {
    return node.parent ?? undefined
  },
  getFirstChild(node) {
    return node.children[0]
  },
  getNextSibling(node) {
    const parent = node.parent
    if (!parent) return undefined
    return parent.children[parent.children.indexOf(node) + 1]
  },
})

export const render = (code: () => unknown, body: StubNode) => runtime.render(code as () => never, body)
export const effect = runtime.effect
export const memo = runtime.memo
export const createComponent = runtime.createComponent
export const createElement = runtime.createElement
export const createTextNode = runtime.createTextNode
export const insertNode = runtime.insertNode
export const insert = runtime.insert
export const setProp = runtime.setProp
export const mergeProps = runtime.mergeProps
export const use = runtime.use
export type HostElement = StubNode
export type StyleDesc = Record<string, unknown>
