import pack from '../../../toolchains/icarus/icarus.pack?url'
import SimulationWorker from './worker?worker'
import type { Bench, Run } from './icarus'
import type { Waves } from './vcd'

export type Simulation = { stopped?: Run['stopped']; waves?: Waves }

let worker: Worker | undefined
let stop: ((error: Error) => void) | undefined

export function cancelSimulation() {
  stop?.(Error('Simulation canceled'))
}

async function start() {
  const response = await fetch(pack)
  if (!response.ok) throw Error('Missing the simulator. Reload the IDE.')
  return { pack: await response.arrayBuffer() }
}

/** Compile and run a testbench in a worker, which stays for the next run. */
export async function runSimulation(bench: Bench, log: (lines: string[]) => void) {
  const tools = worker ? {} : await start()
  const running = (worker ??= new SimulationWorker())
  return new Promise<Simulation>((resolve, reject) => {
    const fail = (error: Error) => {
      running.terminate()
      worker = undefined
      reject(error)
    }
    stop = fail
    running.onerror = (e) => fail(Error(e.message || 'The simulator stopped.'))
    running.onmessage = ({ data }) => {
      if (data.log) log(data.log)
      else if (data.done) resolve(data.done)
      else fail(Error(data.error))
    }
    running.postMessage({ ...tools, bench })
  }).finally(() => (stop = undefined))
}
