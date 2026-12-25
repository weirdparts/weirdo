import type { Bit, Cell, Module } from './report'

/** What a signal is at one moment, highest bit first, or undefined when it was not recorded. */
export type Lookup = (name: string) => string | undefined
type Driver = { cell: Cell; port: string; index: number }

const register = /^\$(a|s)?l?dff|^\$dffsr|^\$dlatch/
/** Whether Yosys made the cell, and not an instance of a module, which can have parameters. */
export const builtin = (type: string) => /^\$(?!paramod)/.test(type)
export const isRegister = (type: string) => register.test(type)

/** Bits are strings here with the lowest bit first, like the netlist's. */
const known = (bits: string) => !/[^01]/.test(bits)
const number = (bits: string) => (bits ? BigInt('0b' + [...bits].reverse().join('')) : 0n)
const signed = (bits: string) => BigInt.asIntN(bits.length, number(bits))
const text = (value: bigint, width: number) =>
  [...BigInt.asUintN(width, value).toString(2).padStart(width, '0')].reverse().join('')
const flag = (value: boolean | undefined, width: number) =>
  (value === undefined ? 'x' : value ? '1' : '0').padEnd(width, '0')

const and = (a: string, b: string) => (a === '0' || b === '0' ? '0' : a + b === '11' ? '1' : 'x')
const or = (a: string, b: string) => (a === '1' || b === '1' ? '1' : a + b === '00' ? '0' : 'x')
const xor = (a: string, b: string) => (known(a + b) ? (a === b ? '0' : '1') : 'x')
const not = (a: string) => (a === '0' ? '1' : a === '1' ? '0' : 'x')
const map2 = (a: string, b: string, f: (a: string, b: string) => string) =>
  Array.from(a, (bit, i) => f(bit, b[i])).join('')
/** Whether any bit is 1, or undefined when that depends on unknown ones. */
const any = (bits: string) => (bits.includes('1') ? true : known(bits) ? false : undefined)

/** The output of a cell without memory. Unknown inputs only spoil what depends on them. */
export function compute(cell: Cell, input: (port: string) => string, width: number): string {
  const { type, parameters = {} } = cell
  const isSigned = (port: string) => !!parameters[port + '_SIGNED']
  const extend = (port: string, size: number, sign = isSigned(port)) => {
    const bits = input(port)
    return bits.slice(0, size).padEnd(size, sign ? bits.at(-1) : '0')
  }
  const both = isSigned('A') && isSigned('B')
  const unknown = 'x'.repeat(width)
  const bitwise = (f: (a: string, b: string) => string) =>
    map2(extend('A', width, both), extend('B', width, both), f)
  const arithmetic = (f: (a: bigint, b: bigint) => bigint | undefined) => {
    const [a, b] = [input('A'), input('B')]
    if (!known(a + b)) return unknown
    const read = both ? signed : number
    const value = f(read(a), read(b))
    return value === undefined ? unknown : text(value, width)
  }
  const compare = (f: (a: bigint, b: bigint) => boolean) => {
    const [a, b] = [input('A'), input('B')]
    const read = both ? signed : number
    return flag(known(a + b) ? f(read(a), read(b)) : undefined, width)
  }
  const equal = () => {
    const size = Math.max(input('A').length, input('B').length)
    const [a, b] = [extend('A', size, both), extend('B', size, both)]
    if (known(a + b)) return a === b
    return [...a].some((bit, i) => known(bit + b[i]) && bit !== b[i]) ? false : undefined
  }
  const invert = (value: boolean | undefined) => (value === undefined ? value : !value)
  const shift = (left: boolean, fill: string) => {
    const amount = input('B')
    if (!known(amount)) return unknown
    const by = Number(isSigned('B') && !/^\$ss?h[lr]$/.test(type) ? signed(amount) : number(amount))
    const from = input('A')
    const size = Math.max(width, from.length)
    const bits = type === '$shiftx' ? from : extend('A', size)
    return Array.from({ length: width }, (_, i) => bits[left ? i - by : i + by] ?? fill).join('')
  }
  switch (type) {
    case '$not':
      return Array.from(extend('A', width), not).join('')
    case '$pos':
    case '$buf':
      return extend('A', width)
    case '$neg':
      return known(input('A'))
        ? text(-(isSigned('A') ? signed : number)(input('A')), width)
        : unknown
    case '$and':
      return bitwise(and)
    case '$or':
      return bitwise(or)
    case '$xor':
      return bitwise(xor)
    case '$xnor':
      return bitwise((a, b) => not(xor(a, b)))
    case '$reduce_and':
      return [...input('A')].reduce(and, '1').padEnd(width, '0')
    case '$reduce_or':
    case '$reduce_bool':
      return flag(any(input('A')), width)
    case '$reduce_xor':
      return [...input('A')].reduce(xor, '0').padEnd(width, '0')
    case '$reduce_xnor':
      return not([...input('A')].reduce(xor, '0')).padEnd(width, '0')
    case '$logic_not':
      return flag(invert(any(input('A'))), width)
    case '$logic_and':
      return and(flag(any(input('A')), 1), flag(any(input('B')), 1)).padEnd(width, '0')
    case '$logic_or':
      return or(flag(any(input('A')), 1), flag(any(input('B')), 1)).padEnd(width, '0')
    case '$eq':
    case '$eqx':
      return flag(equal(), width)
    case '$ne':
    case '$nex':
      return flag(invert(equal()), width)
    case '$lt':
      return compare((a, b) => a < b)
    case '$le':
      return compare((a, b) => a <= b)
    case '$gt':
      return compare((a, b) => a > b)
    case '$ge':
      return compare((a, b) => a >= b)
    case '$add':
      return arithmetic((a, b) => a + b)
    case '$sub':
      return arithmetic((a, b) => a - b)
    case '$mul':
      return arithmetic((a, b) => a * b)
    case '$div':
      return arithmetic((a, b) => (b ? a / b : undefined))
    case '$mod':
      return arithmetic((a, b) => (b ? a % b : undefined))
    case '$shl':
    case '$sshl':
      return shift(true, '0')
    case '$shr':
      return shift(false, '0')
    case '$sshr':
      return shift(false, isSigned('A') ? input('A').at(-1)! : '0')
    case '$shift':
      return shift(false, '0')
    case '$shiftx':
      return shift(false, 'x')
    case '$mux':
    case '$pmux': {
      const a = input('A')
      const choices = selected(input('S')).map((n) =>
        n ? input('B').slice((n - 1) * a.length, n * a.length) : a,
      )
      return choices
        .slice(1)
        .reduce((a, b) => map2(a, b, (one, other) => (one === other ? one : 'x')), choices[0])
    }
    case '$bmux': {
      if (!known(input('S'))) return unknown
      const at = Number(number(input('S'))) * width
      return input('A').slice(at, at + width)
    }
    default:
      return unknown
  }
}

