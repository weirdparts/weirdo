import type { Waves } from '../simulation/vcd'
import { bits, changeAt, type Signal } from '../simulation/vcd.ts'
import type { Settings } from '../simulation/decode'
import type { LineValues } from '../moment/values'
import { valueOf, type State } from '../moment/store.ts'
import type { Files } from '../workspace'

/** The PIOC program that a run is of. */
export type Program = {
  name: string
  path: string
  /** Its first and last line. */
  lines: [number, number]
}

/** A device on a pin of the simulator. */
export type Wire = { pin: string } & (
  { kind: 'leds' | 'onewire' | 'nec' } | { kind: 'uart'; baud: number }
)

/** Decoders for what talks on the pins of a scope. */
export const wireDecoders = (wires: Wire[], scope: string): Settings[] =>
  wires.map((wire) => {
    const data = scope + '.' + wire.pin
    return wire.kind === 'uart'
      ? { kind: wire.kind, data, baud: wire.baud, bits: 8, parity: 'none' }
      : { kind: wire.kind, data }
  })

/** A file of nothing but a program's items, as sketches include. */
const bare = (text: string) =>
  /^\s*fn\s+main\b/m.test(text) &&
  !/^\s*(?:#!?\[(?!reg\b|inline\b|equal_time\b|command\b)|use\b|(?:pub\s+)?mod\b)/m.test(text)

/** Whether a file has a program for the PIOC that can run in the simulator. */
export const hasProgram = (path: string, text = '') =>
  /\.asm$/i.test(path) ||
  (path.endsWith('.rs') &&
    /#\[\s*(?:\w+::)*program\b|\bpioc!\s*[({[]\s*(?:r?#*"|file\b|@)/.test(text)) ||
  (path.endsWith('.rs') && bare(text))

/** Whether the files that programs are in are the same. */
export const samePrograms = (a: Files, b: Files) => {
  const own = (files: Files) => Object.keys(files).filter((path) => /\.(asm|inc|rs)$/i.test(path))
  return own(a).length === own(b).length && own(a).every((path) => a[path] === b[path])
}

/** The signal that a word of the program stands for. An array has one for each byte. */
export function signalsOf({ name }: Program, { scopes }: Waves, word: string): Signal[] {
  const top = scopes.find((scope) => scope.name === name)
  const shared = top?.scopes.find((scope) => scope.name === 'shared')?.signals ?? []
  const named = [...shared, ...(top?.signals.filter((s) => /^IO[01]$/.test(s.name)) ?? [])]
  const same = (s: Signal) => s.name.replace(/\[\d+\]$/, '').toLowerCase() === word.toLowerCase()
  return named.filter(same)
}

/** The line of the program that runs at a time. */
export function lineAt({ name }: Program, waves: Waves, time: number) {
  const line = waves.scopes
    .find((scope) => scope.name === name)
    ?.signals.find((signal) => signal.name === 'line')
  const change = line ? changeAt(line, time) : -1
  return change < 0 ? undefined : parseInt(bits(waves, line!, change), 2)
}

/** The value of each variable and pin that a line of the program names. */
export function programValues(
  program: Program,
  text: string,
  [first, last]: [number, number],
  waves: Waves,
  moment: Pick<State, 'time' | 'radix' | 'names' | 'base'> & { before: number },
): LineValues[] {
  const comment = program.path.endsWith('.rs') ? /\/\/.*|;.*sim:.*/ : /;.*/
  const found: LineValues[] = []
  const lines = text.split('\n')
  for (let n = Math.max(first, program.lines[0]); n <= Math.min(last, lines.length); n++) {
    if (n > program.lines[1]) break
    const words = new Set(lines[n - 1].replace(comment, '').match(/[A-Za-z_]\w*/g))
    const signals = [...words].flatMap((word) => {
      const own = signalsOf(program, waves, word)
      if (!own.length) return []
      const changes = own.map((signal) => changeAt(signal, moment.time))
      const value = own.map((s, i) => valueOf(moment, s, bits(waves, s, changes[i]))).join(' ')
      const changed = own.some((s, i) => changes[i] > 0 && s.times[changes[i]] > moment.before)
      return [{ name: word, path: own[0].path, value, changed }]
    })
    if (signals.length) found.push({ line: n, signals })
  }
  return found
}
