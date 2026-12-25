import type { Run } from '../moment/store'
import { viewed } from '../moment/scopes.ts'
import type { Signal } from '../simulation/vcd'
import type { Module, Place, Report } from './report'

export type ChipCell = {
  x: number
  y: number
  z: number
  kind: 'logic' | 'memory' | 'pin' | 'processor'
  signal: string | null
  /** Without a signal of its own, the one that it helps to make. */
  helps: string | null
  register: boolean
  at: Place | null
  slack: number | null
}
export type ChipWire = {
  signal: string | null
  from: number
  to: { cell: number; ns: number; slack: number | null }[]
  route: [number, number, number, number][]
}
export type ChipSignal = {
  module: string
  name: string
  signal: string
  at: Place | null
  slack: number
}
export type Chip = { cells: ChipCell[]; wires: ChipWire[]; signals: ChipSignal[] }

/** The FPGA of the AG32: 132 tiles of logic beside its processor, and four memories. */
export const columns = 23
export const rows = 14
export const memory = 13
export const isLogic = (x: number, y: number) =>
  y >= 1 && ((x >= 1 && x <= 12 && y <= 4) || (x >= 14 && x <= 20 && y <= 12))

/** Where the parts of a signal such as `part.count[3]` are. */
export function split(signal: string) {
  const [, path, bit] = signal.match(/^(.*?)(?:\[(\d+)\])?$/)!
  const dot = path.lastIndexOf('.')
  return {
    inside: path.slice(0, Math.max(0, dot)),
    name: path.slice(dot + 1),
    bit: bit === undefined ? undefined : +bit,
  }
}

/** Parts that get a color. The others share one. */
const most = 4

/** Which part of the circuit each cell belongs to, with the largest parts first. */
export function partsOf(cells: ChipCell[]) {
  const ways = cells.map(({ kind, signal, helps }) => {
    const own = signal ?? helps
    if (kind === 'pin' || !own) return []
    if (/^bus_/.test(own)) return ['processor bus']
    return split(own).inside.split('.').filter(Boolean)
  })
  const cores = new Set(ways.map(([core]) => core).filter(Boolean))
  // One core alone is shown by the modules in it.
  const depth = cores.size > 1 ? 1 : 2
  const names = ways.map((way) => way.slice(0, depth).join('.'))
  const counts = new Map<string, number>()
  for (const name of names) if (name) counts.set(name, (counts.get(name) ?? 0) + 1)
  const parts = [...counts]
    .map(([name, cells]) => ({ name, cells }))
    .sort((a, b) => b.cells - a.cells || a.name.localeCompare(b.name))
  const place = new Map(parts.slice(0, most).map(({ name }, i) => [name, i]))
  return {
    parts: parts.slice(0, most),
    others: parts.slice(most).reduce((sum, { cells }) => sum + cells, 0),
    of: names.map((name) => place.get(name) ?? -1),
  }
}

/** The wires and cells that the slowest path goes through. */
export function slowest({ wires }: Chip) {
  const slacks = wires.flatMap(({ to }) => to.flatMap(({ slack }) => slack ?? []))
  const least = slacks.reduce((a, b) => Math.min(a, b), Infinity)
  const cells = new Set<number>()
  const branches: { wire: number; branch: number }[] = []
  wires.forEach(({ from, to }, wire) =>
    to.forEach(({ cell, slack }, branch) => {
      if (slack === null || slack > least + 0.002) return
      cells.add(from).add(cell)
      branches.push({ wire, branch })
    }),
  )
  return { least, cells, branches }
}

/** The steps between tiles from a wire's start to one of its ends. */
export function routeTo(route: ChipWire['route'], from: ChipCell, to: ChipCell) {
  const before = new Map(route.map((step) => [step[2] + ',' + step[3], step]))
  const steps: ChipWire['route'] = []
  let at = to.x + ',' + to.y
  while (at !== from.x + ',' + from.y) {
    const step = before.get(at)
    if (!step || steps.includes(step)) break
    steps.unshift(step)
    at = step[0] + ',' + step[1]
  }
  return steps
}

/** The module that an instance such as `part.half` is of, by its names in the circuit. */
function moduleAt(modules: Module[], way: string[]) {
  let module = modules.find((m) => m.id === 'top')
  for (const name of way) {
    const cell = module?.cells.find((c) => c.name === name)
    module = cell && modules.find((m) => m.id === cell.type)
  }
  return module
}

/** Where each cell's bit is in the waves of a run. */
export function recorded(report: Report, run: Run) {
  const instances = new Map<string, { signals: Map<string, Signal>; module: Module } | undefined>()
  function instance(inside: string) {
    if (!instances.has(inside)) {
      const way = inside.split('.')
      const names = ['core_' + way[0], ...way.slice(1)]
      const module = moduleAt(report.modules, names)
      const found =
        module &&
        viewed(
          run.instances,
          [{ instance: 'top' }, ...names.map((instance) => ({ instance }))],
          module.name,
        )
      instances.set(inside, found && { signals: found.signals, module })
    }
    return instances.get(inside)
  }
  return report.chip!.cells.map(({ signal }) => {
    if (!signal || signal.includes(' ')) return
    const { inside, name, bit } = split(signal)
    const found = instance(inside)
    const own = found?.signals.get(name)
    if (!own || own.kind === 'real') return
    const range =
      own.name.match(/\[(\d+):(\d+)\]/) ??
      found!.module.nets.find((n) => n.name === name)?.range.match(/\[(\d+):(\d+)\]/)
    const at = range && bit !== undefined ? Math.abs(+range[1] - bit) : 0
    return at < own.width ? { signal: own, at } : undefined
  })
}