/** Which inputs a multiplexer may pass on: 0 for A, then the parts of B. */
export function selected(select: string): number[] {
  const at = select.indexOf('1')
  if (at >= 0) return [at + 1]
  return [0, ...Array.from(select, (bit, i) => (bit === '0' ? 0 : i + 1)).filter(Boolean)]
}
/** What drives each bit of a module, once for all moments. */
export class Netlist {
  readonly names = new Map<Bit, { name: string; index: number; size: number }[]>()
  readonly drivers = new Map<Bit, Driver>()
  readonly module: Module
  constructor(module: Module, modules: Module[]) {
    this.module = module
    for (const { name, bits } of module.nets)
      bits.forEach((bit, index) => {
        const entry = { name, index, size: bits.length }
        const list = this.names.get(bit)
        if (list) list.push(entry)
        else this.names.set(bit, [entry])
      })
    for (const cell of module.cells) {
      const inside = modules.find((m) => m.id === cell.type)
      for (const port of cell.ports) {
        const direction =
          port.direction ?? inside?.ports.find((other) => other.name === port.name)?.direction
        if (direction === 'output')
          port.bits.forEach((bit, index) => this.drivers.set(bit, { cell, port: port.name, index }))
      }
    }
  }
  /** What all the module's wires are at the moment that `lookup` reads. */
  at(lookup: Lookup) {
    return new State(this, lookup)
  }
}

export class State {
  private values: Map<Bit, string>
  private signals = new Map<string, string | undefined>()
  private netlist: Netlist
  private lookup: Lookup
  /** `given` has bits that are known already. */
  constructor(netlist: Netlist, lookup: Lookup, given?: Map<Bit, string>) {
    this.netlist = netlist
    this.values = new Map(given)
    this.lookup = lookup
  }
  /** A recorded signal, lowest bit first. */
  private signal(name: string) {
    if (!this.signals.has(name)) {
      const value = this.lookup(name)
      this.signals.set(name, value && [...value].reverse().join(''))
    }
    return this.signals.get(name)
  }
  bit(bit: Bit): string {
    if (typeof bit === 'string') return bit === '0' || bit === '1' ? bit : 'x'
    const before = this.values.get(bit)
    if (before) return before
    // A loop has no value until it is known.
    this.values.set(bit, 'x')
    const value = this.find(bit)
    this.values.set(bit, value)
    return value
  }
  read = (bits: Bit[]) => bits.map((bit) => this.bit(bit)).join('')
  private find(bit: Bit): string {
    for (const { name, index } of this.netlist.names.get(bit) ?? []) {
      const value = this.signal(name)?.[index]
      if (value !== undefined) return value === 'z' ? 'x' : value
    }
    const driver = this.netlist.drivers.get(bit)
    if (!driver) return 'x'
    const { cell, port, index } = driver
    if (!builtin(cell.type)) return this.signal(cell.name + '.' + port)?.[index] ?? 'x'
    if (isRegister(cell.type) || cell.type.startsWith('$mem')) return 'x'
    const out = cell.ports.find((p) => p.name === port)!.bits
    const value = compute(cell, (name) => this.read(portBits(cell, name)), out.length)
    out.forEach((other, i) => this.values.set(other, value[i] ?? 'x'))
    return value[index] ?? 'x'
  }
}

export const portBits = (cell: Cell, name: string) =>
  cell.ports.find((port) => port.name === name)?.bits ?? []
