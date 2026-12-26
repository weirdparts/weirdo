import wasm from '../weirdo-core.wasm?url'
import type { Covered } from './coverage/changed'
import type { CoverageReport } from './coverage/store'
import type { Profile, Pack, Target, Runtime } from './boards'
import type { Diagnostic } from './build'
import type { Files } from './workspace'
import type { Design } from './fabric/engine'
import type { Report as CircuitReport } from './circuit/report'
import type { Pins } from './capture/pins'
import type { Wire } from './pioc/program'
import { programFiles, type Programs } from './pioc/live'
import type { Recorder } from './capture/record'
import type { Check } from './prove/run'
import type { BoardComparison, BoardRecording } from './capture/compare'
import type { BuiltComparison } from './simulation/built'
import { isCircuit, isRaw, isVhdl } from './verilog/files'

type Api = {
  memory: WebAssembly.Memory
  input: (size: number) => number
  execute: () => number
  output: () => number
}

export type MonitorOptions = { baud: number; seconds?: number; noInput: boolean; log?: string }
export type ImageRequest = { action: 'image'; file: string; ram: boolean }
export type Plan =
  | ImageRequest
  | { action: 'read'; file: string; path: string; binary: boolean }
  | { text: string }
  | { action: 'boards' | 'ports' | 'prune' | 'build' | 'flash' | 'run' | 'sync' }
  | { action: 'circuit'; json: boolean }
  | { action: 'sim'; testbench?: string; waves: boolean; coverage: boolean; built: boolean }
  | { action: 'pioc'; waves: boolean; simulation: PiocRun }
  | { action: 'prove'; file?: string | null; clocks: number }
  | { action: 'init'; target: Target; name: string; runtime: Runtime }
  | {
      action: 'info'
      target: Target | 'aria'
      initiate?: boolean
      layout?: string
      options?: boolean
    }
  | { action: 'erase'; target: 'diretta'; packet: number[]; initiate?: false }
  | { action: 'erase'; target: 'chiare'; sectors: number; initiate?: boolean }
  | ({ action: 'monitor'; target: Target } & MonitorOptions)
  | { action: 'write'; path: string; bytes: number[]; binary: boolean; note?: string }
  | { action: 'packages'; changes: Files; message: string; sync: boolean }
  | {
      action: 'inputs'
      roots: string[]
      /** Headers of the PIOC programs that a sketch includes. */
      headers?: Files
    }
  | {
      action: 'fetch'
      name: string
      version?: string
      url?: string
      offline: boolean
      folder: string
    }

type Catalog = { commands: Record<string, Catalog>; flags: string[] }
let api: Api
let loading: Promise<void> | undefined
let root: Catalog

export function loadCli() {
  return (loading ??= (async () => {
    const response = await fetch(wasm)
    if (!response.ok) throw Error('Missing Weirdo CLI. Reload the IDE.')
    const result = await WebAssembly.instantiate(await response.arrayBuffer())
    api = result.instance.exports as unknown as Api
    root = invoke<Catalog>({ catalog: true })
  })().catch((e) => {
    loading = undefined
    throw e
  }))
}

// The call is synchronous after loading. USB pickers must still run in the
// keyboard activation that submitted the command.
function invoke<T>(request: unknown): T {
  const input = new TextEncoder().encode(JSON.stringify(request))
  const ptr = api.input(input.length)
  if (!ptr) throw Error('CLI snapshot exceeds 16 MiB.')
  new Uint8Array(api.memory.buffer, ptr, input.length).set(input)
  const size = api.execute()
  const result = JSON.parse(
    new TextDecoder().decode(new Uint8Array(api.memory.buffer, api.output(), size)),
  )
  if (result.error) throw Error(result.error)
  return result
}

export function inspectProject(text: string) {
  return invoke<Profile & { environment: string }>({ inspect: true, files: { 'weird.toml': text } })
}

