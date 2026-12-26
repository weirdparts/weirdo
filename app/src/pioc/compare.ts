import { time } from '../capture/record.ts'
import {
  bits,
  changeAt,
  formatTime,
  type Scope,
  type Signal,
  type Waves,
} from '../simulation/vcd.ts'

/** Pins of the board, one sample every so many clocks. */
export type PinRecording = {
  /** The first pin is the lowest bit. */
  pins: string[]
  samples: number[]
  hz: number
  every: number
}
export type PinComparison = {
  outcome: 'same' | 'differs' | 'unknown'
  text: string
  /** The pin that differs first, and when, in picoseconds. */
  signals: { name: string }[]
  time?: number
  /** How many samples are the same. */
  same: number
  /** The board beside the simulation, as a VCD file. */
  waves: string
}

/** The recorder takes a sample a few clocks early or late when the memory is busy. */
const jitter = 4
/** Clocks between the places to try. */
const fine = 2
/** Looks at samples before the search ends. */
const patience = 3e7

/** A pin in the simulation, in clocks. */
type Line = { name: string; bit: number; times: number[]; levels: string[] }
/** The simulation runs `offset` clocks ahead of the recording, in these samples. */
type Part = { from: number; to: number; offset: number }
/** A part that ends early because of a pin. */
type Place = Part & { pin?: Line; free: boolean; fits: boolean }

/** The number of times at or before `at`. */
function count(times: number[], at: number) {
  let low = 0
  let high = times.length
  while (low < high) {
    const middle = (low + high) >> 1
    if (times[middle] <= at) low = middle + 1
    else high = middle
  }
  return low
}

const signalsIn = (scope: Scope): Signal[] => [...scope.signals, ...scope.scopes.flatMap(signalsIn)]

