import { parse, type Waves } from '../simulation/vcd.ts'
import type { Ask } from '../link.ts'

/** What the recorder in the circuit is made for. `weirdo-core` reads it from `weird.toml`. */
export type Recorder = {
  key: number
  /** Clocks per second. */
  hz: number
  samples: number
  /** From the lowest bit of a sample. */
  signals: { name: string; width: number }[]
  /** The signals that the IDE can set. */
  controls: { name: string; width: number }[]
}
export type CaptureSettings = {
  /** The names of the signals to record. */
  signals: string[]
  /** Record around the moment when a signal gets this value, or right away. */
  trigger?: { signal: string; value: number }
  /** Clocks from one sample to the next. */
  every: number
  /** Samples to keep from before the trigger. */
  before: number
}
export type Recording = {
  samples: number[]
  trigger?: number
  /** The IDE has set a signal, so the circuit isn't doing what its Verilog says. */
  held: boolean
}
export type Phase = 'waiting' | 'recording' | 'reading'

const status = 0
const mask = 1
const value = 2
const timing = 3
const positions = 5
const chosen = 6
/** What these registers are to a circuit with controls. */
const selected = 5
const held = 6
const level = 7
/** The bits of a sample. */
export const sampleBits = 18
const hex = (number: number, digits = 8) => (number >>> 0).toString(16).padStart(digits, '0')
/** Samples in one answer. */
const most = 6

/** Whether a circuit leads more signals to the recorder than fit in a sample. */
export const choosable = (signals: { width: number }[]) =>
  signals.reduce((sum, { width }) => sum + width, 0) > sampleBits

/** What a sample has when only these signals are recorded. */
export function recorded({ signals }: Recorder, names: string[]) {
  return choosable(signals) ? signals.filter(({ name }) => names.includes(name)) : signals
}

/** The registers of the project's recorder on the board. */
async function connect(ask: Ask, key: number) {
  const request = async (text: string) => {
    const answer = await ask(text)
    if (answer === 'n')
      throw Error(
        'The circuit on the board records no signals. Build and upload this project, then try again.',
      )
    if (answer === '?')
      throw Error(
        'The board has another version of the recorder. Build and upload this project, then try again.',
      )
    return answer
  }
  const read = async (register: number) => parseInt((await request('r' + register)).slice(2), 16)
  const write = (register: number, number: number) => request('w' + register + hex(number))

  if ((await read(mask)) !== key)
    throw Error('The board runs another circuit. Build and upload this project, then try again.')
  return { request, read, write }
}

export async function record(
  ask: Ask,
  recorder: Recorder,
  { signals, trigger, every, before }: CaptureSettings,
  stop: AbortSignal,
  progress: (phase: Phase) => void,
): Promise<Recording> {
  const { key, samples: size } = recorder
  const { request, read, write } = await connect(ask, key)
  await write(status, 0)
  const taken = recorded(recorder, signals)
  if (choosable(recorder.signals))
    await write(
      chosen,
      recorder.signals.reduce((bits, s, n) => bits + (taken.includes(s) ? 2 ** n : 0), 0),
    )
  let shift = 0
  let bits = 0
  let wanted = 0
  for (const { name, width } of taken) {
    if (name === trigger?.signal) {
      bits = (2 ** width - 1) << shift
      wanted = trigger.value << shift
    }
    shift += width
  }
  await write(mask, bits)
  await write(value, wanted)
  const after = size - 1 - (bits ? before : 0)
  await write(timing, after * 2 ** 16 + every - 1)
  await write(status, 1)
  let state: number
  do {
    await new Promise((done) => setTimeout(done, 50))
    if (stop.aborted) await write(status, 0)
    state = await read(status)
    progress(state & 2 ? 'recording' : 'waiting')
  } while (!(state & 4) && !stop.aborted)

  progress('reading')
  const place = await read(positions)
  const next = place & (size - 1)
  const full = place >>> 31
  const count = full ? size : next
  if (!count) throw Error('Stopped before the first sample.')
  const first = full ? next : 0
  const memory: number[] = []
  for (let at = 0; at < size; at += most) {
    const n = Math.min(most, size - at)
    if (!full && at >= next) break
    const answer = (await request('s' + hex(at, 3) + hex(n, 1))).slice(5)
    for (let i = 0; i < n; i++) memory.push(parseInt(answer.slice(8 * i, 8 * i + 8), 16))
  }
  return {
    samples: Array.from({ length: count }, (_, i) => memory[(first + i) % size]),
    trigger: state & 2 ? (((place >>> 16) & (size - 1)) - first + size) % size : undefined,
    held: recorder.controls.length > 0 && (await read(held)) !== 0,
  }
}

