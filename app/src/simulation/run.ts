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
  stop?: (error: Error) => void
  async run<T>(request: object, log?: (lines: string[]) => void) {
    const tools = this.worker ? {} : await start()
    const worker = (this.worker ??= new SimulationWorker())
    return new Promise<T>((resolve, reject) => {
      const fail = (error: Error) => {
        worker.terminate()
        this.worker = undefined
        reject(error)
      }
      this.stop = fail
      worker.onerror = (e) => fail(Error(e.message || 'The simulator stopped.'))
      worker.onmessage = ({ data }) => {
        if (data.log) log?.(data.log)
        else if (data.done) resolve(data.done)
        else fail(Error(data.error))
      }
      worker.postMessage({ ...tools, ...request })
    }).finally(() => (this.stop = undefined))
  }
}

const simulator = new Icarus()
export function cancelSimulation() {
  simulator.stop?.(Error('Simulation canceled'))
}
/** Compile and run a testbench. */
export const runSimulation = (bench: Bench, log: (lines: string[]) => void) =>
  simulator.run<Simulation>({ bench }, log)

// A long simulation must not hold up the errors for what is typed meanwhile.
const checker = new Icarus()
/** Problems in the project's Verilog. Call it again only when it has answered. */
export const checkVerilog = (files: Bench['files']) => checker.run<Diagnostic[]>({ check: files })
