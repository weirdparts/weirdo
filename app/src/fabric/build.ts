import { devDependencies } from '../../package.json'
import FabricWorker from './worker?worker'
import type { Design } from './engine'

const images = 'circuits'
let worker: Worker | undefined
let idle: ReturnType<typeof setTimeout> | undefined
let stop: ((error: Error) => void) | undefined

export function cancelCircuit() {
  stop?.(Error('Build canceled'))
}

/** Build a circuit's fabric image in this browser, or reuse the one from the same design. */
export async function buildCircuit(design: Design, log: (line: string) => void) {
  const response = await fetch('/manifest.json')
  if (!response.ok) throw Error('Missing FPGA tools. Reload the IDE.')
  const manifest: Record<string, string> = await response.json()
  const inputs = [
    manifest['fabric-engine.pack'],
    manifest['fabric-data.pack'],
    devDependencies['@yowasp/yosys'],
    design,
  ]
  const hash = await crypto.subtle.digest(
    'SHA-256',
    new TextEncoder().encode(JSON.stringify(inputs)),
  )
  const key =
    '/circuits/' + Array.from(new Uint8Array(hash), (b) => b.toString(16).padStart(2, '0')).join('')
  const store = await caches.open(images)
  const saved = await store.match(key)
  if (saved) {
    log('Reused the circuit image. Its Verilog and settings are unchanged.')
    return new Uint8Array(await saved.arrayBuffer())
  }
  if (!worker) log('Loading the FPGA tools. The first use downloads about 45 MB.')
  clearTimeout(idle)
  const running = (worker ??= new FabricWorker())
  const image = await new Promise<Uint8Array>((resolve, reject) => {
    const fail = (error: Error) => {
      running.terminate()
      if (worker === running) worker = undefined
      reject(error)
    }
    stop = fail
    running.onerror = (e) => fail(Error(e.message || 'The FPGA tools stopped.'))
    running.onmessage = ({ data }) => {
      if (data.log) log(data.log)
      else if (data.image) resolve(data.image)
      else reject(Error(data.error))
    }
    running.postMessage({ design, manifest })
  }).finally(() => (stop = undefined))
  // The tools keep about 1 GB for the next build. Return it when nobody builds.
  idle = setTimeout(() => {
    running.terminate()
    if (worker === running) worker = undefined
  }, 300000)
  await store.put(key, new Response(image.slice()))
  const keys = await store.keys()
  for (const old of keys.slice(0, -20)) await store.delete(old)
  return image
}
