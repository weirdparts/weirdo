import { tested } from '../simulation/testbench.ts'
import { isHdl, isPython, isVhdl } from './files.ts'
import type { Block } from './blocks.ts'
import { included } from './uses.ts'
import { keywords, parseFile, type Item, type Module, type Source, type Token } from './parse.ts'
import { keywords as vhdlKeywords, same, snippets, standard } from './vhdl.ts'

type Files = Record<string, string>
export type Place = {
  path: string
  line: number
  column: number
  name: string
  signature: string
}
export type Suggestion = {
  name: string
  detail: string
  kind: 'keyword' | 'module' | 'port' | 'constant' | 'function' | 'signal'
  /** A snippet to insert in place of the name. */
  snippet?: string
  /** A ready-made module that the project does not have yet. */
  block?: Block
}

const isPort = ({ kind }: Item) => /put$|^inout$/.test(kind)
const isSetting = ({ kind }: Item) => kind === 'parameter'
const place = (path: string, { name, line, column, signature }: Omit<Place, 'path'>): Place => ({
  path,
  name,
  line,
  column,
  signature,
})

function* sources(files: Files, first: string): Generator<[string, Source]> {
  for (const path of [first, ...Object.keys(files).filter((p) => p !== first)])
    if (isHdl(path)) yield [path, parseFile(path, files[path])]
}
function* modules(files: Files, first: string): Generator<[string, Module]> {
  for (const [path, source] of sources(files, first))
    for (const module of source.modules) yield [path, module]
}
function moduleNamed(files: Files, first: string, name?: string) {
  for (const found of modules(files, first)) if (found[1].name === name) return found
  // Capitals don't matter to VHDL.
  for (const found of modules(files, first))
    if ((isVhdl(first) || isVhdl(found[0])) && same(found[1].name, name)) return found
}
/** A module's declaration with its parameters and ports. */
function describe(module: Module) {
  const list = (items: Item[]) => '(\n' + items.map((i) => '  ' + i.signature).join(',\n') + '\n)'
  const settings = module.items.filter(isSetting)
  const ports = module.items.filter(isPort)
  if (/^entity /i.test(module.signature)) {
    const lists = [
      ['generic', settings],
      ['port', ports],
    ] as const
    const text = lists
      .filter(([, items]) => items.length)
      .map(
        ([word, items]) =>
          `  ${word} (\n${items.map((i) => '    ' + i.signature).join(';\n')}\n  );\n`,
      )
    return `${module.signature} is\n${text.join('')}end entity;`
  }
  return (
    module.signature +
    (settings.length ? ' #' + list(settings) : '') +
    (ports.length ? ' ' + list(ports) : '') +
    ';'
  )
}

/** The dotted names before `index`, such as ["dut", "inner"] in `dut.inner.count`. */
function qualifiers(tokens: Token[], index: number) {
  const names: string[] = []
  while (tokens[index - 1]?.text === '.' && /^[a-zA-Z_]/.test(tokens[index - 2]?.text ?? '')) {
    index -= 2
    names.unshift(tokens[index].text)
  }
  return names
}

/** What surrounds a position: its module, and the module whose names can follow a dot there. */
function context(files: Files, path: string, tokens: Token[], index: number, at: number) {
  const module = parseFile(path, files[path]).modules.find((m) => m.from <= at && at <= m.to)
  if (tokens[index - 1]?.text !== '.') return { module }
  const names = qualifiers(tokens, index)
  if (names.length) {
    // The first name is an instance here, or a module at the top.
    const step = (from: Module | undefined, name: string) =>
      from?.items.find((i) => i.kind === 'instance' && i.name === name)?.of
    let inside = moduleNamed(files, path, step(module, names[0]) ?? names[0])?.[1]
    for (const name of names.slice(1)) inside = moduleNamed(files, path, step(inside, name))?.[1]
    return { module, inside, names }
  }
  const instance = module?.items.find((i) => i.body && i.body[0] <= at && at <= i.body[1])
  return { module, instance, inside: moduleNamed(files, path, instance?.of)?.[1] }
}