/** Look for what the board did in a simulation of the PIOC's program. */
export function comparePins(
  recording: PinRecording,
  /** The board's pins that IO0 and IO1 are on. */
  io: readonly (string | null)[],
  { program, waves }: { program: string; waves: Waves },
): PinComparison {
  const { samples, hz, every, pins } = recording
  const top = waves.scopes.find((scope) => scope.name === program)!
  const clocks = (time: number) => Math.round((time * waves.unit * hz) / 1e15)
  const end = clocks(waves.end)
  const lines = io.flatMap((pin, n): Line[] => {
    const bit = pin === null ? -1 : pins.indexOf(pin)
    const signal = top.signals.find((signal) => signal.name === 'IO' + n)
    if (bit < 0 || !signal) return []
    const line: Line = { name: signal.name, bit, times: [], levels: [] }
    for (const [i, time] of signal.times.entries()) {
      line.times.push(clocks(time))
      line.levels.push(bits(waves, signal, i))
    }
    return [line]
  })
  const level = (sample: number, { bit }: Line) => (samples[sample] >>> bit) & 1
  const own = lines.reduce((mask, { bit }) => mask | (1 << bit), 0)
  const changes = samples.flatMap((sample, n) => (n && (sample ^ samples[n - 1]) & own ? [n] : []))
  /** Every change on the pins in the simulation. */
  const edges = lines.flatMap(({ times }) => times.slice(1)).sort((a, b) => a - b)
  const sketch = top.scopes.find((scope) => scope.name === 'host')?.signals ?? []
  const steps = (name: string, all = false) =>
    sketch
      .filter((signal) => signal.name === name)
      .flatMap((signal) =>
        Array.from(signal.times, clocks).filter(
          (_, i) => all || (i && bits(waves, signal, i) === '0'),
        ),
      )
  /** When the program read a command, or the sketch a reply. */
  const host = [...steps('waiting'), ...steps('interrupt')].sort((a, b) => a - b)
  /** When the sketch set a variable. The program can read it a few changes later. */
  const sets = steps('set', true)
  const scripted = host.length + sets.length > 0
  /** The first change after each command, and the first few after a new value. */
  const starts = [
    ...host.flatMap((time) => edges.slice(count(edges, time)).slice(0, 1)),
    ...sets.flatMap((time) => edges.slice(count(edges, time)).slice(0, 4)),
  ]

  let looks = 0
  /** The pin that cannot have the sample's level at a time in the simulation. */
  const misfit = (sample: number, offset: number) => {
    looks++
    const at = sample * every + offset
    return lines.find((line) => {
      const wanted = String(level(sample, line))
      let i = count(line.times, at - jitter) - 1
      if (i < 0) return true
      do if (line.levels[i] === wanted || !/[01]/.test(line.levels[i])) return false
      while (line.times[++i] <= at + jitter)
      return true
    })
  }
  /** How far the board does the same, from a sample on. */
  const follow = (from: number, offset: number) => {
    let to = from
    let pin: Line | undefined
    while (to < samples.length && to * every + offset + jitter <= end) {
      if ((pin = misfit(to, offset))) break
      to++
    }
    return { to, pin }
  }
  /**
   * Whether the sketch made the pins differ at a sample. It decides when a
   * command comes, and the program decides everything else.
   */
  const paused = (from: number, to: number, offset: number) => {
    const change = changes.findLast((change) => change < to)!
    const line = lines.find((line) => level(change, line) !== level(change - 1, line))!
    let last = count(line.times, change * every + offset + jitter) - 1
    if (line.levels[last] !== String(level(change, line))) last--
    const since = line.times[last] ?? 0
    const missed = edges[count(edges, (to - 1) * every + offset - jitter)]
    const now = Math.max(missed ?? Infinity, to * every + offset)
    if (missed === undefined || count(host, now) > count(host, since)) return true
    // The old value has to fit for a few changes before a new one can explain a difference.
    const known = edges[count(edges, from * every + offset - every) + 2] ?? Infinity
    return count(sets, now) > count(sets, Math.max(known, line.times[last - 2] ?? 0))
  }
  /** The place in the simulation that does the same for the longest time. */
  const search = (sample: number, first: number, anywhere: boolean) => {
    let best: Place | undefined
    const rank = ({ fits, free, to, from }: Place) => [
      +(fits && to === samples.length),
      +(fits && free),
      +fits,
      to,
      -from,
    ]
    for (const line of lines) {
      if (level(sample, line) === level(sample - 1, line)) continue
      const wanted = String(level(sample, line))
      for (const [i, edge] of line.times.entries()) {
        if (!i || line.levels[i] !== wanted || looks > patience) continue
        // The first pulses can be so short that they are between two samples.
        let begin = i
        while (begin > 2 && line.times[begin - 1] - line.times[begin - 2] < every) begin -= 2
        const starting = starts.some((start) => start >= line.times[begin] && start <= edge)
        for (let late = 0; late < every; late += fine) {
          const offset = edge + late - sample * every
          const { to, pin } = follow(sample, offset)
          let from = sample
          while (from > first && !misfit(from - 1, offset)) from--
          const fits = anywhere || starting || (!first && !from)
          const free = !pin || (to > sample && paused(sample, to, offset))
          const place = { from, to, offset, pin, fits, free }
          const other = best && rank(best)
          const better = other && rank(place).findIndex((value, n) => value !== other[n])
          if (!best || (better! >= 0 && rank(place)[better!] > other![better!])) best = place
        }
      }
      if (best?.fits && best.to === samples.length) break
    }
    return best
  }

  const parts: Part[] = []
  let anywhere = !scripted
  let differs: { sample: number; pin: Line } | undefined
  let pauses = false
  for (let next: number | undefined = changes[0]; next !== undefined;) {
    const from: number = next
    const part = search(from, parts.at(-1)?.to ?? 0, anywhere)
    if (!part) {
      const pin = lines.find((line) => level(from, line) !== level(from - 1, line))!
      differs = { sample: from, pin }
      break
    }
    parts.push(part)
    const { to, pin, fits, free } = part
    if (fits && to === samples.length) break
    if (!fits || !free) {
      const early = to === samples.length
      const sample = early ? part.from - 1 : to
      part.to = samples.length
      differs = { sample, pin: pin ?? misfit(sample, part.offset) ?? lines[0] }
      break
    }
    if (pin) pauses = true
    // The simulation can end before the program does.
    anywhere = !pin || !scripted
    next = changes.find((change) => change >= to && change > from)
  }

  const known = differs?.sample ?? samples.length
  const fitting = changes.filter((change) => change < known).length
  const named = (clocks: number) => formatTime((clocks * 1e15) / hz, 1)
  const story = () => {
    const { sample, pin } = differs!
    const now = level(sample - 1, pin)
    const is = now ? 'high' : 'low'
    const flips = changes.filter((n) => level(n, pin) !== level(n - 1, pin))
    const began = flips.findLast((n) => n < sample)
    const over = flips.find((n) => n >= sample)
    const part = parts.at(-1)
    if (!part)
      return `${pin.name} goes ${now ? 'low' : 'high'}, which it never does in the simulation.`
    const i = count(pin.times, (sample - 1) * every + part.offset + jitter) - 1
    // The change that the sample before may have missed.
    const at = pin.levels[i] === String(now) ? i : i - 1
    const until = pin.times[at + 1]
    if (began !== undefined && at > 0) {
      const board = over === undefined ? undefined : (over - began) * every
      const simulated = until === undefined ? undefined : until - pin.times[at]
      if (board === undefined || simulated === undefined || Math.abs(board - simulated) > every) {
        const long = (clocks?: number, about = '') =>
          clocks === undefined ? 'to the end' : `for ${about}${named(clocks)}`
        return `${pin.name} stays ${is} ${long(board, 'about ')}, and ${long(simulated)} in the simulation.`
      }
    }
    return `${pin.name} is ${level(sample, pin) ? 'high' : 'low'} at ${named(sample * every)}, and ${level(sample, pin) ? 'low' : 'high'} in the simulation.`
  }
  const short = parts.some(({ from, to, offset }) =>
    lines.some(({ times }) =>
      times.some(
        (time, i) =>
          i > 1 &&
          time - times[i - 1] < every &&
          time >= from * every + offset &&
          time <= to * every + offset,
      ),
    ),
  )
  const changed = (n: number) => (n === 1 ? '1 change' : n.toLocaleString('en-US') + ' changes')
  const text = !changes.length
    ? 'The pins of the PIOC did not change in this recording.'
    : differs
      ? (fitting > 1
          ? `The first ${changed(fitting)} fit. `
          : fitting
            ? 'The first change fits. '
            : '') +
        'Then '.repeat(+!!fitting) +
        story()
      : `The board does the same as the simulation. ${fitting === 1 ? 'The only change fits.' : `All ${changed(fitting)} fit.`}` +
        (pauses ? " The time between the sketch's steps differs." : '')
  const marks = new Set<number>()
  if (differs) {
    const { offset } = parts.at(-1) ?? { offset: 0 }
    for (let n = differs.sample; n < samples.length; n++)
      if (n === differs.sample || (parts.length && misfit(n, offset))) marks.add(n)
  }
  return {
    outcome: !changes.length ? 'unknown' : differs ? 'differs' : 'same',
    text:
      text +
      (short && !differs
        ? ` Some pulses are shorter than the ${named(every)} between samples, so small differences can hide.`
        : ''),
    signals: differs ? [{ name: 'board.' + differs.pin.name }] : [],
    time: differs && time(hz, every, differs.sample),
    same: known,
    waves: dump(recording, io, top, waves, parts, marks),
  }
}

