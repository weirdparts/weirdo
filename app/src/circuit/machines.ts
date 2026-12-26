import { isVhdl } from '../verilog/files.ts'
import { parseFile, type Module as Declared, type Token } from '../verilog/parse.ts'
import type { Instance } from '../moment/scopes'
import type { Names } from '../moment/store'
import type { Files } from '../workspace'
import { isRegister, Netlist, portBits, selected, State, type Lookup } from './evaluate.ts'
import type { Bit, Cell, Module, Place, Report } from './report'

/** A value of the register, with its highest bit first, and its name in the code. */
export type MachineState = { value: string; name: string; reached: boolean }
export type Move = {
  /** Missing if it leaves every state. */
  from?: string
  to: string
  /** What has to be true, one way in each entry. An empty one is always. */
  when: string[]
  at: Place | null
}
/** A register whose values the code goes through one by one. */
export type Machine = {
  register: string
  /** The wire with its next value, if it has a name. */
  next?: string
  at: Place | null
  states: MachineState[]
  moves: Move[]
  /** Where it begins. */
  start?: string
}

const mostStates = 64
const mostWays = 256
/** Without its size and sign, such as `2'd1`. */
function literal(text: string): bigint | undefined {
  const [, base, digits] = text.replace(/[\s_]/g, '').match(/^\d*'s?([bodh])(\w+)$/i) ?? []
  const prefix = { b: '0b', o: '0o', d: '', h: '0x' }[base?.toLowerCase()]
  try {
    if (prefix !== undefined) return BigInt(prefix + digits)
    return /^\d[\d_]*$/.test(text) ? BigInt(text.replaceAll('_', '')) : undefined
  } catch {
    return
  }
}

const isName = (text = '') => /^`?[a-z_][\w$]*$/i.test(text)

/** The constants that some tokens declare, with enumerations counted through. */
function constants(tokens: Token[], found: Map<string, bigint>) {
  const word = (at: number) => tokens[at]?.text ?? ''
  const evaluate = (from: number, to: number) => {
    if (to !== from + 1) return
    return literal(word(from)) ?? found.get(word(from))
  }
  for (let i = 0; i < tokens.length; i++) {
    const kind = word(i)
    if (!/^(localparam|parameter|enum)$/.test(kind)) continue
    const inner = kind === 'enum'
    if (inner) while (i < tokens.length && !/^[{;]$/.test(word(i))) i++
    let next = 0n
    let name = ''
    let value: number | undefined
    let depth = 0
    const add = (to: number) => {
      const number = value === undefined ? (inner ? next : undefined) : evaluate(value, to)
      if (name && number !== undefined) {
        found.set(name, number)
        next = number + 1n
      }
      name = ''
      value = undefined
    }
    for (i++; i < tokens.length; i++) {
      const text = word(i)
      if (!depth && (text === ',' || text === ';' || text === ')' || text === '}')) {
        add(i)
        if (text !== ',') break
      } else if (/^[([{]$/.test(text)) depth++
      else if (/^[)\]}]$/.test(text)) depth--
      else if (!depth && text === '=') value = i + 1
      else if (!depth && value === undefined && isName(text)) name = text
    }
  }
}

/** How often the code compares or assigns a name, which tells states from sizes. */
function uses(tokens: Token[], name: string) {
  let count = 0
  tokens.forEach(({ text }, i) => {
    if (text !== name) return
    const before = tokens[i - 1]?.text
    const after = tokens[i + 1]?.text
    // `case` items, comparisons and assignments. A declaration comes before `=`.
    if (
      after !== '=' &&
      (/^[=?:]$/.test(before) || after === ':' || after === ',' || after === '?')
    )
      count++
    else if (after === '=' && tokens[i + 2]?.text === '=') count++
  })
  return count
}

/** The names of a module's constants by their value, the most used first. */
function namesOf(module: Module, files: Files) {
  const names = new Map<bigint, string>()
  const path = module.at?.path ?? ''
  if (files[path] === undefined) return names
  const { tokens, modules, macros } = parseFile(path, files[path])
  const own = modules.find((m) => m.name === module.name)
  if (!own) return names
  const found = new Map<string, bigint>()
  for (const { name, signature } of macros) {
    const value = literal(signature.replace(/^`define\s+\w+\s*/, '').trim())
    if (value !== undefined) found.set('`' + name, value)
  }
  for (const [other, text] of Object.entries(files)) {
    if (!/\.s?vh?$/.test(other)) continue
    const source = parseFile(other, text)
    for (const { kind, from, to } of source.modules)
      if (kind === 'package')
        constants(
          source.tokens.filter(({ at }) => at >= from && at < to),
          found,
        )
  }
  // A type can be declared before its module.
  const start = Math.max(0, ...modules.filter((m) => m.to <= own.from).map((m) => m.to))
  constants(
    tokens.filter(({ at }) => at >= start && at < own.to),
    found,
  )
  const inside = tokens.filter(({ at }) => at >= own.from && at < own.to)
  const best = new Map<bigint, number>()
  for (const [name, value] of found) {
    const count = uses(inside, name)
    if (count <= (best.get(value) ?? 0)) continue
    best.set(value, count)
    names.set(value, name.replace('`', ''))
  }
  return names
}

