import { File, OpenFile, WASI, type Fd, type Inode } from '@bjorn3/browser_wasi_shim'
import { encoder, decoder, Folder, folder, mount, read } from '../fabric/wasi.ts'
import { isBench } from '../verilog/files.ts'
import { parseFile } from '../verilog/parse.ts'

export type Tools = Record<'ivlpp' | 'ivl' | 'vvp', WebAssembly.Module>
export type Bench = {
  /** Verilog and data files, by project path. */
  files: Record<string, string>
  /** The files to compile, in order. */
  sources: string[]
  /** The testbench module, or the circuit that a Python testbench runs. */
  top: string
  /** The path of the Python testbench. */
  python?: string
  /** The project's circuits with marks for coverage. */
  marked?: Record<string, string>
  /** What to print first. */
  log?: string[]
  /** Whether to return what it compiles to. */
  compiled?: boolean
}
export type Run = {
  /** The value change dump, if the simulation got to write one. */
  waves?: Uint8Array
  /** The marks that it reached. */
  marks?: string[]
  compiled?: string
  /** Why it did not run to its own end. */
  stopped?: 'compile' | 'failed' | 'full'
}

/**
 * Runs a Python testbench. It takes the functions of the simulator and gives
 * what the simulator calls: 0 at the start, -1 at the end, and the callbacks
 * that Python asked for. That returns 0 to go on.
 */
export type Python = (simulator: WebAssembly.Exports) => (callback: number) => number

const limit = 64 * 1024 * 1024
const libraries = ['system', 'v2005_math', 'va_math', 'v2009']
const own = 'weirdo_waves'

class Full extends Error {}

/** The build reads these as Verilog-2005, where words such as "bit" are free to use. */
const plain = (path: string) => path.endsWith('.v') && !isBench(path)
const systemWords =
  /\b(logic|bit|byte|int|always_(ff|comb|latch)|typedef|enum|struct|package|import|interface|unique|priority)\b/

/** Icarus puts "syntax error" alone after the line. Give every message a severity. */
const message = (line: string, files: Bench['files']) =>
  line
    .replace(/^([^:\s]+):(\d+): (syntax error)/, (_, path, number, text) => {
      const code = files[path]?.split('\n')[number - 1] ?? ''
      const hint = plain(path) && systemWords.test(code) ? '. SystemVerilog needs a .sv file' : ''
      return `${path}:${number}: error: ${text}${hint}`
    })
    .replace(
      /^(FATAL|ERROR|WARNING): ([^:\s]+:\d+): *(.*)/,
      (_, level, place, text) =>
        `${place}: ${level === 'WARNING' ? 'warning' : 'error'}: ${text || 'this assertion failed'}`,
    )
const hidden =
  /^($|VCD info: |\.icarus\/|VCD warning: \.icarus)|System task \(\$error\) cannot be synthesized|constant selects in always_/

/** Python drives the inputs of the circuit. */
const undriven = /has no drivers\.$/

function lines(print: (line: string) => void) {
  const file = new OpenFile(new File([]))
  let rest = ''
  const text = new TextDecoder()
  file.fd_write = (data: Uint8Array) => {
    const parts = (rest + text.decode(data, { stream: true })).split('\n')
    rest = parts.pop()!
    for (const line of parts) print(line)
    return { ret: 0, nwritten: data.length }
  }
  return {
    file: file as Fd,
    end() {
      if (rest) print(rest)
      rest = ''
    },
  }
}

type Job = Omit<Bench, 'top'> & { tops: string[]; record?: boolean }
type Print = (line: string) => void

/** The modules of `library` that `code` uses, such as the chip's LUT. */
function pick(library: string, code: string) {
  const names = (text: string) => text.match(/\b[A-Z]\w*/g) ?? []
  const wanted = new Set(names(code))
  if (!wanted.size) return ''
  const modules = new Map(
    parseFile('.icarus/library.v', library).modules.map((m) => [
      m.name,
      library.slice(m.from, m.to),
    ]),
  )
  let out = ''
  for (const name of wanted) {
    const text = modules.get(name)
    if (!text) continue
    out += text + '\n'
    for (const inner of names(text)) wanted.add(inner)
  }
  return out
}

