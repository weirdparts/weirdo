import { formatTime } from '../simulation/vcd.ts'

/** The fewest and the most clocks. There is no most if it can take any time. */
export type Clocks = [number, number | null]
/** An instruction that the compiler made from Rust. */
export type Word = {
  /** The line that it's from. */
  line: number | null
  labels: string[]
  text: string
}
export type Timing = {
  clockHz: number
  /** The clocks of each line, each time that the program gets there. */
  clocks: Record<string, Clocks[]>
  /** The clocks of one turn of each loop. */
  turns: Record<string, Clocks[]>
  /** What the `timing!` rules are about. They all hold. */
  rules: Record<string, Clocks[]>
  words?: Word[]
  /** The data registers in use, of 32. */
  registers?: number
  /** How deep calls go, of 6. */
  stack?: number
}

/** Shorter times say little next to their clocks. */
const short = 48

/** Three digits say enough beside the clocks. */
export const time = (clocks: number, hz: number) =>
  formatTime(+((clocks / hz) * 1e15).toPrecision(3), 1)

const either = (all: string[]) =>
  all.length > 1 ? all.slice(0, -1).join(', ') + ' or ' + all.at(-1) : all[0]

/** The spans as text. Many of them become one. */
function text(all: Clocks[], show: (clocks: number) => string, unit: string) {
  if (all.length <= 3 && all.every(([min, max]) => min === max))
    return either(all.map(([min]) => show(min))) + unit
  const ends = all.map(([, max]) => max)
  const least = show(Math.min(...all.map(([min]) => min)))
  if (ends.includes(null)) return least + unit + ' or more'
  return least + ' to ' + show(Math.max(...(ends as number[]))) + unit
}
/** Whether nothing ever comes after it. */
const endless = (all: Clocks[]) => all.every(([min, max]) => !min && max === null)

export const clockText = (all: Clocks[]) => text(all, (n) => n.toLocaleString('en-US'), ' clk')
export const timeText = (all: Clocks[], hz: number) => text(all, (n) => time(n, hz), '')

export type Note = {
  line: number
  text: string
  detail: string
  kind: 'line' | 'turn' | 'rule'
}
/** What to show beside the lines of a program. */
export function notes({ clockHz, clocks, turns, rules }: Timing): Note[] {
  const of = (all: Record<string, Clocks[]>) =>
    Object.entries(all)
      .filter(([, times]) => !endless(times))
      .map(([line, times]) => ({ line: +line, times, least: times[0][0] }))
  const long = (times: Clocks[], least: number) =>
    clockText(times) + (least >= short ? ', ' + timeText(times, clockHz) : '')
  return [
    ...of(clocks)
      // A loop has the time of a turn. The jump back would say little.
      .filter(({ line }) => !turns[line])
      .map(({ line, times, least }) => ({
        line,
        kind: 'line' as const,
        text: long(times, least),
        detail: `This line takes ${clockText(times)}, ${timeText(times, clockHz)}.`,
      })),
    ...of(turns).map(({ line, times }) => ({
      line,
      kind: 'turn' as const,
      text: `each turn ${clockText(times)}, ${timeText(times, clockHz)}`,
      detail: `One turn of the loop takes ${clockText(times)}, ${timeText(times, clockHz)}.`,
    })),
    ...of(rules).map(({ line, times }) => ({
      line,
      kind: 'rule' as const,
      text: '✓ ' + timeText(times, clockHz),
      detail: `This holds on every path through the program. It takes ${clockText(times)}.`,
    })),
  ]
}