/** The names that a type in VHDL lists, for each signal of a module by its name. */
function listed(module: Declared, path: string, files: Files) {
  const types = new Map<string, string[]>()
  const add = ({ items }: Declared) => {
    for (const { type, name, signature } of items)
      if (type && signature.startsWith('type '))
        types.set(type.toLowerCase(), [...(types.get(type.toLowerCase()) ?? []), name])
  }
  for (const [other, text] of Object.entries(files))
    if (isVhdl(other))
      for (const declared of parseFile(other, text).modules)
        if (declared.kind === 'package') add(declared)
  if (isVhdl(path)) add(module)
  return new Map(
    module.items.flatMap(({ kind, name, type = '' }) => {
      const names = kind !== 'constant' && types.get(type.replace(/^.*\./, '').toLowerCase())
      return names ? [[name, names] as const] : []
    }),
  )
}

/** What the project's VHDL calls the values of the signals in the waves. */
export function listedNames(files: Files, instances: Map<string, Instance>): Names {
  const names: Names = new Map()
  for (const [path, text] of Object.entries(files)) {
    if (!isVhdl(path)) continue
    for (const module of parseFile(path, text).modules) {
      const signals = listed(module, path, files)
      for (const instance of instances.values())
        if (instance.module === module.name)
          for (const [name, values] of signals) {
            const signal = instance.signals.get(name)
            if (!signal) continue
            const value = (n: number) => n.toString(2).padStart(signal.width, '0')
            names.set(signal.path, new Map(values.map((name, n) => [value(n), name])))
          }
    }
  }
  return names
}

/** The same for a register of a module. */
function namesFor(module: Module, files: Files): (register: string) => Map<bigint, string> {
  const path = module.at?.path ?? ''
  if (!isVhdl(path)) {
    let names: Map<bigint, string> | undefined
    return () => (names ??= namesOf(module, files))
  }
  const own = parseFile(path, files[path] ?? '').modules.find((m) => m.name === module.name)
  const signals = own && listed(own, path, files)
  return (register) => new Map(signals?.get(register)?.map((name, n) => [BigInt(n), name]))
}

const number = (bits: string) => BigInt('0b' + [...bits].reverse().join(''))
const reversed = (bits: string) => [...bits].reverse().join('')

