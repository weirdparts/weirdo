import { gunzipSync } from 'fflate'
import { read, unpack } from '../fabric/wasi'
import { simulate, type Bench, type Tools } from './icarus'
import { parse } from './vcd'

async function load(pack: ArrayBuffer): Promise<Tools> {
  const files = unpack(gunzipSync(new Uint8Array(pack)))
  const module = (name: string) =>
    WebAssembly.compile(read(files, name + '.wasm') as Uint8Array<ArrayBuffer>)
  const [ivlpp, ivl, vvp] = await Promise.all(['ivlpp', 'ivl', 'vvp'].map(module))
  return { ivlpp, ivl, vvp }
}

const limit = 5000
let tools: Promise<Tools> | undefined
self.onmessage = async ({ data }: MessageEvent<{ pack?: ArrayBuffer; bench: Bench }>) => {
  try {
    if (data.pack) tools = load(data.pack)
    let lines: string[] = []
    let count = 0
    let sent = performance.now()
    const send = () => {
      if (lines.length) self.postMessage({ log: lines })
      lines = []
      sent = performance.now()
    }
    const run = simulate(await tools!, data.bench, (line) => {
      if (++count === limit) line = `Hid the output after ${limit} lines.`
      if (count > limit) return
      lines.push(line)
      if (performance.now() - sent > 100) send()
    })
    send()
    const waves = run.waves && parse(run.waves)
    self.postMessage({ done: { stopped: run.stopped, waves } })
  } catch (error) {
    self.postMessage({ error: error instanceof Error ? error.message : String(error) })
  }
}
