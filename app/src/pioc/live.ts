import type { Ask } from '../link'
import type { Files } from '../workspace'
import type { Timing } from './clocks'

/** A variable that the program shares with the sketch. */
export type Shared = {
  name: string
  /** Its type in Rust. */
  kind: string
  /** Its first register. */
  index: number
  bytes: number
  /** What it starts with, if the program sets that. */
  start: number[]
  /** Whether the program changes it. Otherwise only the sketch does. */
  written: boolean
}
/** A function that the sketch calls. */
export type Command = {
  name: string
  number: number
  /** The register of its first argument. The others and a `u16` result follow it. */
  index: number
  arguments: { name: string; kind: string; bytes: number }[]
  returns: string
}
/** What a sketch finds by its register or number. */
export type Interface = { shared: Shared[]; queues: Shared[]; commands: Command[] }
export type LiveProgram = Interface & {
  name: string
  path: string
  lines: [number, number]
  code: number[]
}
export type ProjectProgram = LiveProgram & Timing
export type Programs = {
  programs: ProjectProgram[]
  /** Files whose programs don't compile, and why. */
  broken: Record<string, string>
}
/** A program that was on the board, and what the sketch knows about it. */
type Known = LiveProgram & { sketch: Interface }
const known = (program: LiveProgram, sketch?: Interface): Known => {
  const { name, path, lines, code, shared, queues, commands } = program
  const own = { shared, queues, commands }
  return { name, path, lines, code, ...own, sketch: sketch ?? own }
}

export type LiveState = {
  /** The program on the board, if it's one of the project's. */
  program?: Known
  /** Whether the sketch uses the PIOC. */
  used: boolean
  running: boolean
  /** The shared registers. */
  registers: number[]
  /** The levels of IO0 and IO1. */
  levels: [number, number]
  /** How the project's program compares with the one on the board. */
  code: 'same' | 'changed' | 'broken' | 'missing'
  /** Why the board can't run the project's program. */
  problem?: string
  /** Commands and what they returned, the last one first. */
  log: { sent: string; reply?: string }[]
}

const version = '1'
/** Words in one request. */
const most = 12
/** Programs to remember. */
const memory = 12
const hex = (value: number, digits: number) => value.toString(16).padStart(digits, '0')
const bytesOf = (text: string) => (text.match(/../g) ?? []).map((byte) => parseInt(byte, 16))

/** As the board does it, FNV-1a over the words. */
export function hash(code: number[]) {
  let hash = 0x811c9dc5
  for (const word of code) hash = Math.imul(hash ^ word, 0x01000193) >>> 0
  return hash
}
const sameCode = (a: LiveProgram, b: LiveProgram) =>
  a.code.length === b.code.length && a.code.every((word, n) => word === b.code[n])
const samePlace = (a: Shared, b: Shared) =>
  a.name === b.name && a.index === b.index && a.kind === b.kind

/** Why a sketch that knows `sketch` can't use `next`. */
export function mismatch(sketch: Interface, next: Interface) {
  const variables = [...next.shared, ...next.queues]
  for (const old of [...sketch.shared, ...sketch.queues]) {
    if (variables.some((other) => samePlace(old, other))) continue
    const other = variables.find(({ name }) => name === old.name)
    return !other
      ? `The sketch uses ${old.name}, which is gone.`
      : other.kind !== old.kind
        ? `The sketch knows ${old.name} as ${old.kind}, and it's ${other.kind} now.`
        : `${old.name} moved to another register. Declare new variables after the others.`
  }
  for (const old of sketch.commands) {
    const other = next.commands.find(({ name }) => name === old.name)
    if (!other) return `The sketch calls ${old.name}, which is gone.`
    if (form(other) !== form(old))
      return `The sketch knows ${form(old)}, and it's ${form(other)} now.`
    if (other.number !== old.number || other.index !== old.index)
      return `${old.name} has another place. Add new commands after the others.`
  }
}
/** A command as Rust writes it. */
const form = ({ name, arguments: list, returns }: Command) =>
  `${name}(${list.map(({ kind }) => kind).join(', ')})` + (returns === '()' ? '' : ` -> ${returns}`)

/** The value in the registers. */
export function valueOf(
  { kind, index, bytes }: Pick<Shared, 'kind' | 'index' | 'bytes'>,
  registers: number[],
) {
  const own = registers.slice(index, index + bytes)
  if (kind.startsWith('[')) return own.join(', ')
  if (kind === 'bool') return own[0] ? 'true' : 'false'
  return String(own.reduceRight((value, byte) => value * 256 + byte, 0))
}