/** Writes conditions of the netlist as Verilog. */
class Writer {
  private netlist: Netlist
  private vhdl: boolean
  constructor(netlist: Netlist, vhdl: boolean) {
    this.netlist = netlist
    this.vhdl = vhdl
  }
  bits(bits: Bit[], depth = 0): string {
    if (bits.every((bit) => bit === '0' || bit === '1'))
      return this.vhdl && bits.length === 1 ? `'${bits[0]}'` : String(number(bits.join('')))
    const named = this.name(bits)
    if (named) return named
    const driver = this.netlist.drivers.get(bits[0])
    if (!driver || depth > 4) return '…'
    const { cell, port } = driver
    const out = portBits(cell, port)
    // The bits in front can be constant once the widths differ.
    if (!bits.every((bit, i) => bit === out[driver.index + i] || bit === '0')) return '…'
    return this.cell(cell, depth)
  }
  private name(bits: Bit[]) {
    // Zeros that make a value wider don't matter.
    let size = bits.length
    while (size > 1 && bits[size - 1] === '0') size--
    const used = bits.slice(0, size)
    for (const net of this.netlist.names.get(used[0]) ?? []) {
      const own = this.netlist.module.nets.find((n) => n.name === net.name)!
      if (!used.every((bit, i) => bit === own.bits[net.index + i])) continue
      if (!net.index && size === net.size) return net.name
      const [left, right] = (own.range.match(/\d+/g) ?? ['0', '0']).map(Number)
      const at = (i: number) => (left >= right ? right + i : right - i)
      const [low, high] = [at(net.index), at(net.index + size - 1)]
      return `${net.name}[${size > 1 ? high + ':' : ''}${low}]`
    }
  }
  private cell(cell: Cell, depth: number): string {
    const read = (port: string) => this.bits(portBits(cell, port), depth + 1)
    const wrap = (text: string) => (/^!?[\w$.[\]:']+$/.test(text) ? text : `(${text})`)
    const wide = (port: string) => portBits(cell, port).length > 1
    const two = {
      $eq: '==',
      $eqx: '==',
      $ne: '!=',
      $nex: '!=',
      $lt: '<',
      $le: '<=',
      $gt: '>',
      $ge: '>=',
      $and: '&&',
      $or: '||',
      $logic_and: '&&',
      $logic_or: '||',
      $xor: '^',
      $add: '+',
      $sub: '-',
    }[cell.type]
    if (two) {
      const sign = two.length > 1 && /and|or/.test(cell.type) && wide('Y') ? two[0] : two
      const part = (text: string) => (sign.length > 1 && joins(text, sign) ? text : wrap(text))
      return `${part(read('A'))} ${sign} ${part(read('B'))}`
    }
    switch (cell.type) {
      case '$not':
      case '$logic_not':
        if (cell.type === '$logic_not' && wide('A')) return `${wrap(read('A'))} == 0`
        return inverse(read('A'))
      case '$reduce_or':
      case '$reduce_bool':
        return wide('A') ? `${wrap(read('A'))} != 0` : read('A')
      case '$reduce_and':
        return wide('A') ? '&' + wrap(read('A')) : read('A')
      default:
        return '…'
    }
  }
}

/** The same condition as VHDL. */
const inVhdl = (text: string) =>
  text
    .replace(/ != '([01])'/g, (_, bit) => ` = '${1 - bit}'`)
    .replace(/ == /g, ' = ')
    .replace(/ != /g, ' /= ')
    .replace(/ &&? /g, ' and ')
    .replace(/ \|\|? /g, ' or ')
    .replace(/ \^ /g, ' xor ')
    .replace(/!/g, 'not ')
    .replace(/&/g, 'and ')
    .replace(/\[(\d+):(\d+)\]/g, '($1 downto $2)')
    .replace(/\[(\d+)\]/g, '($1)')

/** If a condition can stand between `&&` or `||` without parentheses. */
function joins(text: string, sign: string) {
  if (sign !== '&&' && sign !== '||') return false
  let outside = text
  while (/\([^()]*\)/.test(outside)) outside = outside.replace(/\([^()]*\)/g, '0')
  return (outside.match(/ \S+ /g) ?? []).every(
    (s) => /^ ([=!]=|[<>]=?) $/.test(s) || s === ` ${sign} `,
  )
}

/** The opposite of a condition. */
function inverse(text: string) {
  const [, left, sign, right] = text.match(/^([^&|()]+) (==|!=|<|>=|>|<=) ([^&|()]+)$/) ?? []
  const other: Record<string, string> = {
    '==': '!=',
    '!=': '==',
    '<': '>=',
    '>=': '<',
    '>': '<=',
    '<=': '>',
  }
  if (sign) return `${left} ${other[sign]} ${right}`
  if (/^![\w$.[\]:]+$/.test(text)) return text.slice(1)
  return /^[\w$.[\]:]+$/.test(text) ? '!' + text : `!(${text})`
}

type Way = { to: string; if: Map<Bit, string>; at: Place | null }

/** The data that a multiplexer may pass on. */
function passed(state: State, cell: Cell) {
  const [a, b] = [portBits(cell, 'A'), portBits(cell, 'B')]
  return selected(state.read(portBits(cell, 'S'))).map((n) =>
    n ? b.slice((n - 1) * a.length, n * a.length) : a,
  )
}

/**
 * The next multiplexer whose choice is open, from the output back. With `all`,
 * also one that makes no difference.
 */
function choice(netlist: Netlist, state: State, bits: Bit[], all = false) {
  const seen = new Set<Bit>()
  const open = (bit: Bit) => typeof bit === 'number' && (all || state.bit(bit) === 'x')
  const queue = bits.filter(open)
  for (const bit of queue) {
    if (seen.has(bit)) continue
    seen.add(bit)
    const cell = netlist.drivers.get(bit)?.cell
    if (!cell || isRegister(cell.type)) continue
    if (cell.type === '$mux' || cell.type === '$pmux') {
      const select = portBits(cell, 'S').find((select) => state.bit(select) === 'x')
      if (select !== undefined) return { bit: select, cell }
      queue.push(...passed(state, cell).flat().filter(open))
    } else if (!all)
      for (const port of cell.ports) if (port.name !== 'Y') queue.push(...port.bits.filter(open))
  }
}

/** What the register can become from one state, or undefined if that depends on data. */
function ways(
  netlist: Netlist,
  lookup: Lookup,
  next: Bit[],
  from: string,
  known: Map<Bit, string>,
): Way[] | undefined {
  const done: Way[] = []
  const open: { given: Map<Bit, string>; at: Place | null }[] = [{ given: new Map(), at: null }]
  while (open.length) {
    const { given, at } = open.pop()!
    const state = new State(netlist, lookup, new Map([...known, ...given]))
    const to = state.read(next)
    if (!to.includes('x')) {
      done.push({ to, if: given, at })
      if (done.length > mostWays) return
      continue
    }
    const pick = choice(netlist, state, next)
    if (!pick || given.size > 24) return
    for (const value of ['0', '1'])
      open.push({
        given: new Map(given).set(pick.bit, value),
        at: value === '1' ? (pick.cell.at ?? at) : at,
      })
  }
  // One that stays is no news.
  return done.filter((way) => way.to !== from)
}

/** Leave out the conditions that make no difference to where the ways lead. */
function joined(all: Way[]) {
  const list = all.map((way) => ({ ...way, if: new Map(way.if) }))
  if (list.length > 64) return list
  for (let again = true; again;) {
    again = false
    search: for (const a of list)
      for (const b of list) {
        if (a === b || a.to !== b.to) continue
        const differ = [...a.if].filter(([bit, value]) => b.if.get(bit) !== value)
        if (!differ.length) list.splice(list.indexOf(b), 1)
        else if (differ.length === 1 && b.if.has(differ[0][0])) b.if.delete(differ[0][0])
        else continue
        again = true
        break search
      }
  }
  return list
}

/** The conditions of a way, which all have to be true. */
function describe(writer: Writer, way: Way) {
  const parts = [...way.if].map(([bit, value]) => {
    const text = writer.bits([bit])
    return { text: value === '1' ? text : inverse(text), no: value === '0' }
  })
  // When x is 2, it isn't 1.
  const fixed = parts.flatMap(({ text }) => text.match(/^(\S+) == \S+$/)?.[1] ?? [])
  const told = parts.filter(({ text, no }) => {
    const compared = text.match(/^(\S+) != \S+$/)?.[1]
    return !(no && compared && fixed.includes(compared))
  })
  return [...new Set(told.map(({ text }) => text))]
}

/** Whether the next value is computed from this one, as in a counter. */
function counts(netlist: Netlist, next: Bit[], own: Bit[]) {
  const seen = new Set<Bit>(own)
  const queue: Bit[] = next.filter((bit) => typeof bit === 'number')
  for (const bit of queue) {
    if (seen.has(bit)) continue
    seen.add(bit)
    const cell = netlist.drivers.get(bit)?.cell
    if (!cell || isRegister(cell.type)) continue
    const inputs = cell.ports.filter(({ name }) => name !== 'Y' && name !== 'S')
    if (/^\$(add|sub|mul|sh|ss)/.test(cell.type) && inputs.some((p) => p.bits.includes(own[0])))
      return true
    if (/mux$/.test(cell.type)) queue.push(...inputs.flatMap((port) => port.bits))
  }
  return false
}

/** The values that the module compares some bits to. */
function compared(module: Module, own: Bit[]) {
  const values = new Set<string>()
  const same = (bits: Bit[]) => own.every((bit, i) => bits[i] === bit)
  for (const cell of module.cells) {
    const [a, b] = [portBits(cell, 'A'), portBits(cell, 'B')]
    if (cell.type === '$logic_not' && same(a)) values.add('0')
    if (!/^\$(eq|ne)x?$/.test(cell.type)) continue
    if (same(a)) values.add(b.join(''))
    else if (same(b)) values.add(a.join(''))
  }
  return values.size
}

function machine(
  netlist: Netlist,
  writer: Writer,
  cell: Cell,
  namesFor: (register: string) => Map<bigint, string>,
): Machine | undefined {
  const { module } = netlist
  const own = portBits(cell, 'Q')
  if (own.length < 2 || own.length > 16 || portBits(cell, 'EN').length) return
  const net = module.nets.find(
    ({ bits }) => bits.length === own.length && bits.every((bit, i) => bit === own[i]),
  )
  const next = portBits(cell, 'D')
  if (!net || counts(netlist, next, own)) return
  const names = namesFor(net.name)
  const nameOf = (bits: string) => names.get(number(bits))
  const begin = [cell.reset, net.init].find((value) => value && /^[01]+$/.test(value))
  const named = [...names.keys()]
    .filter((value) => value < 1n << BigInt(own.length))
    .map((value) => reversed(value.toString(2).padStart(own.length, '0')))
  const lookup =
    (state: string): Lookup =>
    (name) =>
      name === net.name ? reversed(state) : undefined
  const given = new Map<Bit, string>()
  let found = new Map<string, Way[]>()
  const visit = (first: string[]) => {
    const queue = first.filter((value) => !found.has(value))
    for (const from of queue) {
      if (found.has(from)) continue
      const list = ways(netlist, lookup(from), next, from, given)
      if (!list || found.size >= mostStates) return false
      found.set(from, joined(list))
      queue.push(...list.map((way) => way.to))
    }
    return true
  }
  const first = begin ? [reversed(begin)] : named.length ? named : ['0'.repeat(own.length)]
  if (!visit(first)) return
  const reached = new Set(found.keys())
  const known = [...reached].filter(nameOf).length
  if (reached.size < 2 || (known < 2 && (reached.size < 3 || compared(module, own) < 2))) return
  if (known && known * 2 < reached.size) return
  // States that the code has a name for and never gets to.
  if (known >= 2 && begin) {
    const constants = named.filter((value) => !reached.has(value) && isState(module, own, value))
    if (!visit(constants)) return
  }

  const anywhere = resets(netlist, [...found.keys()], lookup, next, given)
  const states = [...found.keys()]
  found = new Map()
  if (!visit(states)) return
  const moves: Move[] = anywhere.map((way) => ({
    to: reversed(way.to),
    when: describe(writer, way),
    at: way.at,
  }))
  const [asynchronous] = portBits(cell, 'ARST')
  if (asynchronous !== undefined && cell.reset) {
    const text = writer.bits([asynchronous])
    const low = cell.parameters?.ARST_POLARITY === false
    moves.unshift({ to: cell.reset, when: [low ? inverse(text) : text], at: cell.at })
  }
  const steps: Step[] = [...found].flatMap(([from, list]) =>
    list.map((way) => ({
      from: reversed(from),
      to: reversed(way.to),
      when: describe(writer, way),
      at: way.at,
    })),
  )
  return {
    register: net.name,
    next: module.nets.find(
      ({ bits }) => bits.length === own.length && bits.every((b, i) => b === next[i]),
    )?.name,
    at: net.at,
    states: states
      .map((bits) => ({
        value: reversed(bits),
        name: nameOf(bits) ?? String(number(bits)),
        reached: reached.has(bits),
      }))
      .sort((a, b) => (a.value < b.value ? -1 : 1)),
    moves: [...moves, ...together(steps)],
    start: begin ?? moves[0]?.to,
  }
}

/** Whether the code compares the register to this value. */
function isState(module: Module, own: Bit[], value: string) {
  return module.cells.some((cell) => {
    const [a, b] = [portBits(cell, 'A'), portBits(cell, 'B')]
    if (!own.every((bit, i) => a[i] === bit)) return false
    if (cell.type === '$logic_not') return !value.includes('1')
    return cell.type === '$eq' && b.join('').replace(/0*$/, '') === value.replace(/0*$/, '')
  })
}

type Step = { from: string; to: string; when: string[]; at: Place | null }

/** One move for all ways between two states. */
function together(steps: Step[]) {
  const moves: Move[] = []
  for (const { from, to, when, at } of steps) {
    const text = when
      .map((part) => (when.length < 2 || joins(part, '&&') ? part : `(${part})`))
      .join(' && ')
    const same = moves.find((move) => move.from === from && move.to === to)
    if (!same) moves.push({ from, to, when: [text], at })
    else if (!same.when.includes(text)) same.when.push(text)
  }
  return moves
}

/**
 * Conditions that the code checks first in every state, and that lead to the
 * same one, such as a reset. `given` gets them as not true.
 */
function resets(
  netlist: Netlist,
  states: string[],
  lookup: (state: string) => Lookup,
  next: Bit[],
  given: Map<Bit, string>,
) {
  const found: Way[] = []
  search: for (;;) {
    const first = states.map((state) =>
      choice(netlist, new State(netlist, lookup(state), given), next, true),
    )
    const pick = first[0]
    if (!pick || first.some((other) => other?.bit !== pick.bit)) return found
    for (const value of ['1', '0']) {
      const on = new Map(given).set(pick.bit, value)
      const [to, ...rest] = states.map((state) => new State(netlist, lookup(state), on).read(next))
      if (to.includes('x') || rest.some((other) => other !== to)) continue
      found.push({ to, if: new Map([[pick.bit, value]]), at: pick.cell.at })
      given.set(pick.bit, value === '1' ? '0' : '1')
      continue search
    }
    return found
  }
}

const made = new WeakMap<Module, { files: Files; machines: Machine[] }>()

/** The state machines of a module. */
export function machines(module: Module, modules: Module[], files: Files): Machine[] {
  const before = made.get(module)
  if (before?.files === files) return before.machines
  const netlist = new Netlist(module, modules)
  const vhdl = isVhdl(module.at?.path ?? '')
  const writer = new Writer(netlist, vhdl)
  const names = namesFor(module, files)
  const found = module.cells
    .filter((cell) => isRegister(cell.type))
    .flatMap((cell) => machine(netlist, writer, cell, names) ?? [])
  if (vhdl)
    for (const { moves } of found) for (const move of moves) move.when = move.when.map(inVhdl)
  made.set(module, { files, machines: found })
  return found
}

/** A state machine and the instance that it is in. */
export type Placed = {
  machine: Machine
  module: Module
  /** Instances from the core down. */
  way: { id: string; instance: string }[]
  /** Such as `core.part.state`. */
  name: string
}

export function allMachines({ modules }: Pick<Report, 'modules'>, files: Files): Placed[] {
  const top = modules.find((m) => m.id === 'top')
  const found: Placed[] = []
  const add = (way: Placed['way'], module: Module) => {
    const path = way.slice(1).map(({ instance }) => instance.replace(/^core_/, ''))
    if (module.at)
      for (const machine of machines(module, modules, files))
        found.push({ machine, module, way, name: [...path, machine.register].join('.') })
    for (const cell of module.cells) {
      const inside = modules.find((m) => m.id === cell.type)
      if (inside) add([...way, { id: inside.id, instance: cell.name }], inside)
    }
  }
  if (top) add([{ id: top.id, instance: 'top' }], top)
  return found
}

/** What the code calls the values of the signals in the waves that hold a state. */
export function stateNames(machines: Placed[], instances: Map<string, Instance>): Names {
  const names: Names = new Map()
  for (const { machine, module } of machines) {
    const values = new Map(machine.states.map(({ value, name }) => [value, name]))
    for (const instance of instances.values())
      if (instance.module === module.name)
        for (const signal of [machine.register, machine.next])
          if (signal && instance.signals.get(signal)?.width === machine.states[0].value.length)
            names.set(instance.path + '.' + signal, values)
  }
  return names
}
