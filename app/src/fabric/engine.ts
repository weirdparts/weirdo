import { ConsoleStdout, Directory, File, OpenFile, WASI } from '@bjorn3/browser_wasi_shim'
import { decoder, encoder, folder, Folder, mount, read } from './wasi.ts'
import { runScript, runTcl, type RunYosys, type Tree } from './yosys.ts'

export type Design = {
  files: Record<string, string>
  pcf: string
  request: { timing_allow_fail?: boolean }
}
export type Engine = {
  code: WebAssembly.Module
  yosys: RunYosys
  data: Directory
  /** Device databases, kept from one build to the next. */
  cache: Directory
}

/** `layout` is where the circuit sits on the FPGA. */
export type Placed = { image: Uint8Array; log: string; mapped: string; layout: string }
const text = (file: Tree | string | Uint8Array) =>
  typeof file === 'string' ? file : decoder.decode(file as Uint8Array)
type Synthesis = { script: string; sources: string[]; env: Record<string, string> }

/** Run the engine's synthesis script. Returns the files whose names start like its result's. */
function synthesize(
  { data, yosys }: Pick<Engine, 'data' | 'yosys'>,
  { script, sources, env }: Synthesis,
  source: (path: string) => Uint8Array,
  log: (line: string) => void,
): [string, Uint8Array][] {
  const json = env.AGRV2K_YOSYS_JSON
  const slash = json.lastIndexOf('/')
  const files: Tree = {}
  const put = (path: string, bytes: Uint8Array) => {
    let at = files
    const parts = path.split('/').filter(Boolean)
    const name = parts.pop()!
    for (const part of parts) at = (at[part] ??= {}) as Tree
    at[name] = bytes
  }
  for (const [name, file] of (data.contents.get('synth') as Directory).contents)
    put('/data/synth/' + name, (file as File).data)
  put('/data/chipdb/bram9k_bel.csv', read(data, 'chipdb/bram9k_bel.csv')!)
  for (const path of sources) put(path, source(path))
  put(json.slice(0, slash) + '/.keep', new Uint8Array())
  let result: Tree | string | Uint8Array = runTcl(yosys, script, sources, env, files, log)
  for (const part of json.slice(0, slash).split('/').filter(Boolean))
    result = (result as Tree)[part]
  const name = json.slice(slash + 1)
  return Object.entries(result as Tree)
    .filter(([file]) => file.startsWith(name))
    .map(([file, bytes]) => [json.slice(0, slash + 1) + file, bytes as Uint8Array])
}

/** The synthesized netlist of a design that is not built. */
export function map(engine: Engine, files: Design['files'], env: Record<string, string>) {
  const json = '/work/mapped.json'
  const results = synthesize(
    engine,
    {
      script: '/data/synth/synth_pads.tcl',
      sources: Object.keys(files).map((name) => '/work/' + name),
      env: { ...env, AGRV2K_YOSYS_JSON: json },
    },
    (path) => encoder.encode(files[path.slice('/work/'.length)]),
    () => {},
  )
  return text(results.find(([path]) => path === json)![1])
}

/** The netlist that a Yosys script writes to `schematic.json`. */
export function schematic({ data, yosys }: Engine, files: Design['files'], script: string) {
  const prims = decoder.decode(read(data, 'synth/prims.v')!)
  const result = runScript(yosys, script, { ...files, 'prims.v': prims })
  return text(result['schematic.json'])
}

/** Failed placements before a look at how fast the circuit can be. */
const patience = 4
/** Other placements don't make up for more than this. */
const hopeless = 0.7

/**
 * Build the fabric image that `request` (an ag32-fabric build request) describes.
 * A circuit that is too slow has an empty image, and a log with its slowest path.
 */
export function place(engine: Engine, design: Design, log: (line: string) => void): Placed {
  if (design.request.timing_allow_fail) return attempt(engine, design, log)
  let slow: Placed | undefined
  let misses = 0
  const measure = () => {
    log('[build] measure')
    // One placement is enough to see the path.
    const request = { ...design.request, seed_waves: [[1]], timing_allow_fail: true }
    try {
      slow = { ...attempt(engine, { ...design, request }, () => {}), image: new Uint8Array() }
    } catch {
      // It does not fit either.
    }
  }
  try {
    return attempt(engine, design, (line) => {
      log(line)
      if (!line.includes('no safe route met the target') || ++misses !== patience) return
      measure()
      if (slow && speed(slow.log) < hopeless) throw Error('timing target')
      log('[build] place&route')
    })
  } catch (error) {
    if (!(error as Error).message.includes('timing target')) throw error
    if (!slow) measure()
    if (!slow) throw error
    return slow
  }
}

/** How fast the slowest clock is, compared to what it has to be. */
function speed(log: string) {
  const clocks = log.matchAll(/for clock '(.+)': ([\d.]+) MHz \(\w+ at ([\d.]+) MHz\)/g)
  // The last ones are for the routed circuit.
  const last = new Map([...clocks].map(([, name, mhz, target]) => [name, +mhz / +target]))
  return Math.min(...last.values())
}

function attempt(
  { code, yosys, data, cache }: Engine,
  design: Design,
  log: (line: string) => void,
): Placed {
  const work = folder({
    ...design.files,
    'board.pcf': design.pcf,
    'request.json': JSON.stringify({ ...design.request, directory: '/work' }),
  })
  const root = new Folder([
    ['work', work],
    ['data', data],
    ['cache', cache],
  ])
  const output = ConsoleStdout.lineBuffered(log)
  const wasi = new WASI(
    ['ag32-fabric', 'build', '/work/request.json', '--data', '/data'],
    ['XDG_CACHE_HOME=/cache'],
    [new OpenFile(new File([])), output, output, mount(root)],
    { debug: false },
  )
  let memory: WebAssembly.Memory
  const write = (path: string, bytes: Uint8Array | string) => {
    const at = path.lastIndexOf('/')
    let into: Directory = root
    for (const part of path.slice(0, at).split('/').filter(Boolean))
      into = into.contents.get(part) as Directory
    into.contents.set(
      path.slice(at + 1),
      new File(typeof bytes === 'string' ? encoder.encode(bytes) : bytes),
    )
  }
  let mapped = ''
  const run = (pointer: number, length: number) => {
    const request = JSON.parse(
      decoder.decode(new Uint8Array(memory.buffer, pointer, length)),
    ) as Synthesis
    const json = request.env.AGRV2K_YOSYS_JSON
    try {
      const source = (path: string) => read(root, path)!
      for (const [path, bytes] of synthesize({ data, yosys }, request, source, log)) {
        write(path, bytes)
        if (path === json) mapped = text(bytes)
      }
      return 0
    } catch (error) {
      write(json + '.error', error instanceof Error ? error.message : String(error))
      return 1
    }
  }
  const instance = new WebAssembly.Instance(code, {
    wasi_snapshot_preview1: wasi.wasiImport,
    weirdo: { synthesize: run },
  })
  memory = instance.exports.memory as WebAssembly.Memory
  if (wasi.start(instance as never)) {
    const report = read(work, 'seed-1/build.log')
    throw Error(report ? decoder.decode(report) : 'The circuit did not build.')
  }
  const image = read(work, 'fabric.bin')
  if (image?.length !== 99944) throw Error('The FPGA tools wrote no circuit image.')
  const [report, layout] = ['build.log', 'layout.json'].map((name) =>
    decoder.decode(read(work, name)),
  )
  return { image: image.slice(), log: report, mapped, layout }
}