/** What a control is now, and whether the IDE has set it. */
export type Level = { value: number; held: boolean }

/**
 * Show what the controls are until `stop`. `changes` has the values to set by
 * control, or undefined to let the circuit drive it again.
 */
export async function control(
  ask: Ask,
  { key, controls }: Recorder,
  changes: Map<number, number | undefined>,
  stop: AbortSignal,
  show: (levels: Level[]) => void,
) {
  const { read, write } = await connect(ask, key)
  const select = (n: number, keep: boolean) => write(selected, n + (keep ? 256 : 0))
  while (!stop.aborted) {
    for (const [n, value] of changes) {
      changes.delete(n)
      await select(n, value !== undefined)
      if (value !== undefined) await write(level, value)
    }
    const values: number[] = []
    for (let n = 0; n < controls.length && !changes.size; n++) {
      await select(n, true)
      values.push(await read(level))
    }
    if (values.length < controls.length) continue
    const set = await read(held)
    if (!changes.size) show(values.map((value, n) => ({ value, held: !!((set >>> n) & 1) })))
    await new Promise((done) => setTimeout(done, 100))
  }
}

/** The recording as a value change dump, the format of the waveform viewer. */
export function waves(
  hz: number,
  signals: Recorder['signals'],
  samples: number[],
  every: number,
): Waves {
  type Scope = { scopes: Map<string, Scope>; vars: string[] }
  const scope = (): Scope => ({ scopes: new Map(), vars: [] })
  const top = scope()
  signals.forEach(({ name, width }, i) => {
    const [, path, signal, range] = name.match(/^(.*)\.([^.[]+)(.*)$/)!
    let at = top
    for (const part of path.split('.')) {
      if (!at.scopes.has(part)) at.scopes.set(part, scope())
      at = at.scopes.get(part)!
    }
    at.vars.push(`$var wire ${width} ${code(i)} ${signal}${range && ' ' + range} $end`)
  })
  const lines = ['$timescale 1ps $end']
  const add = ({ scopes, vars }: Scope) => {
    lines.push(...vars)
    for (const [name, inside] of scopes) {
      lines.push(`$scope module ${name} $end`)
      add(inside)
      lines.push('$upscope $end')
    }
  }
  add(top)
  lines.push('$enddefinitions $end')
  samples.forEach((sample, n) => {
    const changes: string[] = []
    let shift = 0
    signals.forEach(({ width }, i) => {
      const get = (from: number) => (from >>> shift) & (2 ** width - 1)
      if (!n || get(sample) !== get(samples[n - 1]))
        changes.push(width > 1 ? `b${get(sample).toString(2)} ${code(i)}` : get(sample) + code(i))
      shift += width
    })
    if (changes.length) lines.push('#' + time(hz, every, n), ...changes)
  })
  lines.push('#' + time(hz, every, samples.length), '')
  return parse(new TextEncoder().encode(lines.join('\n')))
}

const code = (index: number) => String.fromCharCode(33 + index)

/** When a sample was taken, in picoseconds since the first one. */
export const time = (hz: number, every: number, sample: number) =>
  Math.round((sample * every * 1e12) / hz)
