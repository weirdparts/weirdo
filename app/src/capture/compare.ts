import { Channel } from '@tauri-apps/api/core'
import { comparisonStep, loadCli, type ProofOutput } from '../cli'
import { resolveBoard } from '../boards'
import { command, desktop } from '../desktop/bridge'
import { Yosys } from '../prove/run'
import { runSimulation } from '../simulation/run'
import { gather } from '../simulation/testbench'
import type { Files, Workspace } from '../workspace'

/** What the board did, one sample for each clock. */
export type BoardRecording = {
  samples: number[]
  /** The signals in the samples, from the lowest bit. */
  signals: string[]
}
/** What `crates/weirdo-core/src/fabric/compare.rs` finds. */
export type BoardComparison = {
  outcome: 'same' | 'differs' | 'simulation' | 'unknown'
  /** How many samples are the same. */
  same: number
  /** The signals that differ in the sample after them. */
  signals: { name: string }[]
  /** Inputs that the recording doesn't have. */
  unknown: string[]
  text: string
  /** The simulated circuit beside what the board did, as a VCD file. */
  waves: string
}

const bench = 'fabric/weirdo_board_tb.sv'

/** Look for a simulation of the circuit that does what the board did. */
export async function compareBoard(
  ws: Workspace,
  sources: Files,
  recording: BoardRecording,
  progress: (title: string) => void,
  signal: AbortSignal,
): Promise<BoardComparison> {
  progress('Reading the circuit')
  if (desktop) return compareNative(ws, recording, progress, signal)
  await loadCli()
  const board = resolveBoard(ws)
  let { state, step } = comparisonStep(board, { recording }, ws.files)
  const yosys = new Yosys(signal)
  try {
    while (!step.result) {
      let output: ProofOutput
      if (step.run) {
        progress(step.run.title)
        output = await yosys.run(step.run)
      } else {
        const log: string[] = []
        const { waves } = await runSimulation(
          gather({ ...sources, [bench]: step.bench! }, bench),
          (lines) => log.push(...lines),
          signal,
        )
        const vcd = waves && { 'waves.vcd': new TextDecoder().decode(waves.bytes) }
        output = { files: { 'simulation.txt': log.join('\n'), ...vcd } }
      }
      ;({ state, step } = comparisonStep(board, { state, output }))
    }
    return step.result
  } finally {
    yosys.close()
  }
}

/** Run the desktop's `weirdo compare --json`, which prints a line for each step. */
async function compareNative(
  ws: Workspace,
  recording: BoardRecording,
  progress: (title: string) => void,
  signal: AbortSignal,
) {
  let result: BoardComparison | undefined
  const problems: string[] = []
  const log = new Channel<string>()
  log.onmessage = (line) => {
    if (!line.startsWith('{')) return line && problems.push(line)
    const event = JSON.parse(line) as { title: string } | { result: BoardComparison }
    if ('title' in event) progress(event.title)
    else result = event.result
  }
  const cancel = () => void command('cancel', { id: ws.id })
  signal.addEventListener('abort', cancel)
  try {
    const file = JSON.stringify(recording)
    await command('task', { id: ws.id, action: 'compare', log, port: null, file })
  } catch (error) {
    if (signal.aborted) throw signal.reason
    throw problems.length ? Error(problems.at(-1)!.replace(/^Error: /, '')) : error
  } finally {
    signal.removeEventListener('abort', cancel)
  }
  if (!result) throw Error('The comparison has no result.')
  return result
}