/** The recording, and the simulation at the times when the board did the same. */
function dump(
  { samples, hz, every, pins }: PinRecording,
  io: readonly (string | null)[],
  top: Scope,
  waves: Waves,
  parts: Part[],
  marks: Set<number>,
) {
  const header = ['$timescale 1ps $end']
  const events: [time: number, change: string][] = []
  let ids = 0
  const signal = (kind: string, width: number, name: string) => {
    header.push(`$var ${kind} ${width} v${ids} ${name} $end`)
    return 'v' + ids++
  }
  const at = (sample: number) => time(hz, every, sample)
  const wire = (name: string, value: (sample: number) => number) => {
    const id = signal('wire', 1, name)
    for (let n = 0; n < samples.length; n++)
      if (!n || value(n) !== value(n - 1)) events.push([at(n), value(n) + id])
  }
  header.push('$scope module board $end')
  const order = [...pins].sort((a, b) => +(io.indexOf(b) >= 0) - +(io.indexOf(a) >= 0))
  for (const pin of order) {
    const place = io.indexOf(pin)
    const bit = pins.indexOf(pin)
    wire(place < 0 ? pin : 'IO' + place, (n) => (samples[n] >>> bit) & 1)
  }
  if (marks.size) wire('differs', (n) => +marks.has(n))
  header.push('$upscope $end')

  const scale = waves.unit / 1e3
  const add = (scope: Scope) => {
    header.push(`$scope module ${scope.name} $end`)
    for (const own of scope.signals) {
      const id = signal(own.kind === 'real' ? 'string' : own.kind, own.width, own.name)
      const write = (time: number, change: number) => {
        const value = bits(waves, own, change)
        if (own.kind !== 'real') events.push([time, own.width > 1 ? `b${value} ${id}` : value + id])
        else if (value) events.push([time, `s${value} ${id}`])
      }
      for (const [n, { from, to, offset }] of parts.entries()) {
        const ahead = (offset * 1e12) / hz
        // The simulation waits for the board after a part.
        const last = at(n + 1 < parts.length ? to - 1 : to) + ahead
        const first = at(from) + ahead
        let change = changeAt(own, first / scale)
        write(at(from), change)
        while (own.times[++change] * scale < last)
          write(Math.round(own.times[change] * scale - ahead), change)
      }
    }
    scope.scopes.forEach(add)
    header.push('$upscope $end')
  }
  add(top)
  header.push('$enddefinitions $end')
  events.sort((a, b) => a[0] - b[0])
  let now = -1
  for (const [time, change] of events) {
    if (time !== now) header.push('#' + (now = time))
    header.push(change)
  }
  return header.join('\n') + `\n#${at(samples.length)}\n`
}

/** The comparison that says the most, of all programs that a project has. */
export const closest = <T extends PinComparison>(all: T[]) =>
  all.toSorted(
    (a, b) => +(b.outcome === 'same') - +(a.outcome === 'same') || b.same - a.same,
  )[0] as T | undefined
