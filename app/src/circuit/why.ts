import {
  builtin,
  isRegister,
  portBits,
  selected,
  type Lookup,
  type Netlist,
  type State,
} from './evaluate.ts'
import type { Bit, Place } from './report'

export type Reason = {
  /** The signals that decided the value. One of an instance has a dot, such as `lane.busy`. */
  causes: string[]
  /** The line that did it. */
  at: Place | null
  /** It changed at a clock edge, from what the causes were just before. */
  clocked: boolean
  /** The wires on the way from the causes. */
  through: Set<Bit>
}

/**
 * Why some bits got their value: follows the wires back, through only the branch
 * that each multiplexer took and the inputs that decided each gate.
 * Returns undefined for bits that come from outside of the module.
 */
export function why(
  netlist: Netlist,
  bits: Bit[],
  now: Lookup,
  before: Lookup,
): Reason | undefined {
  const later = netlist.at(now)
  const state = netlist.at(before)
  const changed = bits.filter((bit) => later.bit(bit) !== state.bit(bit))
  const conditions = new Set<string>()
  const data = new Set<string>()
  const seen = new Set<Bit>()
  const through = new Set<Bit>()
  let at: Place | null = null
  let clocked = false

  function follow(state: State, bits: Bit[], into: Set<string>) {
    for (const bit of bits) {
      if (typeof bit === 'string' || seen.has(bit)) continue
      seen.add(bit)
      const driver = netlist.drivers.get(bit)
      const whole = driver && portBits(driver.cell, driver.port).length
      // One bit can have several names. Prefer the one that the others share,
      // then the one of the register or gate that it comes from.
      const shared = ({ name }: { name: string }) =>
        bits.filter((other) => netlist.names.get(other)?.some((n) => n.name === name)).length
      const names = (netlist.names.get(bit) ?? []).toSorted(
        (a, b) =>
          shared(b) - shared(a) || +(b.size === whole) - +(a.size === whole) || a.size - b.size,
      )
      const recorded = names.find((n) => now(n.name) !== undefined)
      const inside = driver && !builtin(driver.cell.type)
      if (recorded) into.add(recorded.name)
      else if (inside) into.add(driver.cell.name + '.' + driver.port)
      else if (driver && !isRegister(driver.cell.type)) trace(state, bit, into)
      else if (names.length) into.add(names[0].name)
    }
  }
  /** Follow the inputs that decided one output bit of a cell. */
  function trace(state: State, bit: Bit, into: Set<string>) {
    const { cell, port, index } = netlist.drivers.get(bit)!
    const { type } = cell
    if (!builtin(type)) return void into.add(cell.name + '.' + port)
    const [a, b, s] = ['A', 'B', 'S'].map((name) => portBits(cell, name))
    const value = state.bit(bit)
    /** One input with this value is enough to decide the output. */
    const decided = (bits: Bit[], by: string) => {
      const one = bits.find((input) => state.bit(input) === by)
      follow(state, one === undefined ? bits : [one], into)
    }
    const same = (bits: Bit[]) => bits.slice(index, index + 1)
    if (type === '$mux' || type === '$pmux') {
      const select = state.read(s)
      const size = a.length
      const on = select.indexOf('1')
      follow(state, on < 0 ? s : [s[on]], conditions)
      at = cell.at ?? at
      for (const n of selected(select))
        follow(state, same(n ? b.slice((n - 1) * size, n * size) : a), into)
    } else if (type === '$and' || type === '$or') {
      decided([...same(a), ...same(b)], type === '$and' ? '0' : '1')
    } else if (/^\$(not|xor|xnor|pos)$/.test(type)) {
      follow(state, [...same(a), ...same(b)], into)
    } else if (type === '$reduce_and') decided(a, '0')
    else if (/^\$(reduce_or|reduce_bool|logic_not)$/.test(type)) decided(a, '1')
    else if (type === '$logic_and' || type === '$logic_or') {
      const by = type === '$logic_or'
      const sides = [a, b].filter((side) => state.read(side).includes('1') === by)
      if ((value === '1') === by && sides.length) decided(sides[0], '1')
      else for (const side of [a, b]) follow(state, side, into)
    } else if (type.startsWith('$mem')) {
      for (const input of cell.ports)
        if (/RD_(ADDR|EN)/.test(input.name)) follow(state, input.bits, into)
    } else for (const input of [a, b, s]) follow(state, input, into)
  }

  let found = false
  for (const bit of changed.length ? changed : bits) {
    const driver = netlist.drivers.get(bit)
    if (typeof bit === 'string' || !driver) continue
    found = true
    through.add(bit)
    const { cell, index } = driver
    if (!isRegister(cell.type)) {
      at ??= cell.at
      trace(later, bit, data)
      continue
    }
    clocked = true
    const active = (port: string, state: State) =>
      state.bit(portBits(cell, port)[0] ?? 'x') ===
      (cell.parameters?.[port + '_POLARITY'] === false ? '0' : '1')
    const reset = ['ARST', 'ALOAD'].find((port) => active(port, later))
    if (reset) {
      clocked = false
      follow(later, portBits(cell, reset), conditions)
      if (reset === 'ALOAD') follow(later, portBits(cell, 'AD').slice(index, index + 1), data)
    } else {
      if (portBits(cell, 'EN').length) follow(state, portBits(cell, 'EN'), conditions)
      const sync = active('SRST', state)
      if (sync) follow(state, portBits(cell, 'SRST'), conditions)
      else {
        const d = portBits(cell, 'D')[index]
        through.add(d)
        const names = netlist.names.get(d)
        const inner = netlist.drivers.get(d)
        // The value itself has a name only when the code gives it one.
        if (names || !inner || isRegister(inner.cell.type)) follow(state, [d], data)
        else trace(state, d, data)
      }
    }
    at ??= cell.at
  }
  if (!found) return
  return {
    causes: [...new Set([...conditions, ...data])],
    at,
    clocked,
    through: new Set([...through, ...seen]),
  }
}
