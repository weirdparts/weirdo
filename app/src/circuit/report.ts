import type { Files, Workspace } from '../workspace'
import { resolveBoard } from '../boards'
import { circuit, explainCircuit, loadCli, reportCircuit } from '../cli'
import { command, desktop } from '../desktop/bridge'
import { inspectCircuit } from '../fabric/build'
import { isVerilog } from '../verilog/files'

export type Place = { path: string; line: number; column: number }
/** A wire's number, or a constant 0, 1, x or z. */
export type Bit = number | string
export type Port = { name: string; direction: 'input' | 'output' | 'inout' | null; bits: Bit[] }
export type Cell = {
  name: string
  type: string
  at: Place | null
  ports: Port[]
  /** How a gate or register reads its inputs, such as `A_SIGNED`. */
  parameters?: Record<string, string>
}
/** `range` is empty for one bit, else such as `[7:0]`. */
export type Net = { name: string; bits: Bit[]; range: string; at: Place | null }
export type Module = {
  id: string
  name: string
  at: Place | null
  ports: Port[]
  cells: Cell[]
  nets: Net[]
}
export type Step = { signal: string | null; at: Place | null; levels: number; ns: number }
export type Report = {
  pins: { pin: string; direction: string; signal: string; at: Place | null }[]
  space: { name: string; used: number; total: number }[]
  clocks: { name: string; mhz: number; target: number }[]
  path: {
    ns: number
    logic: number
    routing: number
    steps: Step[]
    to: string | null
    to_at: Place | null
  } | null
  modules: Module[]
  /** The browser has this circuit ready and does not build it, so it has no speed. */
  packaged: boolean
}

/** Whether both have the same circuit. */
export function sameCircuit(a: Files, b: Files) {
  const part = (path: string) =>
    isVerilog(path) || path === 'weird.toml' || path.startsWith('boards/')
  return [...new Set([...Object.keys(a), ...Object.keys(b)])]
    .filter(part)
    .every((path) => a[path] === b[path])
}

/** Describe the project's circuit with the FPGA tools of the browser or the desktop CLI. */
export async function loadReport(ws: Workspace, log: (line: string) => void): Promise<Report> {
  if (desktop) return command<Report>('circuit', { id: ws.id })
  return (await inspect(ws, log)).report
}

/** The browser's `weirdo circuit`. */
export async function inspect(ws: Workspace, log: (line: string) => void) {
  await loadCli()
  const board = resolveBoard(ws)
  const design = circuit(board, ws.files).circuit
  if (!design) throw Error('This project has no circuit.')
  const { files, pcf, request, schematic, synthesis } = design
  try {
    const results = await inspectCircuit({ files, pcf, request }, schematic, synthesis, log)
    return reportCircuit(board, ws.files, results)
  } catch (error) {
    const { message } = error as Error
    throw Error(explainCircuit(board, ws.files, message) ?? message)
  }
}
