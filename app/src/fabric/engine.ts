import { ConsoleStdout, Directory, File, OpenFile, WASI } from '@bjorn3/browser_wasi_shim'
import { decoder, encoder, folder, Folder, mount, read } from './wasi.ts'
import { runTcl, type RunYosys, type Tree } from './yosys.ts'

export type Design = { files: Record<string, string>; pcf: string; request: object }
export type Engine = {
  code: WebAssembly.Module
  yosys: RunYosys
  data: Directory
  /** Device databases, kept from one build to the next. */
  cache: Directory
}

/** Build the fabric image that `request` (an ag32-fabric build request) describes. */
export function place(
  { code, yosys, data, cache }: Engine,
  design: Design,
  log: (line: string) => void,
): Uint8Array {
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
  const synthesize = (pointer: number, length: number) => {
    const { script, sources, env } = JSON.parse(
      decoder.decode(new Uint8Array(memory.buffer, pointer, length)),
    ) as { script: string; sources: string[]; env: Record<string, string> }
    const json = env.AGRV2K_YOSYS_JSON
    const slash = json.lastIndexOf('/')
    try {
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
      for (const path of sources) put(path, read(root, path)!)
      put(json.slice(0, slash) + '/.keep', new Uint8Array())
      let result: Tree | string | Uint8Array = runTcl(yosys, script, sources, env, files, log)
      for (const part of json.slice(0, slash).split('/').filter(Boolean))
        result = (result as Tree)[part]
      const name = json.slice(slash + 1)
      for (const [file, bytes] of Object.entries(result as Tree))
        if (file.startsWith(name)) write(json.slice(0, slash + 1) + file, bytes as Uint8Array)
      return 0
    } catch (error) {
      write(json + '.error', error instanceof Error ? error.message : String(error))
      return 1
    }
  }
  const instance = new WebAssembly.Instance(code, {
    wasi_snapshot_preview1: wasi.wasiImport,
    weirdo: { synthesize },
  })
  memory = instance.exports.memory as WebAssembly.Memory
  if (wasi.start(instance as never)) {
    const report = read(work, 'seed-1/build.log')
    throw Error(report ? decoder.decode(report) : 'The circuit did not build.')
  }
  const image = read(work, 'fabric.bin')
  if (image?.length !== 99944) throw Error('The FPGA tools wrote no circuit image.')
  return image.slice()
}
