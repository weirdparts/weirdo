import { resolveBoard } from '../boards'
import { nativeResult } from '../capture/compare'
import { builtStep, loadCli, type ProofOutput } from '../cli'
import { desktop } from '../desktop/bridge'
import { synthesize } from '../fabric/build'
import { Yosys } from '../prove/run'
import type { Files, Workspace } from '../workspace'
import { runSimulation } from './run'
import { gather } from './testbench'

/** What `crates/weirdo-core/src/fabric/built.rs` finds. */
export type BuiltComparison = {
  outcome: 'same' | 'differs' | 'unknown'
  /** The outputs that differ first. */
  signals: { name: string }[]
  /** When, in the units of the waves. */
  time: number
  text: string
  /** The waves with the outputs of the built circuit, unless they are the same. */
  waves: string | null
}

const text = new TextDecoder()

/** Run a testbench on what the FPGA tools make of the circuit too, and compare. */
export async function checkBuilt(
  ws: Workspace,
  sources: Files,
  bench: string,
  progress: (title: string) => void,
  signal: AbortSignal,
): Promise<BuiltComparison> {
  progress('Reading the circuit')
  if (desktop) return nativeResult<BuiltComparison>(ws, 'built', bench, progress, signal)
  await loadCli()
  const board = resolveBoard(ws)
  let { state, step } = builtStep(board, {}, { ...ws.files, ...sources })
  const yosys = new Yosys(signal)
  let before: string | undefined
  try {
    while (!step.result) {
      let output: ProofOutput
      if (step.run) {
        progress(step.run.title)
        output = await yosys.run(step.run)
      } else if (step.synthesis) {
        const { title, source, settings } = step.synthesis
        progress(title)
        const log = (line: string) => progress(line.replace(/\.$/, ''))
        try {
          output = { files: { 'mapped.json': await synthesize(source, settings, log, signal) } }
        } catch (error) {
          signal.throwIfAborted()
          output = { error: (error as Error).message }
        }
      } else {
        progress(before ? 'Simulating the built circuit' : 'Simulating the Verilog')
        const log: string[] = []
        const { waves, compiled } = await runSimulation(
          { ...gather({ ...sources, ...step.simulate }, bench), compiled: true },
          (lines) => log.push(...lines),
          signal,
        )
        const vcd = waves && text.decode(waves.bytes)
        const files: Files = { 'simulation.txt': log.join('\n') }
        if (compiled) files['design.vvp'] = compiled
        if (vcd && before) Object.assign(files, { 'verilog.vcd': before, 'waves.vcd': vcd })
        before ??= vcd
        output = { files }
      }
      ;({ state, step } = builtStep(board, { state, output }))
    }
    return step.result
  } finally {
    yosys.close()
  }
}
