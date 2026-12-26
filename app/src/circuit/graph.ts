import { builtin } from './evaluate.ts'
import { isClock } from '../verilog/files.ts'
import type { Bit, Cell, Module, Place, Port } from './report'

export type Shape =
  | 'and'
  | 'or'
  | 'xor'
  | 'not'
  | 'mux'
  | 'register'
  | 'operator'
  | 'box'
  | 'port'
  | 'constant'
  | 'join'
export type Pin = {
  id: string
  side: 'left' | 'right' | 'bottom'
  x: number
  y: number
  label?: string
  /** Active when it is 0. */
  low?: boolean
}
export type Part = {
  id: string
  shape: Shape
  label: string
  /** What it is, in words. */
  title: string
  inverted?: boolean
  output?: boolean
  /** The edge that a register waits for. A latch has none. */
  edge?: 'rising' | 'falling'
  width: number
  height: number
  at: Place | null
  /** The module inside. */
  opens?: string
  /** The gate, register or instance that it draws. */
  cell?: Cell
  /** The bits of the signal that it is. */
  holds?: Bit[]
  pins: Pin[]
}
export type Wire = {
  id: string
  from: string
  to: string
  /** The bits it carries, lowest first. */
  carries: Bit[]
  bits: number
  label: string
}
export type Graph = { parts: Part[]; wires: Wire[] }

const gates: Record<string, [Shape, string, boolean?]> = {
  $and: ['and', 'And'],
  $logic_and: ['and', 'Both have a bit set'],
  $reduce_and: ['and', 'And of all bits'],
  $or: ['or', 'Or'],
  $logic_or: ['or', 'Either has a bit set'],
  $reduce_or: ['or', 'Or of all bits'],
  $reduce_bool: ['or', 'Any bit set'],
  $xor: ['xor', 'Exclusive or'],
  $reduce_xor: ['xor', 'Parity'],
  $xnor: ['xor', 'Exclusive nor', true],
  $reduce_xnor: ['xor', 'Inverted parity', true],
  $not: ['not', 'Not'],
  $logic_not: ['not', 'No bit set'],
}
const operators: Record<string, [string, string]> = {
  $add: ['+', 'Add'],
  $sub: ['−', 'Subtract'],
  $neg: ['−', 'Negate'],
  $pos: ['+', 'Copy'],
  $mul: ['×', 'Multiply'],
  $div: ['÷', 'Divide'],
  $mod: ['%', 'Remainder'],
  $pow: ['**', 'Power'],
  $eq: ['=', 'Equal'],
  $eqx: ['=', 'Equal'],
  $ne: ['≠', 'Not equal'],
  $nex: ['≠', 'Not equal'],
  $lt: ['<', 'Less than'],
  $le: ['≤', 'At most'],
  $gt: ['>', 'Greater than'],
  $ge: ['≥', 'At least'],
  $shl: ['<<', 'Shift left'],
  $sshl: ['<<', 'Shift left'],
  $shr: ['>>', 'Shift right'],
  $sshr: ['>>>', 'Shift right, keep the sign'],
  $shift: ['>>', 'Shift'],
  $shiftx: ['[ ]', 'Pick bits'],
  $bmux: ['[ ]', 'Pick bits'],
}
const registers = /^\$(a|s)?l?dff|^\$dffsr|^\$dlatch/

const text = (label: string) => Math.ceil(label.length * 7.3)
const range = (from: number, count: number) =>
  count === 1 ? `[${from}]` : `[${from + count - 1}:${from}]`

/** Bits as a number, lowest bit first. */
export function constant(bits: Bit[]) {
  const all = bits.every((bit) => bit === bits[0])
  if (all && (bits[0] !== '1' || bits.length === 1)) return String(bits[0])
  const digits = bits.toReversed().join('')
  if (!/^[01]+$/.test(digits)) return `${bits.length}'b${digits}`
  const value = BigInt('0b' + digits)
  return value < 1000n ? String(value) : `${bits.length}'h${value.toString(16)}`
}

