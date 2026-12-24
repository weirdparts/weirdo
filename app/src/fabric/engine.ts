import {
  ConsoleStdout,
  Directory,
  File,
  OpenFile,
  PreopenDirectory,
  WASI,
  type Inode,
} from '@bjorn3/browser_wasi_shim'
import { runTcl, type RunYosys, type Tree } from './yosys.ts'

const encoder = new TextEncoder()
const decoder = new TextDecoder()

// The library copies a file on every write. The device database is written in
// tens of thousands of them, so these files keep spare room to grow into.
class Growing extends File {
  private room = new Uint8Array()
  append(at: number, data: Uint8Array) {
    const end = at + data.length
    if (this.data.buffer !== this.room.buffer || end > this.room.length) {
      this.room = new Uint8Array(Math.max(end, this.data.length) * 2)
      this.room.set(this.data)
    }
    this.room.set(data, at)
    this.data = this.room.subarray(0, Math.max(end, this.data.length))
  }
  path_open(oflags: number, rights: bigint, flags: number) {
    const opened = super.path_open(oflags, rights, flags)
    if (opened.fd_obj) opened.fd_obj = new GrowingFile(this, opened.fd_obj as OpenFile)
    return opened
  }
}
class GrowingFile extends OpenFile {
  constructor(file: Growing, opened: OpenFile) {
    super(file)
    this.file_pos = opened.file_pos
  }
  fd_write(data: Uint8Array) {
    ;(this.file as Growing).append(Number(this.file_pos), data)
    this.file_pos += BigInt(data.length)
    return { ret: 0, nwritten: data.length }
  }
}
class Folder extends Directory {
  create_entry_for_path(path: string, isDirectory: boolean) {
    const made = super.create_entry_for_path(path, isDirectory)
    if (!made.entry) return made
    const parts = path.split('/').filter((part) => part && part !== '.')
    const name = parts.pop()!
    let folder: Directory = this
    for (const part of parts) folder = folder.contents.get(part) as Directory
    made.entry = isDirectory ? new Folder([]) : new Growing([])
    folder.contents.set(name, made.entry)
    return made
  }
}

const folder = (files: Record<string, Uint8Array | string>) =>
  new Folder(
    Object.entries(files).map(([name, data]): [string, Inode] => [
      name,
      new File(typeof data === 'string' ? encoder.encode(data) : data),
    ]),
  )
const read = (at: Directory, path: string) => {
  let entry: Inode | undefined = at
  for (const part of path.split('/').filter(Boolean))
    entry = entry instanceof Directory ? entry.contents.get(part) : undefined
  return entry instanceof File ? entry.data : undefined
}

export type Design = { verilog: string; pcf: string; request: object }
export type Engine = {
  code: WebAssembly.Module
  yosys: RunYosys
  data: Directory
  /** Device databases, kept from one build to the next. */
  cache: Directory
}

/** Read the engine's data from a pack of `path length\n` lines, a blank line, then the bytes. */
export function unpack(bytes: Uint8Array): Directory {
  const root = new Folder([])
  const end = bytes.findIndex((byte, i) => byte === 10 && bytes[i + 1] === 10)
  let offset = end + 2
  for (const line of decoder.decode(bytes.subarray(0, end)).split('\n')) {
    const [path, size] = line.split(' ')
    const parts = path.split('/')
    const name = parts.pop()!
    let at: Directory = root
    for (const part of parts) {
      if (!at.contents.has(part)) at.contents.set(part, new Folder([]))
      at = at.contents.get(part) as Directory
    }
    const file = new File([], { readonly: true })
    file.data = bytes.subarray(offset, (offset += +size))
    at.contents.set(name, file)
  }
  return root
}

/** Build the fabric image that `request` (an ag32-fabric build request) describes. */
export function place(
  { code, yosys, data, cache }: Engine,
  design: Design,
  log: (line: string) => void,
): Uint8Array {
  const work = folder({
    'top.v': design.verilog,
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
    [new OpenFile(new File([])), output, output, new PreopenDirectory('/', root.contents)],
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
