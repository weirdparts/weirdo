import type { Module, Report } from '../circuit/report'
import { isClock } from '../verilog/files.ts'

/** A signal that the recorder can reach, named as in `weird.toml`. */
export type Choice = { name: string; range: string; width: number }

const plain = (name: string) => /^[a-z_][\w$]*$/i.test(name)

/** The signals of the project's modules by instance, and the pins of the library's cores. */
export function choices({ modules, pins }: Pick<Report, 'modules' | 'pins'>) {
  const groups: { name: string; library: boolean; signals: Choice[] }[] = []
  const add = (path: string, module: Module) => {
    const signals = module.nets
      .filter((net) => plain(net.name) && !isClock(net.name))
      .map((net) => ({ name: path + '.' + net.name, range: net.range, width: net.bits.length }))
      .sort((a, b) => a.name.localeCompare(b.name, 'en', { numeric: true }))
    if (signals.length) groups.push({ name: path, library: false, signals })
    for (const cell of module.cells) {
      const inside = modules.find((m) => m.id === cell.type)
      if (inside?.at && plain(cell.name)) add(path + '.' + cell.name, inside)
    }
  }
  for (const { name, type } of modules.find((m) => m.id === 'top')?.cells ?? []) {
    const core = name.replace(/^core_/, '')
    const module = modules.find((m) => m.id === type)
    if (module?.at) add(core, module)
    else {
      const signals = pins
        .filter((pin) => pin.signal.startsWith(core + '.'))
        .map((pin) => ({ name: pin.signal, range: '', width: 1 }))
      if (signals.length) groups.push({ name: core, library: true, signals })
    }
  }
  return groups
}

/** The signals that the IDE could set: not the clock and the bus, which the processor drives. */
export const settable = (report: Pick<Report, 'modules' | 'pins'>) =>
  choices(report)
    .map(({ name, library, signals }) => ({
      name,
      signals: signals.filter((signal) =>
        library
          ? report.pins.every((pin) => pin.signal !== signal.name || pin.direction !== 'output')
          : !/\.bus_(we|re|addr|wdata)$/.test(signal.name),
      ),
    }))
    .filter(({ signals }) => signals.length)

/** The first `bits` of a signal, from its lowest one. */
export function lowest({ name, range, width }: Choice, bits: number) {
  if (width <= bits) return name + range
  const [left, right] = range.slice(1, -1).split(':').map(Number)
  const end = left > right ? right + bits - 1 : right - bits + 1
  return `${name}[${end}${bits > 1 ? ':' + right : ''}]`
}

/** How many bits a name with a range such as `[7:0]` has. */
export function widthOf(name: string) {
  const [, from, to = from] = name.match(/\[(\d+)(?::(\d+))?\]$/) ?? ['', '0']
  return Math.abs(+from - +to) + 1
}
