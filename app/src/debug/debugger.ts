import type { Ask } from '../link.ts'
import type { Call, Program, Step, Value, Want } from './program.ts'

/** What the debugger can do on a board. */
export type Limits = {
  board: string
  /** Breakpoints that its processor can hold. */
  breakpoints: number
  /** It can stop the program when a variable changes. */
  watches: boolean
}
export const limits: Record<string, Limits | undefined> = {
  chiare: { board: 'Chiare', breakpoints: 3, watches: false },
  diretta: { board: 'Diretta', breakpoints: 6, watches: true },
}
/** Words in one answer. */
const words = 6
const version = '1'

const hex = (value: number, digits = 8) => (value >>> 0).toString(16).padStart(digits, '0')
const numbers = (text: string) => (text.match(/.{8}/g) ?? []).map((word) => parseInt(word, 16))
const sleep = (ms: number) => new Promise((done) => setTimeout(done, ms))

export type Breakpoint = {
  path: string
  /** The line that the user chose. */
  line: number
}
export type Placed = {
  /** The line with code, where the program stops. */
  line?: number
  /** Why the program does not stop here. */
  problem?: string
}
export type Watch = { name: string; at: number; size: number }
export type Why =
  | { kind: 'start' | 'breakpoint' | 'step' | 'pause' }
  | { kind: 'changed'; name: string }
  | { kind: 'crash'; message: string }
export type State =
  | { status: 'connecting' | 'running' | 'stepping' }
  | {
      status: 'stopped'
      why: Why
      stack: Call[]
      /** The chosen call. */
      index: number
      variables?: Value[]
      globals?: Value[]
    }
  | { status: 'ended'; error?: string }

/** Mark what changed since `before`, inside objects too. */
function mark(values: Value[], before?: Value[]): Value[] {
  return values.map((value) => {
    const old = before?.find((v) => v.name === value.name)
    return {
      ...value,
      changed: !!old && old.value !== value.value,
      children: value.children && mark(value.children, old?.children),
    }
  })
}

type Stop = {
  halted: boolean
  number: number
  reason: string
  pc: number
  detail: [number, number]
}

/** What went wrong, in words, from the processor's cause of a trap. */
export function crash(cause: number, address: number) {
  const at = '0x' + hex(address)
  if (cause === 5 || cause === 13) return `The program read ${at}, where there is no memory.`
  if (cause === 7 || cause === 15) return `The program wrote to ${at}, which it cannot change.`
  if (cause === 4 || cause === 6)
    return `The program used ${at} for a value that cannot start there.`
  if (cause === 1 || cause === 12)
    return `The program jumped to ${at}, where there is no code. A function pointer or the stack may be damaged.`
  if (cause === 2)
    return 'The program reached an instruction that does not exist. A function without a return value or a damaged stack can cause this.'
  return `The processor stopped the program (cause ${cause}, ${at}).`
}

/**
 * Runs a debug build on the board. The debugger in the program does the
 * stopping, `Program` knows the source, and this class connects them.
 */
export class Debugger {
  state: State = { status: 'connecting' }
  /** Where each breakpoint ended up, by `path:line`. */
  placed = new Map<string, Placed>()
  /** The board refuses to go on from a stop that is not the last one. */
  private stop: Stop = { halted: false, number: 0, reason: 'e', pc: 0, detail: [0, 0] }
  private breakpoints: Breakpoint[] = []
  private watches: Watch[] = []
  private slots: string[]
  /** Variables at the last stop, by function. `*` has those of the whole program. */
  private before = new Map<string, Value[]>()
  private latest = new Map<string, Value[]>()
  private listeners = new Set<() => void>()
  private ended = false
  private ask: Ask
  private program: Program
  private limits: Limits

  constructor(ask: Ask, program: Program, limits: Limits) {
    this.ask = ask
    this.program = program
    this.limits = limits
    this.slots = Array(limits.breakpoints).fill('')
  }
  subscribe = (listener: () => void) => {
    this.listeners.add(listener)
    return () => void this.listeners.delete(listener)
  }
  read = () => this.state
  private set(state: State) {
    this.state = state
    for (const listener of this.listeners) listener()
  }