/** What `dut.` and the names after it stand for in a Python testbench, up to `at`. */
function python(files: Files, path: string, at: number) {
  const names = files[path].slice(0, at).match(/\bdut\.((?:\w+\.)*)\w*$/)?.[1]
  if (names === undefined) return
  let inside = tested(files, path)?.module
  let signal: Item | undefined
  for (const name of names.split('.').slice(0, -1)) {
    signal = inside?.items.find((i) => i.name === name)
    inside = moduleNamed(files, path, signal?.of)?.[1]
  }
  return { inside, signal }
}

/** Where the name at `at` is declared. */
export function definition(files: Files, path: string, at: number): Place | undefined {
  if (!Object.hasOwn(files, path)) return
  if (isPython(path)) {
    const name =
      files[path].slice(0, at).match(/\w*$/)![0] + files[path].slice(at).match(/^\w*/)![0]
    const inside = python(files, path, at)?.inside
    const item = inside?.items.find((i) => i.name === name)
    return item && place(moduleNamed(files, path, inside!.name)![0], item)
  }
  const start = files[path].lastIndexOf('\n', at - 1) + 1
  const header = files[path].slice(start).match(/^[ \t]*`include[ \t]+"([^"\n]+)"/)
  if (header && at <= start + header[0].length) {
    const file = included(files, path, header[1])
    return file ? place(file, { name: '', line: 1, column: 1, signature: file }) : undefined
  }
  const { tokens } = parseFile(path, files[path])
  const index = tokens.findIndex(
    (t) => t.at <= at && at <= t.at + t.text.length && /\w/.test(t.text),
  )
  const token = tokens[index]
  if (!token) return
  if (token.text[0] === '`') {
    for (const [file, { macros }] of sources(files, path)) {
      const macro = macros.find((m) => m.name === token.text.slice(1))
      if (macro) return place(file, macro)
    }
    return
  }
  if (isVhdl(path)) return vhdlDefinition(files, path, tokens, index)
  const { module, inside, names } = context(files, path, tokens, index, token.at)
  if (inside) {
    const [file] = moduleNamed(files, path, inside.name)!
    const item = inside.items.find((i) => i.name === token.text)
    return item && place(file, item)
  }
  if (names) return
  const item = module?.items.find((i) => i.name === token.text)
  if (item) return place(path, item)
  const found = moduleNamed(files, path, token.text)
  if (found) return place(found[0], { ...found[1], signature: describe(found[1]) })
  for (const [file, { kind, items }] of modules(files, path)) {
    const shared = kind === 'package' && items.find((i) => i.name === token.text)
    if (shared) return place(file, shared)
  }
}

const packaged = (files: Files, path: string) =>
  Array.from(modules(files, path)).filter(([, { kind }]) => kind === 'package')