type Source = { pin: string; index: number; bits: Bit[]; named: boolean }

/** The parts of one module and the wires between them. */
export function graph(module: Module, modules: Module[]): Graph {
  const parts: Part[] = []
  const wires: Wire[] = []
  const sources = new Map<Bit, Source>()
  const sinks: { pin: string; bits: Bit[] }[] = []

  const names = new Map<Bit, { name: string; index: number; size: number }[]>()
  for (const { name, bits } of module.nets)
    bits.forEach((bit, index) => {
      const list = names.get(bit)
      const entry = { name, index, size: bits.length }
      if (list) list.push(entry)
      else names.set(bit, [entry])
    })
  /** The signal that these bits are, or are a part of. */
  const name = (bits: Bit[]) => {
    const fits = (names.get(bits[0]) ?? []).filter((net) =>
      bits.every((bit, i) =>
        names.get(bit)?.some((other) => other.name === net.name && other.index === net.index + i),
      ),
    )
    const net = fits.sort((a, b) => a.size - b.size)[0]
    return net && net.name + (net.size === bits.length ? '' : range(net.index, bits.length))
  }

  // Every register has the clock. Drawing its wires would hide the others.
  const clocks = new Set<Bit>(module.nets.find((net) => isClock(net.name))?.bits)
  for (const cell of module.cells)
    if (builtin(cell.type))
      for (const port of cell.ports)
        if (/CLK$/.test(port.name))
          for (const bit of port.bits) if (typeof bit === 'number') clocks.add(bit)
  // One that is also a signal, such as an input of a gate, is drawn as one.
  const takesClock = ({ type }: Cell, port: Port) => /CLK$/.test(port.name) && builtin(type)
  const plain = new Set<Bit>()
  for (const cell of module.cells)
    if (builtin(cell.type))
      for (const port of cell.ports)
        if (port.direction !== 'output' && !takesClock(cell, port))
          for (const bit of port.bits) plain.add(bit)
  for (const port of module.ports)
    if (port.direction !== 'input') for (const bit of port.bits) plain.add(bit)
  const clocked = (bits: Bit[]) =>
    bits.length > 0 && bits.every((bit) => clocks.has(bit) && !plain.has(bit))

  function add(
    part: Omit<Part, 'pins'>,
    ports: (Omit<Pin, 'id'> & { bits: Bit[]; named?: boolean })[],
  ) {
    const pins = ports.map(({ bits, named = false, ...pin }, i) => {
      const id = part.id + '/' + i
      if (pin.side === 'right')
        bits.forEach((bit, index) => sources.set(bit, { pin: id, index, bits, named }))
      else sinks.push({ pin: id, bits })
      return { id, ...pin }
    })
    parts.push({ ...part, pins })
  }

  for (const port of module.ports) {
    if (clocked(port.bits)) continue
    const label = port.name + (port.bits.length > 1 ? range(0, port.bits.length) : '')
    const width = text(label) + 22
    const at = module.nets.find((net) => net.name === port.name)?.at ?? null
    const holds = port.bits
    const part = { shape: 'port' as const, label, width, height: 22, at, holds }
    if (port.direction !== 'output')
      add({ ...part, id: 'in ' + port.name, title: 'Input ' + port.name }, [
        { side: 'right', x: width, y: 11, bits: port.bits, named: true },
      ])
    if (port.direction !== 'input')
      add({ ...part, id: 'out ' + port.name, title: 'Output ' + port.name, output: true }, [
        { side: 'left', x: 0, y: 11, bits: port.bits },
      ])
  }

  module.cells.forEach((cell, index) => addCell(cell, 'cell ' + index))
  function addCell(cell: Cell, id: string) {
    const bits = (port: string) => cell.ports.find((p) => p.name === port)?.bits ?? []
    const { at, type } = cell
    const gate = gates[type]
    const operator = operators[type]
    if (gate || operator) {
      const [width, height] = operator ? [32, 32] : gate[0] === 'not' ? [30, 24] : [40, 32]
      const inputs = ['A', 'B', 'S'].map(bits).filter((b) => b.length)
      const title = gate?.[1] ?? operator[1]
      add(
        {
          id,
          shape: gate?.[0] ?? 'operator',
          label: operator?.[0] ?? '',
          title,
          inverted: gate?.[2],
          width,
          height,
          at,
          cell,
        },
        [
          ...inputs.map((b, i) => ({
            side: 'left' as const,
            x: 0,
            y: inputs.length === 1 ? height / 2 : height / 4 + (i * height) / 2,
            bits: b,
          })),
          { side: 'right', x: width, y: height / 2, bits: bits('Y') },
        ],
      )
      return
    }
    if (type === '$mux' || type === '$pmux') {
      const size = bits('Y').length
      const choices = [bits('A')]
      for (let i = 0; i < bits('B').length; i += size) choices.push(bits('B').slice(i, i + size))
      const height = choices.length * 20 + 12
      const title = 'Choose an input'
      add({ id, shape: 'mux', label: '', title, width: 28, height, at, cell }, [
        ...choices.map((b, i) => ({
          side: 'left' as const,
          x: 0,
          y: 16 + i * 20,
          label: type === '$mux' ? String(i) : i ? String(i - 1) : '–',
          bits: b,
        })),
        { side: 'bottom', x: 14, y: height - 5, bits: bits('S') },
        { side: 'right', x: 28, y: height / 2, bits: bits('Y') },
      ])
      return
    }
    if (registers.test(type)) {
      const label = name(bits('Q')) ?? ''
      const latch = type.startsWith('$dlatch')
      const inputs = cell.ports.filter((p) => p.direction === 'input' && p.name !== 'CLK')
      const low = (port: string) => cell.parameters?.[port + '_POLARITY'] === false
      const edge = latch ? undefined : low('CLK') ? 'falling' : 'rising'
      inputs.sort((a, b) => +(b.name === 'D') - +(a.name === 'D'))
      const width = Math.max(64, text(label) + 28)
      const height = 26 + inputs.length * 18
      const by = name(bits('CLK'))
      const size = bits('Q').length
      const title =
        (latch ? 'Latch' : 'Register') +
        (size > 1 ? `, ${size} bits` : '') +
        (by && !isClock(by) ? ', clocked by ' + by : '') +
        (edge === 'falling' ? ', on the falling edge' : '')
      const holds = bits('Q')
      add({ id, shape: 'register', label, title, width, height, at, cell, holds, edge }, [
        ...inputs.map((port, i) => ({
          side: 'left' as const,
          x: 0,
          y: 28 + i * 18,
          label: port.name === 'D' ? '' : port.name.toLowerCase(),
          low: low(port.name),
          bits: port.bits,
        })),
        { side: 'right', x: width, y: 28, bits: bits('Q'), named: true },
      ])
      return
    }
    const memory = type.startsWith('$mem')
    const inside = modules.find((m) => m.id === type)
    const kind = memory ? 'memory' : (inside?.name ?? type)
    const shown = cell.ports.filter(
      (p) =>
        p.bits.length &&
        !clocked(p.bits) &&
        (!memory ||
          /ADDR|DATA|WR_EN/.test(p.name) ||
          (/EN$|RST$/.test(p.name) && p.bits.some((bit) => typeof bit === 'number'))),
    )
    const direction = (p: Port) =>
      p.direction ?? inside?.ports.find((other) => other.name === p.name)?.direction
    const right = shown.filter((p) => direction(p) === 'output')
    const left = shown.filter((p) => direction(p) !== 'output')
    const title = memory ? 'Memory' : inside ? 'Module ' + kind : kind
    const label = cell.name.startsWith('$') ? kind : cell.name.replace(/^\\/, '')
    const longest = (list: Port[]) => Math.max(0, ...list.map((p) => text(p.name)))
    const width = Math.max(text(label) + 24, longest(left) + longest(right) + 36, 80)
    const row = (p: Port, i: number) => ({
      y: 38 + i * 18,
      label: memory ? p.name.toLowerCase().replace('_', ' ') : p.name,
      bits: p.bits,
    })
    add(
      {
        id,
        shape: 'box',
        label,
        title,
        width,
        height: 34 + Math.max(left.length, right.length, 1) * 18,
        at,
        opens: inside?.id,
      },
      [
        ...left.map((p, i) => ({ side: 'left' as const, x: 0, ...row(p, i) })),
        ...right.map((p, i) => ({
          side: 'right' as const,
          x: width,
          ...row(p, i),
          named: false,
        })),
      ],
    )
  }

  const joins = new Map<string, string>()
  function wire(to: string, from: string, carries: Bit[], label = '', bits = carries.length) {
    wires.push({ id: 'wire ' + wires.length, from, to, carries, bits, label })
  }
  /** Connect one run of bits that come from the same place. */
  function connect(to: string, bits: Bit[]) {
    if (typeof bits[0] === 'string') {
      const label = constant(bits)
      const id = 'constant ' + parts.length
      const width = text(label) + 6
      const pin = { id: id + '/0', side: 'right' as const, x: width, y: 8 }
      parts.push({
        id,
        shape: 'constant',
        label,
        title: 'Constant ' + label,
        width,
        height: 16,
        at: null,
        pins: [pin],
      })
      return wire(to, pin.id, bits)
    }
    const source = sources.get(bits[0])
    if (!source) return
    const whole = bits.length === source.bits.length
    const size = new Set(bits).size
    const label = whole && source.named ? '' : (name(size === 1 ? [bits[0]] : bits) ?? '')
    wire(to, source.pin, bits, label || (whole ? '' : range(source.index, size)), size)
  }
  function runs(bits: Bit[]) {
    const out: Bit[][] = []
    for (const bit of bits) {
      const last = out.at(-1)
      const before = last?.at(-1)
      const [a, b] = [sources.get(before!), sources.get(bit)]
      const joined =
        last &&
        (typeof bit === 'string'
          ? typeof before === 'string'
          : bit === before
            ? last.every((other) => other === bit)
            : a && b && a.pin === b.pin && b.index === a.index + 1 && last[0] !== last[1])
      if (joined) last.push(bit)
      else out.push([bit])
    }
    return out
  }
  for (const { pin, bits } of sinks) {
    if (clocked(bits)) continue
    const segments = runs(bits)
    if (segments.length < 2) {
      if (segments.length) connect(pin, segments[0])
      continue
    }
    const key = bits.join()
    let from = joins.get(key)
    if (!from) {
      const id = 'join ' + joins.size
      joins.set(key, (from = id + '/out'))
      const height = segments.length * 16
      let low = 0
      const inputs = segments.map((segment, i) => {
        const label = range(low, segment.length)
        low += segment.length
        // The highest bits are at the top, as in {high, low}.
        return { id: id + '/' + i, side: 'left' as const, x: 0, y: height - 8 - i * 16, label }
      })
      parts.push({
        id,
        shape: 'join',
        label: '',
        title:
          'Join ' +
          inputs
            .toReversed()
            .map((p) => p.label)
            .join(' '),
        width: 6,
        height,
        at: null,
        pins: [...inputs, { id: from, side: 'right', x: 6, y: height / 2 }],
      })
      segments.forEach((segment, i) => connect(inputs[i].id, segment))
    }
    wire(pin, from, bits)
  }
  // A signal that nothing uses says nothing about the others.
  const used = new Set(wires.flatMap((w) => [w.from, w.to]))
  return {
    parts: parts.filter(
      (part) => part.shape !== 'port' || part.pins.some((pin) => used.has(pin.id)),
    ),
    wires,
  }
}