  /** Attach to the program, which waits for this before it starts. */
  async start(breakpoints: Breakpoint[]) {
    this.breakpoints = breakpoints
    try {
      let stop = await this.query()
      for (let wait = 0; !stop.halted && wait < 20; wait++) {
        await sleep(25)
        stop = await this.query()
      }
      if (!stop.halted) {
        // It has started already. Stop it where it is.
        await this.ask('p')
        stop = await this.stopped(stop.number)
      }
      await this.place()
      if (stop.reason === 'e' && this.slots.some(Boolean)) await this.run('')
      else if (stop.reason === 'e') await this.step('begin')
      else await this.show(stop)
    } catch (error) {
      this.end(error as Error)
    }
  }
  /** Leave the program running, without breakpoints. */
  async detach() {
    if (this.ended) return
    try {
      for (const [slot, at] of this.slots.entries()) if (at) await this.ask('b' + slot)
      const stop = await this.query()
      if (stop.halted) await this.ask('c' + hex(stop.number, 2))
    } catch {
      // The board is gone.
    }
    this.end()
  }
  end(error?: Error) {
    if (this.ended) return
    this.ended = true
    this.set({ status: 'ended', error: error?.message })
  }

  resume = () => this.act(() => this.run(''))
  over = () => this.act(() => this.step('over'))
  into = () => this.act(() => this.step('into'))
  out = () => this.act(() => this.step('out'))
  pause = async () => {
    if (this.state.status !== 'stopped' && !this.ended) await this.ask('p').catch(() => {})
  }
  /** Run to a line, wherever other breakpoints are. */
  to = (path: string, line: number) =>
    this.act(async () => {
      const { at } = this.program.ask<{ at: number[] }>({ breakpoint: { path, line } })
      await this.run('u' + hex(at[0]) + hex(0))
    })
  private async act(use: () => Promise<void>) {
    if (this.state.status !== 'stopped') return
    try {
      await use()
    } catch (error) {
      this.end(error as Error)
    }
  }

  async setBreakpoints(breakpoints: Breakpoint[], watches: Watch[]) {
    this.breakpoints = breakpoints
    this.watches = watches
    if (!this.ended && this.state.status !== 'connecting') await this.place()
    this.set({ ...this.state })
  }

  /** Give each address a place in the processor. */
  private async place() {
    this.placed.clear()
    const { board, breakpoints: most } = this.limits
    const wanted: string[] = this.watches.map((watch) => 'd' + hex(watch.at))
    for (const { path, line } of this.breakpoints) {
      const key = path + ':' + line
      try {
        const found = this.program.ask<{ line: number; at: number[] }>({
          breakpoint: { path, line },
        })
        const added = found.at.map((at) => 'c' + hex(at)).filter((at) => !wanted.includes(at))
        if (wanted.length + added.length > most)
          this.placed.set(key, {
            line: found.line,
            problem: `${board} can hold ${most} breakpoints at a time.`,
          })
        else {
          wanted.push(...added)
          this.placed.set(key, { line: found.line })
        }
      } catch (error) {
        this.placed.set(key, { problem: (error as Error).message + '.' })
      }
    }
    for (let slot = 0; slot < most; slot++) {
      const keep = wanted.indexOf(this.slots[slot])
      if (keep >= 0) wanted.splice(keep, 1)
      else if (this.slots[slot]) {
        await this.ask('b' + slot)
        this.slots[slot] = ''
      }
    }
    for (const at of wanted) {
      const slot = this.slots.indexOf('')
      this.slots[slot] = at
      await this.ask('b' + slot + at)
    }
  }

  private async query(): Promise<Stop> {
    const answer = await this.ask('q')
    if (answer[1] !== version || answer.length < 6)
      throw Error('The program has another version of the debugger. Build it again.')
    const [pc = 0, ...detail] = numbers(answer.slice(6))
    this.stop = {
      halted: answer[2] === 'h',
      number: parseInt(answer.slice(3, 5), 16),
      reason: answer[5],
      pc,
      detail: detail as [number, number],
    }
    return this.stop
  }
  /** Wait for the stop after number `before`. */
  private async stopped(before: number) {
    for (let wait = 0; ; wait++) {
      const stop = await this.query()
      if (stop.halted && stop.number !== before) return stop
      if (this.ended) throw Error('Debugging ended.')
      // Steps end at once. A program that runs can take all day.
      if (wait > 4) await sleep(Math.min(10 * wait, 80))
    }
  }
  private async go(how: string) {
    const { number } = this.stop
    await this.ask('c' + hex(number, 2) + how)
    return this.stopped(number)
  }
  private async run(how: string) {
    this.set({ status: 'running' })
    this.program.ask('running')
    await this.show(await this.go(how))
  }
  private async step(kind: Step) {
    this.set({ status: 'stepping' })
    await this.registers()
    let next = await this.answer<{ go?: string; index?: number }>({ step: kind })
    while (next.go) {
      const stop = await this.go(next.go)
      if (stop.reason !== 's') return this.show(stop)
      await this.registers()
      next = await this.answer('stepped')
    }
    await this.show({ ...this.stop, reason: 's' }, next.index)
  }