/** The instance around a place in VHDL, if it is where the name of a port or generic goes. */
function formal(tokens: Token[], index: number, module?: Module) {
  const at = tokens[index]?.at ?? Infinity
  const instance = module?.items.find((i) => i.body && i.body[0] <= at && at <= i.body[1])
  if (!instance) return
  // The nearest open parenthesis is the one of `port map (`.
  let depth = 0
  for (let i = index - 1; i > 1; i--) {
    const { text } = tokens[i]
    if (text === ')') depth++
    else if (text === '(' && depth-- === 0) {
      const map = same(tokens[i - 1].text, 'map') && tokens[i - 2].text.toLowerCase()
      const first = /^[(,]$/.test(tokens[index - 1].text)
      return map ? { instance, map, open: i, first } : undefined
    }
  }
}

function vhdlDefinition(files: Files, path: string, tokens: Token[], index: number) {
  const { text, at } = tokens[index]
  const module = parseFile(path, files[path]).modules.find((m) => m.from <= at && at <= m.to)
  const named = (items: Item[]) => items.find((i) => same(i.name, text))
  const slot = tokens[index + 1]?.text === '=>' && formal(tokens, index, module)
  if (slot && slot.first) {
    const [file, inside] = moduleNamed(files, path, slot.instance.of) ?? []
    const item = inside && named(inside.items)
    if (item) return place(file!, item)
  }
  const own = module && named(module.items)
  // `work.types` is not a signal called types.
  if (own && tokens[index - 1]?.text !== '.') return place(path, own)
  const found = moduleNamed(files, path, text)
  if (found) return place(found[0], { ...found[1], signature: describe(found[1]) })
  for (const [file, { items }] of packaged(files, path)) {
    const shared = named(items)
    if (shared) return place(file, shared)
  }
}

/** What the libraries of VHDL say about the name at `at`. */
export function described(files: Files, path: string, at: number) {
  const token = parseFile(path, files[path]).tokens.find(
    (t) => t.at <= at && at <= t.at + t.text.length && /\w/.test(t.text),
  )
  return standard.find(([name]) => same(name, token?.text))?.[1]
}

/** An instance in VHDL, as a snippet. */
function vhdlInstance(module: Module) {
  let stop = 1
  const ports = module.items.filter(isPort)
  const settings = module.items.filter(isSetting)
  // `in` can't name a port, but its place can.
  const words = ports.some((p) => vhdlKeywords.includes(p.name.toLowerCase()))
  const list = (items: Item[], named: boolean) =>
    items
      .map(
        (i) =>
          `    ${named ? i.name + ' => ' : ''}\${${++stop}:${(isSetting(i) && i.value) || i.name}}`,
      )
      .join(',\n')
  return (
    `\${1:${module.name}_1} : entity work.${module.name}\n` +
    (settings.length ? `  generic map (\n${list(settings, true)}\n  )\n` : '') +
    (ports.length ? `  port map (\n${list(ports, !words)}\n  )` : '') +
    ';'
  )
}

function vhdlSuggestions(files: Files, path: string, at: number, library: Block[]): Suggestion[] {
  const { tokens, modules: designs } = parseFile(path, files[path])
  let index = tokens.findIndex((t) => t.at + t.text.length >= at)
  if (index < 0) index = tokens.length
  else if (tokens[index].at < at && !/^\w/.test(tokens[index].text)) index++
  const module = designs.find((m) => m.from <= at && at <= m.to)
  const before = tokens[index - 1]?.text.toLowerCase() ?? ''
  const others = Array.from(modules(files, path)).filter(([, m]) => m.name !== module?.name)
  if (before === '.') {
    const of = tokens[index - 2]?.text
    if (same(of, 'work'))
      return others.map(([, m]) => ({ name: m.name, detail: describe(m), kind: 'module' }))
    const shared = packaged(files, path).find(([, m]) => same(m.name, of))
    return shared?.[1].items.map(suggestion) ?? []
  }
  const slot = formal(tokens, index, module)
  if (slot?.first) {
    const inside = moduleNamed(files, path, slot.instance.of)?.[1]
    let close = slot.open
    for (let depth = 0; close < tokens.length; close++)
      if (tokens[close].text === '(') depth++
      else if (tokens[close].text === ')' && --depth === 0) break
    const used = tokens
      .slice(slot.open, close)
      .filter((t, i, all) => t !== tokens[index] && all[i + 1]?.text === '=>')
    const connected = tokens[index + 1]?.text === '=>'
    const open = inside?.items
      .filter(slot.map === 'port' ? isPort : isSetting)
      .filter((i) => !used.some((t) => same(t.text, i.name)))
    if (open?.length)
      return open.map((i) => ({
        ...suggestion(i),
        ...(!connected && { snippet: `${i.name} => \${1:${i.name}}` }),
      }))
  }
  const start = /^(;|begin|generate|then|else|loop|=>|is|)$/.test(before)
  const out: Suggestion[] = module?.items.map(suggestion) ?? []
  for (const [, shared] of packaged(files, path)) out.push(...shared.items.map(suggestion))
  if (start && module) {
    for (const [, other] of others)
      if (other.kind === 'module')
        out.push({
          name: other.name,
          detail: describe(other),
          kind: 'module',
          snippet: vhdlInstance(other),
        })
    for (const block of library)
      if (!moduleNamed(files, path, block.name))
        out.push({
          name: block.name,
          detail: block.summary,
          kind: 'module',
          snippet: vhdlInstance(parseFile(block.path, block.text).modules[0]),
          block,
        })
  }
  if (start)
    for (const [name, detail, snippet] of snippets)
      out.push({ name, detail, kind: 'keyword', snippet })
  for (const [name, detail] of standard) out.push({ name, detail, kind: 'function' })
  return [
    ...out,
    ...vhdlKeywords.map((name) => ({ name, detail: 'Keyword', kind: 'keyword' as const })),
  ]
}

function instantiate(module: Module) {
  let stop = 0
  const connect = (items: Item[]) =>
    items.map((i) => `  .${i.name}(\${${++stop}:${i.name}})`).join(',\n')
  const settings = module.items.filter(isSetting)
  const ports = module.items.filter(isPort)
  return (
    module.name +
    (settings.length ? ` #(\n${connect(settings)}\n)` : '') +
    ` \${${++stop}:${module.name}_1} (` +
    (ports.length ? `\n${connect(ports)}\n` : '') +
    ');'
  )
}
const suggestion = (item: Item): Suggestion => ({
  name: item.name,
  detail: item.signature,
  kind:
    item.kind === 'function' || item.kind === 'task'
      ? 'function'
      : item.kind === 'constant' || item.kind === 'parameter'
        ? 'constant'
        : isPort(item)
          ? 'port'
          : 'signal',
})

/** What can be typed at `at`, where a word may have been started. */
export function suggestions(
  files: Files,
  path: string,
  at: number,
  library: Block[] = [],
): Suggestion[] {
  if (!Object.hasOwn(files, path)) return []
  if (isPython(path)) {
    const { inside, signal } = python(files, path, at) ?? {}
    if (inside) return inside.items.map(suggestion)
    return signal ? [{ name: 'value', detail: signal.signature, kind: 'signal' }] : []
  }
  if (isVhdl(path)) return vhdlSuggestions(files, path, at, library)
  const { tokens } = parseFile(path, files[path])
  let index = tokens.findIndex((t) => t.at + t.text.length >= at)
  if (index < 0) index = tokens.length
  else if (tokens[index].at < at && !/^[`\w]/.test(tokens[index].text)) index++
  if (tokens[index]?.at < at && tokens[index].text[0] === '`')
    return Array.from(sources(files, path)).flatMap(([, { macros }]) =>
      macros.map((m) => ({ name: m.name, detail: m.signature, kind: 'constant' as const })),
    )
  const { module, inside, instance, names } = context(files, path, tokens, index, at)
  if (inside && instance) {
    const [from, to] = instance.body!
    const used = new Set(
      tokens
        .filter(
          (t, i) => t.at > from && t.at < to && t !== tokens[index] && tokens[i - 1]?.text === '.',
        )
        .map((t) => t.text),
    )
    const connected = /^\s*\(/.test(files[path].slice(at).replace(/^\w*/, ''))
    return inside.items
      .filter((i) => (isPort(i) || isSetting(i)) && !used.has(i.name))
      .map((i) => ({
        ...suggestion(i),
        ...(!connected && { snippet: `${i.name}(\${1:${i.name}})` }),
      }))
  }
  if (names || tokens[index - 1]?.text === '.') return inside?.items.map(suggestion) ?? []
  const start = /^(;|end\w*|begin|\)|else)?$/.test(tokens[index - 1]?.text ?? '')
  const out: Suggestion[] = module?.items.map(suggestion) ?? []
  for (const [, other] of modules(files, path)) {
    if (other.kind === 'package') out.push(...other.items.map(suggestion))
    else if (other !== module)
      out.push({
        name: other.name,
        detail: describe(other),
        kind: 'module',
        ...(start && other.kind === 'module' && { snippet: instantiate(other) }),
      })
  }
  if (start && module)
    for (const block of library)
      if (!moduleNamed(files, path, block.name))
        out.push({
          name: block.name,
          detail: block.summary,
          kind: 'module',
          snippet: instantiate(parseFile(block.path, block.text).modules[0]),
          block,
        })
  return [
    ...out,
    ...keywords.map((name) => ({ name, detail: 'Keyword', kind: 'keyword' as const })),
  ]
}
