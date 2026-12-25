import { devDependencies } from '../../package.json'
import FabricWorker from './worker?worker'
import type { CircuitError } from '../cli'
import type { Design, Placed } from './engine'
import type { Inspection } from './worker'

const images = 'circuits'
let worker: Worker | undefined
let idle: ReturnType<typeof setTimeout> | undefined
let stop: ((error: Error) => void) | undefined

export function cancelCircuit() {
  stop?.(Error('Build canceled'))
}

async function manifest(): Promise<Record<string, string>> {
  const response = await fetch('/manifest.json')
  if (!response.ok) throw Error('Missing FPGA tools. Reload the IDE.')
  return response.json()
}

/** Where a design's results are kept: its image, build log, netlist and layout. */
async function stored(tools: Record<string, string>, design: Design) {
  const inputs = [
    tools['fabric-engine.pack'],
    tools['fabric-data.pack'],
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
  return {
    async load() {
      const files = ['', '/log', '/mapped', '/layout'].map((name) => store.match(key + name))
      const [image, log, mapped, layout] = await Promise.all(files)
      if (!image || !log || !mapped || !layout) return
      return {
        image: new Uint8Array(await image.arrayBuffer()),
        log: await log.text(),
        mapped: await mapped.text(),
        layout: await layout.text(),
      }
    },
    written: async () => (await store.match(key + '/written'))?.text(),
    write: (netlist: string) => store.put(key + '/written', new Response(netlist)),
    async save({ image, log, mapped, layout }: Placed) {
      await store.put(key + '/log', new Response(log))
      await store.put(key + '/mapped', new Response(mapped))
      await store.put(key + '/layout', new Response(layout))
      await store.put(key, new Response(image.slice()))
      const keys = await store.keys()
      for (const old of keys.slice(0, -100)) await store.delete(old)
    },
  }
}

let last: Promise<unknown> = Promise.resolve()
/** Ask the FPGA tools for one thing at a time. */
function ask<T>(request: object, log: (line: string) => void, signal?: AbortSignal): Promise<T> {
  const answer = last.then(async () => {
    signal?.throwIfAborted()
    if (!worker) log('Loading the FPGA tools. The first use downloads about 45 MB.')
    clearTimeout(idle)
    const running = (worker ??= new FabricWorker())
    const cancel = () => stop?.(signal!.reason)
    signal?.addEventListener('abort', cancel)
    try {
      return await new Promise<T>((resolve, reject) => {
        const fail = (error: Error) => {
          running.terminate()
          if (worker === running) worker = undefined
          reject(error)
        }
        stop = fail
        running.onerror = (e) => fail(Error(e.message || 'The FPGA tools stopped.'))
        running.onmessage = ({ data }) => {
          if (data.log) log(data.log)
          else if (data.done) resolve(data.done)
          else reject(Error(data.error))
        }
        running.postMessage(request)
      })
    } finally {
      stop = undefined
      signal?.removeEventListener('abort', cancel)
      // The tools keep about 1 GB for the next build. Return it when nobody builds.
      idle = setTimeout(() => {
        running.terminate()
        if (worker === running) worker = undefined
      }, 300000)
    }
  })
  last = answer.catch(() => {})
  return answer
}

/** The netlist that the build makes of a module, with Yosys' own text as `source`. */
export async function synthesize(
  source: string,
  synthesis: Record<string, string>,
  log: (line: string) => void,
  signal: AbortSignal,
) {
  const inspect: Inspection = { files: { 'part.il': source }, synthesis }
  const request = { inspect, manifest: await manifest() }
  return (await ask<{ result: string }>(request, log, signal)).result
}

const tooSlow = ({ log, mapped }: Placed): CircuitError => Object.assign(Error(log), { mapped })

/** Build a circuit's fabric image in this browser, or reuse the one from the same design. */
export async function buildCircuit(design: Design, log: (line: string) => void) {
  const tools = await manifest()
  const results = await stored(tools, design)
  const saved = await results.load()
  if (saved && !saved.image.length) throw tooSlow(saved)
  if (saved) {
    log('Reused the circuit image. Its Verilog and settings are unchanged.')
    return saved.image
  }
  const placed = await ask<Placed>({ design, manifest: tools }, log)
  await results.save(placed)
  if (!placed.image.length) throw tooSlow(placed)
  return placed.image
}

/** A design's netlists, and its build log if it is built. */
export async function inspectCircuit(
  design: Design,
  script: string,
  synthesis: Record<string, string>,
  log: (line: string) => void,
  drawn?: (netlist: string) => void,
) {
  const tools = await manifest()
  const saved = await (await stored(tools, design)).load()
  const { files } = design
  const inspect = async (inspect: Inspection) =>
    (await ask<{ result: string }>({ inspect, manifest: tools }, log)).result
  const netlist = await inspect({ files, script })
  drawn?.(netlist)
  const mapped = saved?.mapped ?? (await inspect({ files, synthesis }))
  return { netlist, mapped, log: saved?.log ?? '', layout: saved?.layout ?? '' }
}

/** A design's circuit as written, which takes much less time than to synthesize it. */
export async function drawDesign({ files }: Design, script: string, log: (line: string) => void) {
  const inspect: Inspection = { files, script }
  return (await ask<{ result: string }>({ inspect, manifest: await manifest() }, log)).result
}

/** The same for a design that is built, which keeps it for the next build. */
export async function drawBuilt(design: Design, script: string, log: (line: string) => void) {
  const results = await stored(await manifest(), design)
  const mapped = (await results.load())?.mapped ?? 'null'
  const saved = await results.written()
  if (saved) return { netlist: saved, mapped }
  const netlist = await drawDesign(design, script, log)
  await results.write(netlist)
  return { netlist, mapped }
}
