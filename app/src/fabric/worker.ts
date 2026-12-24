import { Directory } from '@bjorn3/browser_wasi_shim'
import { map, place, schematic, type Design, type Engine } from './engine'
import { unpack } from './wasi'
import type { RunYosys } from './yosys'

async function sha256(bytes: BufferSource) {
  const hash = await crypto.subtle.digest('SHA-256', bytes)
  return Array.from(new Uint8Array(hash), (b) => b.toString(16).padStart(2, '0')).join('')
}

async function load(manifest: Record<string, string>): Promise<Engine> {
  async function pack(name: string) {
    const response = await fetch('/' + name)
    if (!response.ok) throw Error('Could not download the FPGA tools.')
    const bytes = await response.arrayBuffer()
    if ((await sha256(bytes)) !== manifest[name]) throw Error('Checksum failed for ' + name)
    const stream = new Blob([bytes]).stream().pipeThrough(new DecompressionStream('gzip'))
    return new Uint8Array(await new Response(stream).arrayBuffer())
  }
  async function yosys(): Promise<RunYosys> {
    const url = new URL('/yosys/bundle.js', self.location.origin).href
    const { runYosys } = await import(/* @vite-ignore */ url).catch(() => {
      throw Error('Could not download the FPGA tools. Check your connection, then reload Weirdo.')
    })
    // The first run downloads Yosys. Later ones can then run synchronously.
    await runYosys(['-V'], {}, { stdout: null, stderr: null, fetchProgress: () => {} })
    return runYosys
  }
  const [code, data, run] = await Promise.all([
    pack('fabric-engine.pack').then((bytes) => WebAssembly.compile(bytes)),
    pack('fabric-data.pack').then(unpack),
    yosys(),
  ])
  return { code, data, yosys: run, cache: new Directory([]) }
}

/** Read the circuit as written with a script, or synthesize it with these settings. */
export type Inspection = { files: Design['files'] } & (
  { script: string } | { synthesis: Record<string, string> }
)

const steps: [RegExp, string][] = [
  [/^\[build\] synth:/, 'Synthesizing Verilog with Yosys'],
  [
    /^\[build\] device database .*: emitting/,
    'Preparing the FPGA routing database. Later builds reuse it.',
  ],
  [/^\[build\] place&route/, 'Placing and routing the circuit'],
  [/^\[build\] bitgen:/, 'Writing the circuit image'],
]

let engine: Promise<Engine> | undefined
self.onmessage = async ({
  data,
}: MessageEvent<{ design?: Design; inspect?: Inspection; manifest: Record<string, string> }>) => {
  let last = ''
  const log = (line: string) => {
    const step = steps.find(([start]) => start.test(line))?.[1]
    if (step && step !== last) self.postMessage({ log: (last = step) })
  }
  try {
    engine ??= load(data.manifest).catch((error) => {
      engine = undefined
      throw error
    })
    const tools = await engine
    if (data.inspect) {
      const { files } = data.inspect
      const result =
        'script' in data.inspect
          ? schematic(tools, files, data.inspect.script)
          : map(tools, files, data.inspect.synthesis)
      self.postMessage({ done: { result } })
    } else self.postMessage({ done: place(tools, data.design!, log) })
  } catch (error) {
    self.postMessage({ error: error instanceof Error ? error.message : String(error) })
  }
}
