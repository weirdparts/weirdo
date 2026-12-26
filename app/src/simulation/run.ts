import pack from '../../../toolchains/icarus/icarus.pack?url'
import SimulationWorker from './worker?worker'
import type { Diagnostic } from '../build'
import { markCoverage, plainAssertions, simulatedVhdl, translateVhdl } from '../cli'
import type { Covered } from '../coverage/changed'
import { isBench, isHdl, isPython, isVhdl } from '../verilog/files'
import type { Bench, Run } from './icarus'
import { gather } from './testbench'
import type { Waves } from './vcd'

export type Simulation = Pick<Run, 'stopped' | 'compiled'> & { waves?: Waves; covered?: Covered }

async function start() {
  const response = await fetch(pack)
  if (!response.ok) throw Error('Missing the simulator. Reload the IDE.')
  return { pack: await response.arrayBuffer() }
}

/** Icarus Verilog in a worker, which stays for the next run. */
class Icarus {
  private worker?: Worker
  private last: Promise<unknown> = Promise.resolve()
  /** Runs one request at a time. */
  run<T>(request: object, log?: (lines: string[]) => void, signal?: AbortSignal) {
    const answer = this.last.then(() => this.ask<T>(request, log, signal))
    this.last = answer.catch(() => {})
    return answer
  }
  private async ask<T>(request: object, log?: (lines: string[]) => void, signal?: AbortSignal) {
    signal?.throwIfAborted()
    const tools = this.worker ? {} : await start()
    signal?.throwIfAborted()
    const worker = (this.worker ??= new SimulationWorker())
    let cancel = () => {}
    return new Promise<T>((resolve, reject) => {
      const fail = (error: Error) => {
        worker.terminate()
        this.worker = undefined
        reject(error)
      }
      cancel = () => fail(signal!.reason)
      signal?.addEventListener('abort', cancel)
      worker.onerror = (e) => fail(Error(e.message || 'The simulator stopped.'))
      worker.onmessage = ({ data }) => {
        if (data.log) log?.(data.log)
        else if (data.done) resolve(data.done)
        else fail(Error(data.error))
      }
      worker.postMessage({ ...tools, ...request })
    }).finally(() => signal?.removeEventListener('abort', cancel))
  }
}

/** What the simulator needs to run a testbench. */
export async function prepare(files: Bench['files'], bench: string): Promise<Bench> {
  if (!Object.keys(files).some(isVhdl)) return gather(files, bench)
  const { top = '', ...found } = await simulatedVhdl(files, bench)
  return { ...found, top, ...(isPython(bench) && { python: bench }) }
}

const simulator = new Icarus()
/** Compile and run a testbench, and note what it reaches if asked. */
export async function runSimulation(
  bench: Bench,
  log: (lines: string[]) => void,
  signal: AbortSignal,
  cover = false,
) {
  if (bench.log?.length) log(bench.log)
  if (!bench.sources.length) return { stopped: 'compile' as const, circuits: {} }
  const { files, problems } = await plainAssertions(bench.files)
  const used = problems.filter((p) => bench.sources.includes(p.path))
  if (used.length) log(used.map((p) => `${p.path}:${p.line}: warning: ${p.message}`))
  const circuits = Object.fromEntries(
    Object.entries(files).filter(([path]) => isHdl(path) && !isBench(path)),
  )
  const marked = cover ? await markCoverage(circuits) : undefined
  const run = await simulator.run<Simulation>({ bench: { ...bench, files, marked } }, log, signal)
  return { ...run, circuits }
}

// A long simulation must not hold up the errors for what is typed meanwhile.
const checker = new Icarus()
/** Problems in the project's Verilog and VHDL. */
export async function checkVerilog(all: Bench['files']) {
  const plain = await plainAssertions(all)
  const { files, problems } = await translateVhdl(plain.files)
  const found = await checker.run<Diagnostic[]>({ check: files })
  // An entity with mistakes is missing from the Verilog.
  const missing = problems.some(({ severity }) => severity !== 'warning')
  return [
    ...plain.problems,
    ...problems,
    ...found.filter(({ message }) => !missing || !message.startsWith('Unknown module type')),
  ]
}
