import type { Waves } from '../simulation/vcd'
import type { Files } from '../workspace'
import type { Ask } from '../link'
import { waves, type Phase } from './record.ts'

/** The pins that the program can record. `weirdo-core` reads them from the project. */
export type Pins = {
  /** `capture = true` puts the recorder in the program. */
  on: boolean
  /** Each pin and its name in the board file. */
  names: [string, string | null][]
  /** The pins that IO0 and IO1 of the PIOC are on. */
  pioc: [string | null, string | null]
}
export type PinSettings = {
  pins: string[]
  /** Record around the moment when a pin goes to this level, or right away. */
  trigger?: { pin: string; value: number }
  /** How long to record, in seconds. At least half of it is after the trigger. */
  length: number
}

/** Clocks per second of the chip. The board says it too. */
const clock = 48_000_000
/** As many samples as the recorder takes when the program leaves enough memory. */
const room = 4096
/** Fewest clocks from one sample to the next, for each half of a port. */
const fastest = 24
/** The recorder reads halves of ports, and no more of them than this. */
const mostHalves = 3
/** As many as fit in a sample of the waves. */
const mostPins = 32
/** Samples in one answer. */
const most = 12
const hex = (number: number, digits: number) => number.toString(16).padStart(digits, '0')

/** The half of a port that a pin is in, and its bit there. */
function place(pin: string) {
  const number = +pin.slice(2)
  return { half: 2 * (pin.charCodeAt(1) - 65) + (number >> 4), bit: number & 15 }
}
const halves = (pins: string[]) => [...new Set(pins.map((pin) => place(pin).half))]

/** Whether the recorder can take all of these pins at once. */
export const fits = (pins: string[]) => pins.length <= mostPins && halves(pins).length <= mostHalves

/** Clocks from one sample to the next, and how many samples there are. */
export function timing(pins: string[], length: number, hz = clock, capacity = room) {
  const count = Math.max(1, halves(pins).length)
  const most = Math.floor(capacity / count / 4) * 4
  const every = Math.max(fastest * count, Math.ceil((length * hz) / most))
  return { every, size: Math.min(most, Math.max(32, Math.ceil((length * hz) / every / 4) * 4)), hz }
}

export async function recordPins(
  ask: Ask,
  { pins, trigger, length }: PinSettings,
  stop: AbortSignal,
  progress: (phase: Phase) => void,
) {
  const request = async (text: string) => {
    const answer = await ask(text)
    if (answer === '?')
      throw Error(
        'The board has another version of the recorder. Build and upload this project, then try again.',
      )
    return answer
  }
  const read = async () => {
    const answer = await request('q')
    if (answer[1] !== '1')
      throw Error('The board has a newer recorder. Update the IDE, then try again.')
    const number = (at: number, digits: number) => parseInt(answer.slice(at, at + digits), 16)
    return {
      state: answer[2],
      capacity: number(3, 4),
      hz: number(7, 8),
      first: number(15, 4),
      count: number(19, 4),
      trigger: number(23, 4),
    }
  }
  const { capacity, hz } = await read()
  const ports = halves(pins)
  if (capacity < 32 * ports.length)
    throw Error('The program leaves no memory for a recording. Make its variables smaller.')
  const { every, size } = timing(pins, length, hz, capacity)
  const from = trigger && place(trigger.pin)
  const mask = from ? 1 << from.bit : 0
  const started = await request(
    's' +
      ports.length +
      ports.join('').padEnd(mostHalves, '0') +
      (from ? ports.indexOf(from.half) : 0) +
      hex(mask, 4) +
      hex(trigger?.value ? mask : 0, 4) +
      hex(size, 4) +
      hex(every, 8),
  )
  if (started === 'sb')
    throw Error('The program uses timer 2 or its DMA channels, which the recorder needs.')

  let now: Awaited<ReturnType<typeof read>>
  do {
    await new Promise((done) => setTimeout(done, 50))
    if (stop.aborted) await request('x')
    now = await read()
    progress(now.state === 'w' ? 'waiting' : 'recording')
  } while (now.state === 'w' || now.state === 'r')
  if (now.state !== 'd') throw Error('The board started again while it recorded.')
  if (!now.count) throw Error('Stopped before the first sample.')

  progress('reading')
  const wires = pins.map((pin) => ({ port: ports.indexOf(place(pin).half), bit: place(pin).bit }))
  const samples = Array<number>(now.count).fill(0)
  for (const port of ports.keys())
    for (let at = 0; at < size; at += most) {
      const n = Math.min(most, size - at)
      const answer = (await request('d' + port + hex(at, 4) + hex(n, 1))).slice(7)
      for (let i = 0; i < n; i++) {
        const sample = (at + i - now.first + size) % size
        if (sample >= now.count) continue
        const levels = parseInt(answer.slice(4 * i, 4 * i + 4), 16)
        wires.forEach((wire, n) => {
          if (wire.port === port && (levels >> wire.bit) & 1) samples[sample] |= 1 << n
        })
      }
    }
  return {
    samples,
    trigger: now.trigger === 0xffff ? undefined : (now.trigger - now.first + size) % size,
    hz,
    every: parseInt(started.slice(1), 16),
  }
}

/** What a pin is called in the waves. */
export function pinName({ names }: Pins, pin: string) {
  const name = names.find(([other]) => other === pin)?.[1]
  return 'pins.' + pin + (name ? '_' + name.replace(/\W/g, '_') : '')
}

/** The recording for the waveform viewer. */
export function pinWaves(
  recorder: Pins,
  pins: string[],
  { samples, hz, every }: { samples: number[]; hz: number; every: number },
): Waves {
  const signals = pins.map((pin) => ({ name: pinName(recorder, pin), width: 1 }))
  return waves(hz, signals, samples, every)
}

/** `weird.toml` with or without a tool of the IDE in the program. */
export function setTool(
  files: Files,
  environment: string,
  tool: 'capture' | 'live',
  on: boolean,
): Files {
  const text = files['weird.toml']
  const name = environment.replace(/[^\w-]/g, '\\$&')
  const header = text.match(new RegExp(String.raw`^[ \t]*\[env\.${name}\].*\n?`, 'm'))
  if (!header) throw Error(`Add ${tool} = true to the settings of ${environment} in weird.toml.`)
  const start = header.index! + header[0].length
  const next = text.slice(start).search(/^[ \t]*\[/m)
  const end = next < 0 ? text.length : start + next
  const old = text
    .slice(start, end)
    .replace(new RegExp(String.raw`^[ \t]*${tool}[ \t]*=.*\n?`, 'm'), '')
  // The comments above the next table stay with it.
  const own = old.match(/^(?:[ \t]*[\w"'-].*\n?)*/)![0]
  const line = on ? (own && !own.endsWith('\n') ? '\n' : '') + `${tool} = true\n` : ''
  return {
    'weird.toml': text.slice(0, start) + own + line + old.slice(own.length) + text.slice(end),
  }
}