/** The bytes for what the user typed, or nothing when the variable can't have it. */
export function encode(
  { kind, bytes }: Pick<Shared, 'kind' | 'bytes'>,
  text: string,
): number[] | undefined {
  if (kind === 'bool') {
    const value = { true: 1, false: 0, 1: 1, 0: 0 }[text.trim()]
    return value === undefined ? undefined : [value]
  }
  const list = kind.startsWith('[')
  const numbers = (list ? text.split(/[\s,]+/).filter(Boolean) : [text.trim()]).map((word) =>
    word ? Number(word) : NaN,
  )
  const limit = list ? 256 : 256 ** bytes
  if (numbers.some((n) => !Number.isInteger(n) || n < 0 || n >= limit)) return
  if (list) return numbers.length === bytes ? numbers : undefined
  return Array.from({ length: bytes }, (_, n) => (numbers[0] >> (8 * n)) & 255)
}

/**
 * The PIOC program on the board. It runs beside the sketch, so the IDE can
 * replace it while the sketch goes on. See `crates/weird-hal-wch/src/pioc/live.rs`.
 */
export class Live {
  state: LiveState = {
    used: true,
    running: false,
    registers: Array(32).fill(0),
    levels: [0, 0],
    code: 'missing',
    log: [],
  }
  /** The project's programs, as they are now. */
  private now: Programs = { programs: [], broken: {} }
  private known: Known[]
  private listeners = new Set<() => void>()
  private busy: Promise<unknown> = Promise.resolve()
  private ask: Ask
  private remember: (known: Known[]) => void

  constructor(ask: Ask, known: Known[], remember: (known: Known[]) => void) {
    this.ask = ask
    this.known = known
    this.remember = remember
  }
  subscribe = (listener: () => void) => {
    this.listeners.add(listener)
    return () => void this.listeners.delete(listener)
  }
  read = () => this.state
  private set(next: Partial<LiveState>) {
    this.state = { ...this.state, ...next }
    for (const listener of this.listeners) listener()
  }
  private async request(text: string) {
    const answer = await this.ask(text)
    if (answer === '?')
      throw Error(
        'The board has another version of live changes. Build and upload this project, then try again.',
      )
    return answer
  }
  /** Changes to the board come one after the other. */
  private exclusive<T>(change: () => Promise<T>) {
    const done = this.busy.then(change)
    this.busy = done.catch(() => {})
    return done
  }

  /** The project has other programs now. */
  update(now: Programs) {
    this.now = now
    this.compare()
  }
  private next() {
    const { program } = this.state
    return (
      program && this.now.programs.find((p) => p.path === program.path && p.name === program.name)
    )
  }
  private compare() {
    const { program } = this.state
    if (!program) return this.set({ code: 'missing', problem: undefined })
    const next = this.next()
    if (!next)
      return this.set({
        code: 'broken',
        problem:
          this.now.broken[program.path] ?? `${program.path} doesn't have ${program.name} now.`,
      })
    if (sameCode(next, program)) return this.set({ code: 'same', problem: undefined })
    this.set({ code: 'changed', problem: mismatch(program.sketch, next) })
  }

  /** Find out which program the board runs. */
  identify() {
    return this.exclusive(async () => {
      const about = await this.request('q')
      if (about === 'n') return this.set({ used: false, running: false, program: undefined })
      if (about[1] !== version)
        throw Error(
          'The board has a newer version of live changes. Update the IDE, then try again.',
        )
      // Builds and changes first. They say what the sketch knows.
      const all = [...this.known, ...this.now.programs.map((program) => known(program))]
      const hashes = new Map<number, number>()
      const lengths = [...new Set(all.map(({ code }) => code.length))].sort((a, b) => b - a)
      let program: Known | undefined
      for (const length of lengths) {
        const answer = await this.request('h' + hex(length, 3))
        if (answer === 'n') break
        hashes.set(length, parseInt(answer.slice(1), 16))
        program = all.find((p) => p.code.length === length && hash(p.code) === hashes.get(length))
        if (program) break
      }
      this.set({ used: true, program })
      this.compare()
    })
  }

  /** Read the registers and the pins. */
  watch() {
    return this.exclusive(async () => {
      const about = await this.request('q')
      if (about === 'n') return this.set({ used: false, running: false, program: undefined })
      const [config, port] = bytesOf(about.slice(2))
      const halves = [await this.request('d0'), await this.request('d1')]
      if (halves.includes('n')) return
      const appeared = !this.state.used
      this.set({
        used: true,
        running: !!(config & 1),
        levels: [(port >> 4) & 1, (port >> 5) & 1],
        registers: halves.flatMap((half) => bytesOf(half.slice(2))),
      })
      return appeared
    })
  }

