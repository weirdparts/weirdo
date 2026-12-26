import { Netlist } from '../circuit/evaluate.ts'
import type { Bit, Place, Report } from '../circuit/report'
import { why } from '../circuit/why.ts'
import { bits, changeAt, type Waves } from '../simulation/vcd.ts'
import { isClock } from '../verilog/files.ts'
import { lookup, netlistOf, type Instance } from './scopes.ts'

export type Cause = { path: string; name: string; value: string; time: number }
export type Explanation = {
  /** When the signal got the value that it has at the cursor. */
  time: number
  causes: Cause[]
  at?: Place | null
  /** A reason without other signals. */
  note?: string
  /** The wires that carried it, when, and the instance they are in. */
  through?: { instance: string; time: number; bits: Set<Bit> }
}

const netlists = new WeakMap<object, Netlist>()
export function netlist(report: Report, module: Report['modules'][number]) {
  let made = netlists.get(module)
  if (!made) netlists.set(module, (made = new Netlist(module, report.modules)))
  return made
}

/** Why a signal in the waves has the value it has at a time. */
export function explain(
  waves: Waves,
  all: Map<string, Instance>,
  report: Report,
  path: string,
  time: number,
): Explanation | undefined {
  let instance = all.get(path.slice(0, path.lastIndexOf('.')))
  const name = path.slice(path.lastIndexOf('.') + 1)
  const signal = instance?.signals.get(name)
  if (!instance || !signal) return
  const change = changeAt(signal, time)
  if (change < 0) return
  const since = signal.times[change]
  if (!since) return { time: 0, causes: [], note: 'It starts with this value.' }
  const outside = { time: since, causes: [], note: 'The testbench set it.' }

  let module = netlistOf(report, instance.module)
  if (!module)
    // The testbench has no netlist, but an output of an instance has the same recording.
    for (const inner of all.values()) {
      const port = [...inner.signals.values()].find((s) => s.times === signal.times)
      const from = port && netlistOf(report, inner.module)
      if (!from?.ports.some((p) => p.direction === 'output' && port!.path.endsWith('.' + p.name)))
        continue
      const { path } = port!
      const value = bits(waves, signal, change)
      const cause = { path, name: path.slice(instance.path.length + 1), value, time: since }
      return { time: since, causes: [cause], note: 'It is connected to' }
    }
  let wires = module?.nets.find((net) => net.name === name)?.bits
  while (module && wires) {
    const { path: scope } = instance
    const now = lookup(waves, instance, since, module)
    const before = lookup(waves, instance, since - 1, module)
    const reason = why(netlist(report, module), wires, now, before)
    if (reason) {
      const [read, time] = reason.clocked ? [before, since - 1] : [now, since]
      const causes = reason.causes
        .filter((cause) => !isClock(cause))
        .map((name) => ({ path: scope + '.' + name, name, value: read(name) ?? '', time }))
      const through = { instance: scope, time, bits: reason.through }
      return { time: since, causes, at: reason.at, through }
    }

    // An input gets its value outside, from the module that has the instance.
    const inside: Bit[] = wires
    const port = module.ports.find((p) => p.direction !== 'output' && p.bits.includes(inside[0]))
    const { parent }: Instance = instance
    if (!parent) {
      const pin = report.pins.find((p) => p.signal === scope + '.' + port?.name)
      const note = pin ? `It comes from pin ${pin.pin}.` : 'It comes from outside of the circuit.'
      return { ...outside, note }
    }
    module = netlistOf(report, parent.module)
    const connected = module?.cells
      .find((cell) => cell.name === scope.slice(parent.path.length + 1))
      ?.ports.find((p) => p.name === port?.name)?.bits
    if (!module || !port || !connected) return outside
    wires = inside.map((bit) => connected[port.bits.indexOf(bit)])
    instance = parent
    const names = netlist(report, module).names.get(wires[0])
    const whole = names?.find((n) => n.size === inside.length && parent.signals.has(n.name))
    if (whole) {
      const { name } = whole
      const value = lookup(waves, parent, since, module)(name) ?? ''
      const cause = { path: parent.path + '.' + name, name, value, time: since }
      return { time: since, causes: [cause], note: 'It is connected to' }
    }
  }
  return outside
}
