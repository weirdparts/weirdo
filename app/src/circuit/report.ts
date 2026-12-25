import type { Files, Workspace } from '../workspace'
import { resolveBoard } from '../boards'
import { circuit, explainCircuit, loadCli, reportCircuit } from '../cli'
import { command, desktop } from '../desktop/bridge'
import { drawDesign, inspectCircuit } from '../fabric/build'
import { isBench, isCircuit, isPython } from '../verilog/files'
import type { Chip } from './chip'

export type Place = { path: string; line: number; column: number }
/** A wire's number, or a constant 0, 1, x or z. */
export type Bit = number | string
export type Port = { name: string; direction: 'input' | 'output' | 'inout' | null; bits: Bit[] }
export type Cell = {
  name: string
  type: string
  at: Place | null
  ports: Port[]
  /** How a gate or register reads its inputs, such as whether `A_SIGNED`. */
  parameters?: Record<string, boolean>
  /** What an asynchronous reset sets a register to, highest bit first. */
  reset?: string
}
/** `range` is empty for one bit, else such as `[7:0]`. */
export type Net = {
  name: string
  bits: Bit[]
  range: string
  at: Place | null
  /** What it starts with, highest bit first. */
  init?: string
}
export type Module = {
  id: string
  name: string
  at: Place | null
  ports: Port[]
  cells: Cell[]
  nets: Net[]
}
export type Step = { signal: string | null; at: Place | null; levels: number; ns: number }
export type Warning = {
  at: Place
  name: string
  module: string
  clock: string
  message: string
  /** The ready-made block that fixes it. */
  block: string
}
export type Report = {
  pins: { pin: string; direction: string; signal: string; at: Place | null }[]
  space: { name: string; used: number; total: number }[]
  clocks: { name: string; mhz: number; target: number }[]
  path: {
    ns: number
    logic: number
    routing: number
    steps: Step[]
    /** The registers at its ends. */
    from: string | null
    to: string | null
    to_at: Place | null
  } | null
  /** The timing rules, and why one does nothing. */
  rules: { from: string | null; to: string; clocks: number | null; problem: string | null }[]
  /** Signals that a register can catch while they change. */
  warnings: Warning[]
  modules: Module[]
  /** Where it sits on the FPGA, once it is built. */
  chip?: Chip | null
  /** The browser has this circuit ready and does not build it, so it has no speed. */
  packaged: boolean
}

const inCircuit = (path: string) =>
  ((/^fabric\//.test(path) || isCircuit(path)) && !isBench(path) && !isPython(path)) ||
  path === 'weird.toml' ||
  path.startsWith('boards/')
/** Whether both have the same circuit. Pass `benches` to compare the testbenches too. */
export function sameCircuit(a: Files, b: Files, benches = false) {
  const part = (path: string) => inCircuit(path) || (benches && (isBench(path) || isPython(path)))
  return [...new Set([...Object.keys(a), ...Object.keys(b)])]
    .filter(part)
    .every((path) => a[path] === b[path])
}

/**
 * Describe the project's circuit with the FPGA tools of the browser or the desktop CLI.
 * The browser has the schematic before the rest, and passes it to `drawn`.
 */
export async function loadReport(
  ws: Workspace,
  log: (line: string) => void,
  drawn: (report: Report) => void,
): Promise<Report> {
  if (desktop) return command<Report>('circuit', { id: ws.id })
  return (await inspect(ws, log, drawn)).report
}

/** The browser's `weirdo circuit`. */
export async function inspect(
  ws: Workspace,
  log: (line: string) => void,
  drawn?: (report: Report) => void,
) {
  return withDesign(ws, async ({ files, pcf, request, schematic, synthesis }, report) => {
    const partial = (netlist: string) => drawn?.(report(drawing(netlist)).report)
    return report(await inspectCircuit({ files, pcf, request }, schematic, synthesis, log, partial))
  })
}

/** What the browser reads from the project's circuit in a moment. */
export async function draw(ws: Workspace) {
  return withDesign(ws, async (design, report) => {
    const { pins, modules, warnings } = report(
      drawing(await drawDesign(design, design.schematic, () => {})),
    ).report
    return { pins, modules, warnings }
  })
}
const drawing = (netlist: string) => ({ netlist, mapped: 'null', log: '', layout: '' })

type Read = (results: { netlist: string; mapped: string; log: string; layout: string }) => {
  text: string
  report: Report
}
async function withDesign<T>(
  ws: Workspace,
  work: (design: NonNullable<ReturnType<typeof circuit>['circuit']>, read: Read) => Promise<T>,
) {
  await loadCli()
  const board = resolveBoard(ws)
  const design = circuit(board, ws.files).circuit
  if (!design) throw Error('This project has no circuit.')
  try {
    return await work(design, (results) => reportCircuit(board, ws.files, results))
  } catch (error) {
    throw Error(explainCircuit(board, ws.files, error as Error) ?? (error as Error).message)
  }
}