  /** Replace the program on the board with the project's. */
  load() {
    return this.exclusive(async () => {
      const { program, registers } = this.state
      const next = this.next()
      if (!program || !next || sameCode(next, program) || this.state.problem) return
      const { code } = next
      await this.request('l')
      for (let at = 0; at < code.length; at += most)
        await this.request(
          'w' +
            hex(at, 3) +
            code
              .slice(at, at + most)
              .map((word) => hex(word, 4))
              .join(''),
        )
      await this.request('g')
      // The sketch set these, and the program that starts again doesn't have them.
      for (const variable of next.shared) {
        const { index, bytes, start } = variable
        const old = program.shared.find((old) => samePlace(old, variable))
        if (!old || !start.length || variable.written || String(old.start) !== String(start))
          continue
        await this.put(index, registers.slice(index, index + bytes))
      }
      const loaded = known(next, program.sketch)
      this.keep([loaded])
      this.set({ program: loaded })
      this.compare()
    })
  }
  private keep(programs: Known[]) {
    this.known = keep(this.known, programs)
    this.remember(this.known)
  }
  private async put(index: number, bytes: number[]) {
    for (let at = 0; at < bytes.length; at += 16)
      await this.request(
        'e' +
          hex(index + at, 2) +
          bytes
            .slice(at, at + 16)
            .map((byte) => hex(byte, 2))
            .join(''),
      )
  }
  write({ index }: Shared, bytes: number[]) {
    return this.exclusive(() => this.put(index, bytes))
  }
  /** Send a byte to the program, and wait at most so long for its reply. */
  private async transact(sent: number, ms: number) {
    if ((await this.request('c' + hex(sent, 2))) !== 'c') return
    const end = performance.now() + ms
    do {
      const answer = await this.request('r')
      if (answer !== 'rx') return parseInt(answer.slice(1), 16)
      await new Promise((done) => setTimeout(done, 5))
    } while (performance.now() < end)
  }
  private tell(sent: string, reply?: string) {
    this.set({ log: [{ sent, reply }, ...this.state.log].slice(0, 20) })
  }
  send(byte: number) {
    return this.exclusive(async () => {
      const reply = await this.transact(byte, 100)
      this.tell(String(byte), reply?.toString())
    })
  }
  /** Call a command with what the user typed. */
  call({ name, number, index, arguments: list, returns }: Command, words: string[]) {
    const bytes = list.map((argument, n) => encode(argument, words[n] ?? ''))
    if (bytes.includes(undefined)) return
    return this.exclusive(async () => {
      const all = bytes.flatMap((own) => own!)
      await this.put(index, all)
      const byte = await this.transact(number, 1000)
      const sent = `${name}(${words.map((word) => word.trim()).join(', ')})`
      if (byte === undefined) return this.tell(sent)
      if (returns === '()') return this.tell(sent, 'done')
      if (returns !== 'u16')
        return this.tell(sent, valueOf({ kind: returns, index: 0, bytes: 1 }, [byte]))
      const at = index + all.length
      const registers = this.state.registers.slice()
      for (const half of new Set([at >> 4, (at + 1) >> 4])) {
        const own = bytesOf((await this.request('d' + half)).slice(2))
        registers.splice(half * 16, 16, ...own)
      }
      this.tell(sent, valueOf({ kind: 'u16', index: at, bytes: 2 }, registers))
    })
  }
}

const keep = (known: Known[], programs: Known[]) =>
  [
    ...programs,
    ...known.filter((old) => !programs.some((p) => p.path === old.path && sameCode(p, old))),
  ].slice(0, memory)

const key = (project: string) => 'weirdo:live:' + project
export function readKnown(project: string): Known[] {
  try {
    return JSON.parse(localStorage.getItem(key(project)) ?? '[]')
  } catch {
    return []
  }
}
export const writeKnown = (project: string, known: Known[]) =>
  localStorage.setItem(key(project), JSON.stringify(known))
/** A build has these programs, and its sketch knows their variables and commands. */
export const rememberBuild = (project: string, { programs }: Programs) =>
  writeKnown(
    project,
    keep(
      readKnown(project),
      programs.map((program) => known(program)),
    ),
  )

/** The files that have programs. */
export const programFiles = (files: Files): Files =>
  Object.fromEntries(Object.entries(files).filter(([path]) => /\.(asm|inc|rs)$/i.test(path)))