function configurationFiles(files: Files) {
  return Object.fromEntries(
    Object.entries(files).filter(
      ([path]) =>
        path === 'weird.toml' ||
        path.startsWith('boards/') ||
        path === 'weird.lock' ||
        isCircuit(path) ||
        path.endsWith('/library.properties'),
    ),
  )
}
/** A path between registers that may take more clocks, or that is not timed. */
export type TimingRule = {
  /** Every register, unless the rule names some. */
  from: string | null
  to: string
  /** None if the path is not timed. */
  clocks: number | null
  /** Where it is in `weird.toml`. */
  line: number
}
type Report = {
  rustFlash?: boolean
  diagnostics: Diagnostic[]
  environment?: string
  wrongBoard?: boolean
  capture?: Recorder | null
  /** The pins that the program can record. */
  pins?: Pins | null
  /** What `[fabric.timing]` allows. */
  rules?: TimingRule[]
  /** Whether the board file has `[pioc]`, on a CH32. */
  pioc?: boolean | null
  /** `live = true` lets the IDE change the PIOC's program on the board. */
  live?: boolean
}
export function validateConfig(board: Pack, files: Files): Report {
  try {
    return invoke<Report>({
      validate: true,
      base: board.project,
      target: board.id,
      files: configurationFiles(files),
    })
  } catch (error) {
    return {
      diagnostics: [{ path: 'weird.toml', line: 1, column: 1, message: (error as Error).message }],
    }
  }
}

/** `weird.toml` with a timing rule added, changed or removed. */
export function editRule(
  files: Files,
  rule: Omit<TimingRule, 'line'> & { environment: string; remove?: boolean },
): Files {
  const path = 'weird.toml'
  return { [path]: invoke<{ text: string }>({ rule, files: { [path]: files[path] } }).text }
}

/** Verilog with the space where it belongs. Throws if the code isn't complete. */
export async function formatVerilog(text: string) {
  await loadCli()
  return invoke<{ text: string }>({ format: text }).text
}

/** Rewrite the assertions that Icarus Verilog does not know, line for line. */
export async function plainAssertions(files: Files): Promise<{
  files: Files
  problems: Diagnostic[]
}> {
  const found = Object.entries(files).filter(
    ([path, text]) => path.endsWith('.sv') && /\b(property|clocking)\b/.test(text),
  )
  if (!found.length) return { files, problems: [] }
  await loadCli()
  const plain = invoke<{ files: Files; problems: Diagnostic[] }>({
    assertions: Object.fromEntries(found),
  })
  return { files: { ...files, ...plain.files }, problems: plain.problems }
}

/** The project's files with their VHDL in Verilog, which says where each line was. */
export async function translateVhdl(files: Files) {
  if (!Object.entries(files).some(([path, text]) => isRaw(path, text)))
    return { files, problems: [] }
  await loadCli()
  const { files: translated, problems } = invoke<{ files: Files; problems: Diagnostic[] }>({
    vhdl: {},
    files,
  })
  const rest = Object.entries(files).filter(([path]) => !isVhdl(path))
  return { files: { ...Object.fromEntries(rest), ...translated }, problems }
}
/** The same for one testbench, with the files that it needs in order. */
export async function simulatedVhdl(files: Files, bench: string) {
  await loadCli()
  const result = invoke<{ files: Files; sources: string[]; top?: string; log: string[] }>({
    vhdl: { bench },
    files,
  })
  const rest = Object.entries(files).filter(([path]) => !isVhdl(path))
  return { ...result, files: { ...Object.fromEntries(rest), ...result.files } }
}

/** Verilog that notes which lines run, line for line. */
export async function markCoverage(files: Files) {
  await loadCli()
  return invoke<{ files: Files }>({ cover: {}, files }).files
}
/** What simulations of `files` did not reach. */
export function coverageReport(files: Files, runs: Covered[]) {
  return invoke<{ report: CoverageReport; text: string }>({ cover: { runs }, files })
}

/** The netlist of a module that is being proved. */
export type ProofCircuit = { module: string; modules: CircuitReport['modules'] }
/** A Yosys script that a proof needs, in a folder that keeps its files. */
export type ProofRun = {
  title: string
  script: string
  files: Files
  read: string[]
  seconds: number
}
export type ProofOutput = { files?: Files; error?: string; timeout?: boolean }
type ProofStep = {
  state: unknown
  step: {
    circuit: ProofCircuit | null
    checks: Check[]
    problem: string | null
    run: ProofRun | null
  }
}
/** Start a proof, or go on with what the last script left. */
export function proofStep(
  board: Pack,
  prove: { file?: string; clocks?: number } | { state: unknown; output: ProofOutput },
  files: Files = {},
) {
  return invoke<ProofStep>({
    prove,
    base: board.project,
    target: board.id,
    files: configurationFiles(files),
  })
}

