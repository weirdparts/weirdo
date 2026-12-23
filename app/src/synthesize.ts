import Yosys from './yosys.worker?worker'
import type { Files } from './workspace'
import { controller } from './packs'

export function synthesize(files: Files, signal: AbortSignal) {
  const source = Object.keys(files)
    .filter((p) => p.endsWith('.v'))
    .sort()
    .map((p) => files[p])
    .join('\n')
  if (source.length > 1024 * 1024) throw Error('Use less than 1 MiB of Verilog.')
  return new Promise<{ text: string; cells: number }>((resolve, reject) => {
    const worker = new Yosys()
    const finish = () => {
      worker.terminate()
      signal.removeEventListener('abort', cancel)
      clearTimeout(timeout)
    }
    const cancel = () => {
      finish()
      reject(Error('Synthesis canceled'))
    }
    const timeout = setTimeout(cancel, 120000)
    signal.addEventListener('abort', cancel)
    worker.onmessage = ({ data }) => {
      finish()
      if (data.error) reject(Error(data.error))
      else resolve(data)
    }
    worker.onerror = (e) => {
      finish()
      reject(Error(e.message || 'Could not start Yosys.'))
    }
    void controller()
      .then(() => worker.postMessage(source))
      .catch((e) => {
        finish()
        reject(e)
      })
  })
}