/** Compile with Icarus Verilog. Returns how to run the result, unless it has errors. */
function compile(tools: Tools, job: Job, library: string, print: Print, python?: Python) {
  const { files, tops, record } = job
  let { sources } = job
  const root = new Folder([])
  const put = (path: string, text: string) => {
    const parts = path.split('/')
    const name = parts.pop()!
    let at = root as Folder
    for (const part of parts) {
      if (!at.contents.has(part)) at.contents.set(part, new Folder([]))
      at = at.contents.get(part) as Folder
    }
    at.contents.set(name, new File(encoder.encode(text)))
  }
  for (const [path, text] of Object.entries(files)) put(path, text)
  const primitives = pick(library, sources.map((path) => files[path]).join('\n'))
  // One file's settings must not reach the next.
  sources = sources.flatMap((path) =>
    plain(path) ? ['.icarus/plain.v', path, '.icarus/end.v'] : [path, '.icarus/next.v'],
  )
  if (primitives) sources = [...sources, '.icarus/library.v']

  root.contents.set(
    '.icarus',
    folder({
      ...Object.fromEntries([...libraries, 'cocotb'].map((name) => [name + '.vpi', ''])),
      'library.v': primitives,
      'plain.v': '`begin_keywords "1364-2005"\n',
      'end.v': '`end_keywords\n`default_nettype wire\n',
      'next.v': '`default_nettype wire\n',
      'waves.v': `\`begin_keywords "1364-2005"
module ${own};
  initial begin $dumpfile("waves.vcd"); $dumpvars(0, ${tops[0]}); end
endmodule
\`end_keywords
`,
      sources: [...sources, ...(record ? ['.icarus/waves.v'] : [])].join('\n') + '\n',
      defines: 'D:__ICARUS__=1\nI:fabric\nrelative include:true\n',
      config: [
        'basedir:/.icarus',
        ...libraries.map((name) => `module:/.icarus/${name}.vpi`),
        ...[
          '2012',
          'no-specify',
          'no-interconnect',
          'supported-assertions',
          'xtypes',
          'icarus-misc',
        ].map((flag) => 'generation:' + flag),
        // Python can wait for parts of a nanosecond.
        'timescale:1ns/' + (python ? '1ps' : '1ns'),
        'warnings:dfilps',
        ...tops.map((top) => 'root:' + top),
        ...(record ? ['root:' + own] : []),
        'functor:cprop',
        'functor:nodangle',
        'flag:DLL=vvp.tgt',
        'flag:VVP_EXECUTABLE=vvp',
        'iwidth:32',
        'widthcap:65536',
        'out:/.icarus/design.vvp',
        '',
      ].join('\n'),
    }),
  )

  const run = (tool: keyof Tools, args: string[]) => {
    let written = 0
    const output = lines((line) => {
      if (hidden.test(line) || (python && undriven.test(line))) return
      const text = message(line, files)
      // About the Verilog that the VHDL became.
      if (tool !== 'vvp' && /^[^:]+\.vhdl?:\d+: (?!error)/.test(text)) return
      print(text)
    })
    const wasi = new WASI(
      [tool, ...args],
      ['GPI_USERS=cocotb.vpi,weirdo_start', 'GPI_LOG_LEVEL=WARNING'],
      [new OpenFile(new File([])), output.file, output.file, mount(root)],
      { debug: false },
    )
    const imports = wasi.wasiImport as Record<string, (...args: number[]) => number>
    let callback: ReturnType<Python> | undefined
    const instance = new WebAssembly.Instance(tools[tool], {
      weirdo: { python: (id: number) => (callback ??= python!(instance.exports))(id) },
      wasi_snapshot_preview1: {
        ...imports,
        fd_write(fd: number, vectors: number, count: number, size: number) {
          const result = imports.fd_write(fd, vectors, count, size)
          const { buffer } = instance.exports.memory as WebAssembly.Memory
          written += new DataView(buffer).getUint32(size, true)
          if (tool === 'vvp' && written > limit) throw new Full()
          return result
        },
      },
    })
    try {
      return wasi.start(instance as never)
    } finally {
      output.end()
    }
  }

  if (
    run('ivlpp', ['-L', '-F/.icarus/defines', '-f/.icarus/sources', '-o/.icarus/design.i']) ||
    run('ivl', ['-C/.icarus/config', '--', '/.icarus/design.i'])
  )
    return
  const load = python ? ['-m/.icarus/cocotb.vpi'] : []
  return { root, vvp: () => run('vvp', ['-n', ...load, '/.icarus/design.vvp']) }
}

/** What the compiler says about a file's modules, with the project files they use. */
export function check(tools: Tools, job: Job, library = '') {
  const output: string[] = []
  compile(tools, job, library, (line) => output.push(line))
  return output
}

/** Compile a testbench with Icarus Verilog and run it. */
export function simulate(
  tools: Tools,
  { files, sources, top, marked, compiled: wanted }: Bench,
  print: Print,
  library = '',
  python?: Python,
): Run {
  // Record every signal, unless the project says what to record.
  const code = sources.map((path) => files[path].replace(/\/\*[^]*?\*\/|\/\/.*/g, '')).join('\n')
  const record = !/\$dumpvars\b/.test(code)
  const job = { files, sources, tops: [top], record }
  const marks: string[] = []
  let compiled: ReturnType<typeof compile>
  if (marked) {
    // The compiler speaks first. What it says about marks is not for the author.
    let said: string[] | undefined = []
    let start = ''
    const read = (line: string) => {
      if (said) return void said.push(line)
      const at = line.indexOf('\u0001')
      if (at < 0) print(start + line)
      else marks.push(line.slice(at + 1))
      // A mark can come after text without a line end.
      start = at < 0 ? '' : start + line.slice(0, at)
    }
    compiled = compile(tools, { ...job, files: { ...files, ...marked } }, library, read, python)
    if (compiled) said.forEach(print)
    said = undefined
  }
  const measured = !!compiled
  compiled ??= compile(tools, job, library, print, python)
  if (!compiled) return { stopped: 'compile' }
  const before = new Set(Object.keys(files))
  let stopped: Run['stopped']
  try {
    if (compiled.vvp()) stopped = 'failed'
  } catch (error) {
    if (!(error instanceof Full)) throw error
    stopped = 'full'
  }
  const waves = dump(compiled.root, '', before)
  const design = wanted && decoder.decode(read(compiled.root, '.icarus/design.vvp'))
  return { stopped, waves, ...(measured && { marks }), ...(design && { compiled: design }) }
}

function dump(at: Folder, prefix: string, skip: Set<string>): Uint8Array | undefined {
  for (const [name, entry] of at.contents as Map<string, Inode>) {
    if (entry instanceof Folder) {
      const found = dump(entry, prefix + name + '/', skip)
      if (found) return found
    } else if (
      entry instanceof File &&
      !skip.has(prefix + name) &&
      decoder.decode(entry.data.subarray(0, 5)) === '$date'
    )
      return entry.data
  }
}