type ComparisonStep = {
  state: unknown
  step: { run: ProofRun | null; bench: string | null; result: BoardComparison | null }
}
/** Start to compare a recording, or go on with what the last script or simulation left. */
/** What a PIOC program did in the simulator. */
export type PiocRun = {
  program: string
  path: string
  lines: [number, number]
  /** As a VCD file. */
  waves: string
  report: string[]
  errors: string[]
  /** What talks on the pins, from the `sim:` lines. */
  wires: Wire[]
}
/** Run the PIOC program with a name, or else the one at a line of the file. */
export const runPioc = (files: Files, path: string, line: number, program?: string) =>
  invoke<PiocRun>({ pioc: { path, line, program }, files })

/** Compile every PIOC program of a project. */
export const listPrograms = (files: Files) =>
  invoke<Programs>({ programs: true, files: programFiles(files) })

export function comparisonStep(
  board: Pack,
  compare: { recording: BoardRecording } | { state: unknown; output: ProofOutput },
  files: Files = {},
) {
  return invoke<ComparisonStep>({
    compare,
    base: board.project,
    target: board.id,
    files: configurationFiles(files),
  })
}

type BuiltStep = {
  state: unknown
  step: {
    run: ProofRun | null
    synthesis: { title: string; source: string; settings: Record<string, string> } | null
    /** Files to simulate in place of the project's. */
    simulate: Files | null
    result: BuiltComparison | null
  }
}
/** Start to check the built circuit, or go on with what the last step left. */
export function builtStep(
  board: Pack,
  built: { state?: unknown; output?: ProofOutput },
  files: Files = {},
) {
  return invoke<BuiltStep>({
    built,
    base: board.project,
    target: board.id,
    files: configurationFiles(files),
  })
}

export type Circuit = {
  /** The generated `board.rs` of a Rust project. */
  board?: string | null
  /** What the runtime of a sketch or Python reads instead. */
  assembly?: string | null
  /** Linker symbols that choose MicroPython's drivers. */
  links?: string[] | null
  /** The memory layout, with each driver where there is room. */
  linker?: string | null
  clock_hz?: number
  /** The circuit has USB, for Serial and automatic uploads. */
  usb?: boolean
  circuit?: Design & {
    /** The project uses the starter's circuit, which is built already. */
    packaged: boolean
    addresses: [string, number][]
    /** Yosys commands for the netlist that the schematic shows. */
    schematic: string
    synthesis: Record<string, string>
  }
}
export function circuit(board: Pack, files: Files) {
  return invoke<Circuit>({
    circuit: true,
    base: board.project,
    target: board.id,
    files: configurationFiles(files),
  })
}
export function reportCircuit(
  board: Pack,
  files: Files,
  report: { mapped: string; netlist: string; log: string; layout: string },
) {
  return invoke<{ text: string; report: CircuitReport }>({
    circuit: true,
    report,
    base: board.project,
    target: board.id,
    files: configurationFiles(files),
  })
}
/** A build log, with the synthesized netlist if the circuit is only too slow. */
export type CircuitError = Error & { mapped?: string }
/** Yosys' error in a failed circuit build, at its line in the project's own Verilog. */
export function explainCircuit(board: Pack, files: Files, { message, mapped }: CircuitError) {
  return invoke<{ text: string | null }>({
    circuit: true,
    explain: message,
    mapped,
    base: board.project,
    target: board.id,
    files: configurationFiles(files),
  }).text
}

export function plan(
  args: string[],
  cwd: string,
  board: Pack,
  files: Files,
  binary?: Record<string, number[]>,
  inputs = false,
  imported: string[] = [],
) {
  const snapshot = Object.fromEntries(
    Object.entries(files).filter(
      ([path]) =>
        path.endsWith('.toml') ||
        isCircuit(path) ||
        path === 'weird.lock' ||
        path.endsWith('/library.properties') ||
        args.includes('pioc') ||
        // A build compiles the PIOC programs that the sketch includes.
        (inputs && board.id === 'chiare' && path.startsWith('src/')),
    ),
  )
  return invoke<Plan>({
    args,
    cwd,
    target: board.id,
    files: snapshot,
    binary,
    inputs,
    imported,
    base: board.project,
  })
}
export function completions(tokens: string[]) {
  let node = root
  for (let i = 0; i < tokens.length; i++) {
    const word = tokens[i]
    if (['--board', '--env', '--port', '--device'].includes(word)) {
      i++
      continue
    }
    if (word === 'help') continue
    if (Object.hasOwn(node.commands, word)) node = node.commands[word]
  }
  return [...Object.keys(node.commands), ...node.flags]
}

export type DeviceCommand = Extract<Plan, { action: 'info' | 'erase' | 'monitor' }>
export function eraseReply(bytes: Uint8Array) {
  return invoke<{ text: string }>({ erase_response: Array.from(bytes) }).text
}
