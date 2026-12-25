import { Channel } from '@tauri-apps/api/core'
import type { Place } from '../circuit/report'
import { loadCli, proofStep, type ProofCircuit, type ProofOutput, type ProofRun } from '../cli'
import { resolveBoard } from '../boards'
import { command, desktop } from '../desktop/bridge'
import type { Tree } from '../fabric/yosys'
import type { Workspace } from '../workspace'
import ProveWorker from './worker?worker'

/** One assertion or cover statement in one module, from `crates/weirdo-core/src/fabric/prove.rs`. */
export type Check = {
  module: string
  at: Place
  outcome: 'proved' | 'holds' | 'failed' | 'reached' | 'missed' | 'timeout' | 'skipped'
  /** The signals that lead there, as a VCD file. */
  trace?: string
  /** Where to look in the trace, in ns. */
  time: number
  /** The timing rule that it checks. */
  rule?: { from: string | null; to: string; clocks: number }
  /** The result in words, and the line to print about it. */
  text: string
  print: string
}
export type Listener = {
  /** What is being proved now. */
  progress: (title: string) => void
  print: (line: string) => void
  circuit: (circuit: ProofCircuit) => void
  check: (check: Check) => void
}

/** Yosys in a worker. It is stopped when a script takes too long. */
export class Yosys {
  private worker?: Worker
  /** What the scripts left, for the next one. */
  private files: Tree = {}
  constructor(private signal: AbortSignal) {}
  close() {
    this.worker?.terminate()
    this.worker = undefined
  }
  run({ script, files, read, seconds }: ProofRun): Promise<ProofOutput> {
    this.files = { ...this.files, ...files }
    for (const name of read) delete this.files[name]
    const worker = (this.worker ??= new ProveWorker())
    let timer: ReturnType<typeof setTimeout> | undefined
    let cancel = () => {}
    return new Promise<ProofOutput>((resolve, reject) => {
      cancel = () => {
        this.close()
        reject(this.signal.reason)
      }
      if (this.signal.aborted) return cancel()
      this.signal.addEventListener('abort', cancel)
      worker.onerror = (e) => {
        this.close()
        reject(Error(e.message || 'The FPGA tools stopped.'))
      }
      worker.onmessage = ({ data }) => {
        if (data.ready)
          timer = setTimeout(() => {
            this.close()
            resolve({ timeout: true })
          }, seconds * 1000)
        else if (data.error) resolve({ error: data.error })
        else {
          this.files = data.files
          const decoder = new TextDecoder()
          const text = (name: string) => {
            const file = this.files[name]
            return typeof file === 'string' ? file : decoder.decode(file as Uint8Array)
          }
          const found = read.filter((name) => Object.hasOwn(this.files, name))
          resolve({ files: Object.fromEntries(found.map((name) => [name, text(name)])) })
        }
      }
      worker.postMessage({ script, files: this.files })
    }).finally(() => {
      clearTimeout(timer)
      this.signal.removeEventListener('abort', cancel)
    })
  }
}

/** Prove the assertions in `file`, or in every file. */
export async function prove(
  ws: Workspace,
  file: string | undefined,
  clocks: number | undefined,
  listener: Listener,
  signal: AbortSignal,
) {
  if (desktop) return proveNative(ws, file, listener, signal)
  const { progress, print, circuit, check } = listener
  await loadCli()
  const board = resolveBoard(ws)
  let { state, step } = proofStep(board, { file, clocks }, ws.files)
  const yosys = new Yosys(signal)
  progress('Loading Yosys. The first use downloads about 18 MB.')
  try {
    for (;;) {
      if (step.circuit) circuit(step.circuit)
      step.checks.forEach(check)
      if (step.problem) print(step.problem)
      if (!step.run) return
      const output = await yosys.run(step.run)
      ;({ state, step } = proofStep(board, { state, output }))
      if (step.run) progress(step.run.title)
    }
  } finally {
    yosys.close()
  }
}

/** Run the desktop's `weirdo prove --json`, which prints a line for each event. */
async function proveNative(
  ws: Workspace,
  file: string | undefined,
  { progress, print, circuit, check }: Listener,
  signal: AbortSignal,
) {
  const log = new Channel<string>()
  log.onmessage = (line) => {
    if (!line.startsWith('{')) return line && print(line)
    const event = JSON.parse(line) as Check | ProofCircuit | { title: string } | { problem: string }
    if ('title' in event) progress(event.title)
    else if ('problem' in event) print(event.problem)
    else if ('modules' in event) circuit(event)
    else check(event)
  }
  const cancel = () => void command('cancel', { id: ws.id })
  signal.addEventListener('abort', cancel)
  try {
    await command('task', { id: ws.id, action: 'prove', log, port: null, file: file ?? null })
  } catch (error) {
    throw signal.aborted ? signal.reason : error
  } finally {
    signal.removeEventListener('abort', cancel)
  }
}
