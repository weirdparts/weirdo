import type { Module as Netlist, Report } from '../circuit/report'
import type { Lookup } from '../circuit/evaluate.ts'
import { bits, changeAt, type Scope, type Signal, type Waves } from '../simulation/vcd.ts'
import { isVerilog } from '../verilog/files.ts'
import { parseFile } from '../verilog/parse.ts'
import type { Files } from '../workspace'

/** A module instance in the waves. */
export type Instance = {
  path: string
  /** Its module's name in the Verilog. */
  module: string
  scope: Scope
  signals: Map<string, Signal>
  parent?: Instance
}

/** The module of each core, from `weird.toml`. */
export function coreModules(manifest: string) {
  const cores = new Map<string, string>()
  let core = ''
  for (const line of manifest.split('\n')) {
    const header = line.match(/^\s*\[(.*)\]/)
    if (header) core = header[1].match(/\.fabric\.cores\.([\w-]+)$/)?.[1] ?? ''
    const module = line.match(/^\s*module\s*=\s*["']([^"']+)["']/)
    if (core && module) cores.set(core, module[1])
  }
  return cores
}

/** Find which module each scope of the waves is an instance of. */
export function instances(waves: Waves, files: Files): Map<string, Instance> {
  const modules = new Map(
    Object.keys(files)
      .filter(isVerilog)
      .flatMap((path) => parseFile(path, files[path]).modules.map((m) => [m.name, m] as const)),
  )
  const cores = coreModules(files['weird.toml'] ?? '')
  const found = new Map<string, Instance>()
  function add(scope: Scope, name: string, parent?: Instance) {
    const signals = new Map(scope.signals.map((s) => [s.path.slice(scope.path.length + 1), s]))
    const instance = { path: scope.path, module: name, scope, signals, parent }
    found.set(scope.path, instance)
    inside(scope, name, instance)
  }
  function inside(scope: Scope, name: string, parent: Instance) {
    for (const child of scope.scopes) {
      const item = modules
        .get(name)
        ?.items.find((i) => i.kind === 'instance' && i.name === child.name.replace(/\[.*/, ''))
      if (item?.of) add(child, item.of, parent)
      // A generate block, with instances of the same module's text.
      else inside(child, name, parent)
    }
  }
  for (const scope of waves.scopes) {
    const name = modules.has(scope.name) ? scope.name : cores.get(scope.name)
    if (name) add(scope, name)
  }
  return found
}

/** The instance to show for a module, near the signal that is selected. */
export function instanceOf(all: Map<string, Instance>, module: string, near = '') {
  let best: Instance | undefined
  let score = -1
  for (const instance of all.values()) {
    if (instance.module !== module) continue
    let common = 0
    while (common < near.length && instance.path[common] === near[common]) common++
    if (common > score) [best, score] = [instance, common]
  }
  return best
}

const ends = (range: string) => range.slice(1, -1).split(':').map(Number)

/** Read an instance's signals at a time, as wide as its netlist has them. */
export function lookup(
  waves: Waves,
  { signals, scope }: Instance,
  time: number,
  netlist?: Netlist,
): Lookup {
  return (name) => {
    const dot = name.lastIndexOf('.')
    const inner = dot < 0 ? undefined : scope.scopes.find((s) => s.name === name.slice(0, dot))
    const signal = inner
      ? inner.signals.find((s) => s.path === scope.path + '.' + name)
      : signals.get(name)
    if (!signal || signal.kind === 'real') return
    const value = bits(waves, signal, changeAt(signal, time))
    const net = netlist?.nets.find((n) => n.name === name)
    if (!net || net.bits.length === signal.width) return value
    // The board recorded only some of the bits.
    const recorded = signal.name.match(/\[.*\]/)?.[0]
    if (!recorded || !net.range) return
    const [left] = ends(recorded)
    const [first] = ends(net.range)
    const before = Math.abs(first - left)
    return ('x'.repeat(before) + value).padEnd(net.bits.length, 'x')
  }
}

/** The part of the circuit that a module's instance is made of. */
export const netlistOf = (report: Pick<Report, 'modules'> | undefined, module: string) =>
  report?.modules.find((m) => m.name === module && m.at)

/** The moments when something can happen: clock edges, or the samples of a capture. */
export function ticks(waves: Waves, step?: number): Float64Array {
  if (step) return Float64Array.from({ length: Math.ceil(waves.end / step) }, (_, i) => i * step)
  let clock: Signal | undefined
  const find = (scope: Scope) => {
    for (const signal of scope.signals)
      if (/^(clk|clock)$/i.test(signal.name) && signal.width === 1) clock ??= signal
    scope.scopes.forEach(find)
  }
  waves.scopes.forEach(find)
  if (clock && clock.times.length > 2)
    return clock.times.filter((_, i) => waves.bytes[clock!.values[i]] === 49)
  const times = new Set<number>()
  const collect = (scope: Scope) => {
    for (const { times: own } of scope.signals) for (const time of own) times.add(time)
    scope.scopes.forEach(collect)
  }
  waves.scopes.forEach(collect)
  return Float64Array.from(times).sort()
}

/** The index of the last tick at or before a time, or -1. */
export function tickAt(all: Float64Array, time: number) {
  let low = 0
  let high = all.length
  while (low < high) {
    const middle = (low + high) >> 1
    if (all[middle] <= time) low = middle + 1
    else high = middle
  }
  return low - 1
}

/** The instance in the waves that the schematic shows, by its names in the circuit. */
export function viewed(
  all: Map<string, Instance>,
  way: { instance: string }[],
  module: string,
  near?: string,
) {
  const names = way.slice(1).map(({ instance }) => instance.replace(/^core_/, ''))
  if (!names.length) return
  const exact = all.get(names.join('.'))
  if (exact?.module === module) return exact
  // In a simulation, the testbench chose the name of the core.
  const inner = names.slice(1).join('.')
  const fits = new Map([...all].filter(([path]) => !inner || path.endsWith('.' + inner)))
  return instanceOf(fits, module, near)
}

/** Read the outputs of the cores, for the generated module that connects them. */
export function circuitLookup(
  waves: Waves,
  all: Map<string, Instance>,
  report: Pick<Report, 'modules'>,
  top: Netlist,
  time: number,
): Lookup {
  return (name) => {
    const dot = name.lastIndexOf('.')
    const cell = top.cells.find((c) => c.name === name.slice(0, dot))
    const module = cell && report.modules.find((m) => m.id === cell.type)
    const instance = module && viewed(all, [{ instance: '' }, { instance: cell.name }], module.name)
    return instance && lookup(waves, instance, time, module)(name.slice(dot + 1))
  }
}
