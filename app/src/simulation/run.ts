import pack from '../../../toolchains/icarus/icarus.pack?url'
import SimulationWorker from './worker?worker'
import type { Diagnostic } from '../build'
import type { Bench, Run } from './icarus'
import type { Waves } from './vcd'

export type Simulation = { stopped?: Run['stopped']; waves?: Waves }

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

const simulator = new Icarus()
/** Compile and run a testbench. */
export const runSimulation = (bench: Bench, log: (lines: string[]) => void, signal: AbortSignal) =>
  simulator.run<Simulation>({ bench }, log, signal)

// A long simulation must not hold up the errors for what is typed meanwhile.
const checker = new Icarus()
/** Problems in the project's Verilog. */
export const checkVerilog = (files: Bench['files']) => checker.run<Diagnostic[]>({ check: files })
