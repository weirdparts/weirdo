import prims from '../../../crates/weird-agrv2k/data/synth/prims.v?raw'
import { loadYosys, runScript, type RunYosys, type Tree } from '../fabric/yosys'

let yosys: Promise<RunYosys> | undefined
self.onmessage = async ({ data }: MessageEvent<{ script: string; files: Tree }>) => {
  try {
    const run = await (yosys ??= loadYosys())
    self.postMessage({ ready: true })
    self.postMessage({ files: runScript(run, data.script, { ...data.files, 'prims.v': prims }) })
  } catch (error) {
    if (!(error instanceof Error)) error = Error(String(error))
    self.postMessage({ error: (error as Error).message })
  }
}