  /** Tell `Program` the registers of the stopped program. */
  private async registers() {
    const all: number[] = []
    while (all.length < 33) {
      const more = numbers((await this.ask('g' + hex(all.length, 2))).slice(3))
      if (!more.length) throw Error('The program went on without the debugger.')
      all.push(...more)
    }
    this.program.ask({ stopped: all })
  }
  /** Ask `Program`, and read the memory that it needs to answer. */
  private async answer<T>(question: Parameters<Program['ask']>[0]): Promise<T> {
    for (let round = 0; round < 64; round++) {
      const answer = this.program.ask<T | Want>(question)
      if (!(answer as Want).want) return answer as T
      for (const [from, count] of (answer as Want).want) await this.fetch(from, count)
    }
    throw Error('This value needs too much memory to show.')
  }
  private async fetch(from: number, count: number) {
    for (let done = 0; done < count;) {
      const at = from + 4 * done
      const answer = await this.ask('m' + hex(at) + Math.min(words, count - done))
      const found: (number | null)[] = numbers(answer.slice(9).replace('x', ''))
      if (answer.endsWith('x')) found.push(null)
      if (!found.length) throw Error('The board sent no memory.')
      this.program.ask({ memory: { at, words: found } })
      done += found.length
    }
  }

  private async show(stop: Stop, at = 0) {
    this.stop = stop
    await this.registers()
    const why = await this.why(stop)
    const { stack } = await this.answer<{ stack: Call[] }>('stack')
    // Start at the project's own code, not in a function that it called.
    const index = Math.max(
      0,
      stack.findIndex((call, index) => call.path && index >= at),
    )
    for (const [of, values] of this.latest) this.before.set(of, values)
    this.latest.clear()
    this.set({ status: 'stopped', why, stack, index })
    await this.values(index)
  }
  /** Show the variables of another call. */
  select = async (index: number) => {
    if (this.state.status !== 'stopped') return
    this.set({ ...this.state, index, variables: undefined })
    await this.values(index).catch((error) => this.end(error))
  }
  private async values(index: number) {
    const { stack } = this.state as State & { stack: Call[] }
    const compared = (of: string, values: Value[]) => {
      const marked = mark(values, this.before.get(of))
      this.latest.set(of, values)
      return marked
    }
    const { variables } = await this.answer<{ variables: Value[] }>({ variables: index })
    if (this.state.status === 'stopped' && this.state.index === index)
      this.set({ ...this.state, variables: compared(stack[index]?.name ?? '', variables) })
    const globals = (await this.answer<{ variables: Value[] }>('globals')).variables
    if (this.state.status === 'stopped')
      this.set({ ...this.state, globals: compared('*', globals) })
  }
  private async why({ reason, detail }: Stop): Promise<Why> {
    if (reason === 'f') return { kind: 'crash', message: crash(detail[0], detail[1]) }
    if (reason === 'x') {
      const at = await this.answer<{ file: string; line: number }>({ panic: detail[0] })
      return { kind: 'crash', message: `The program panicked at line ${at.line} of ${at.file}.` }
    }
    if (reason === 'w') {
      const watch = this.watches.find((w) => w.at === detail[0])
      return { kind: 'changed', name: watch?.name ?? '0x' + hex(detail[0]) }
    }
    return {
      kind: ({ e: 'start', b: 'breakpoint', p: 'pause' } as const)[reason] ?? 'step',
    }
  }

  /** Change a number in memory and show the new values. */
  async write([at, size]: [number, number], value: number) {
    if (this.state.status !== 'stopped') return
    const word = at & ~3
    const [old] = numbers((await this.ask('m' + hex(word) + '1')).slice(9))
    const shift = 8 * (at & 3)
    const mask = size >= 4 ? 0xffffffff : ((1 << (8 * size)) - 1) << shift
    await this.ask('u' + hex(word) + hex((old & ~mask) | ((value << shift) & mask)))
    this.program.ask({ memory: { at: word, words: [(old & ~mask) | ((value << shift) & mask)] } })
    await this.values(this.state.index)
  }
}
