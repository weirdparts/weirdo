import type { Radix, Scope, Signal, Waves } from './vcd'

export type Settings =
  | {
      kind: 'uart'
      data: string
      /** 0 to measure it. */
      baud: number
      bits: number
      parity: 'none' | 'even' | 'odd'
    }
  | {
      kind: 'spi'
      clock: string
      mosi: string
      miso: string
      select: string
      mode: number
      bits: number
      order: 'msb' | 'lsb'
    }
  | { kind: 'i2c'; clock: string; data: string }
export type Decoder = Settings & { id: number }
export type Kind = Decoder['kind']
export const kinds: Record<Kind, string> = { uart: 'UART', spi: 'SPI', i2c: 'I2C' }

/** One word on the bus, or what happened there. */
export type Item = {
  from: number
  to: number
  value?: number
  /** Its width. */
  bits: number
  note?: string
  bad?: boolean
}
export type Lane = { name: string; items: Item[] }
/** `rate` is in bits per second. */
export type Decoded = { lanes: Lane[]; rate?: number }

/** When a line changed, starting with its first value. A line that nobody drives is pulled up. */
class Line {
  times: number[] = []
  levels: number[] = []
  constructor({ bytes }: Waves, { times, values }: Signal) {
    for (let i = 0; i < times.length; i++) {
      const level = bytes[values[i]] === 48 ? 0 : 1
      if (level !== this.levels.at(-1)) {
        // A glitch takes no time.
        if (this.times.at(-1) === times[i]) {
          this.times.pop()
          this.levels.pop()
          if (this.levels.at(-1) === level) continue
        }
        this.times.push(times[i])
        this.levels.push(level)
      }
    }
  }
  /** The number of changes before `time`, or also at it. */
  private count(time: number, also: boolean) {
    let low = 0
    let high = this.times.length
    while (low < high) {
      const middle = (low + high) >> 1
      if (also ? this.times[middle] <= time : this.times[middle] < time) low = middle + 1
      else high = middle
    }
    return low
  }
  at = (time: number) => this.levels[this.count(time, true) - 1] ?? 1
  before = (time: number) => this.levels[this.count(time, false) - 1] ?? 1
  /** The next change to a level, from `time` on. */
  next(level: number, time: number) {
    let i = this.count(time, false)
    if (this.levels[i] !== level) i++
    return i ? this.times[i] : this.times[i + 2]
  }
  /** The level that it has for most of the time. */
  mostly(end: number) {
    const high = this.times.reduce(
      (sum, time, i) => sum + this.levels[i] * ((this.times[i + 1] ?? end) - time),
      0,
    )
    return high > end / 2 ? 1 : 0
  }
  /** The changes to a level. The first value is not one. */
  edges = (level: number) => this.times.filter((_, i) => i && this.levels[i] === level)
}

function uart(line: Line, end: number, bit: number, bits: number, parity: string) {
  const items: Item[] = []
  const checked = parity === 'none' ? 0 : 1
  let start = line.next(0, 0)
  while (start !== undefined) {
    const level = (n: number) => line.at(start! + (n + 0.5) * bit)
    const stop = 1 + bits + checked
    if (start + (stop + 0.5) * bit > end) break
    if (level(0)) {
      start = line.next(0, start + bit / 2)
      continue
    }
    let value = 0
    let ones = 0
    for (let i = 0; i < bits; i++) {
      value += level(1 + i) * 2 ** i
      ones += level(1 + i)
    }
    const item: Item = { from: start, to: start + (stop + 1) * bit, value, bits }
    items.push(item)
    if (!level(stop)) {
      const high = line.next(1, start + stop * bit) ?? end
      item.bad = true
      item.note = value || high - start < (stop + 1) * bit ? 'no stop bit' : 'break'
      if (item.note === 'break') Object.assign(item, { value: undefined, to: high })
      start = line.next(0, high)
      continue
    }
    if (checked && (ones + level(1 + bits)) % 2 !== (parity === 'odd' ? 1 : 0))
      Object.assign(item, { bad: true, note: 'wrong parity' })
    start = line.next(0, start + (stop + 0.5) * bit)
  }
  return items
}

/** The time of a bit from the times between changes. */
function measure(line: Line, end: number, bits: number, parity: string) {
  const gaps: number[] = []
  for (let i = 2; i < line.times.length; i++) gaps.push(line.times[i] - line.times[i - 1])
  const shortest = gaps.reduce((a, b) => Math.min(a, b), Infinity)
  if (shortest === Infinity) return
  const refine = (bit: number, most: number) => {
    let time = 0
    let count = 0
    for (const gap of gaps) {
      const parts = Math.round(gap / bit)
      // The line can also rest for any time.
      if (parts > most || Math.abs(gap / bit - parts) > 0.25) continue
      time += gap
      count += parts
    }
    return count ? time / count : bit
  }
  // No bit may have been alone, so the shortest can be two or three of them.
  let best: { bit: number; bad: number } | undefined
  for (const parts of [1, 2, 3]) {
    const bit = refine(refine(shortest / parts, 4), 9)
    const items = uart(line, end, bit, bits, parity)
    if (!items.length) continue
    const bad = items.filter((item) => /stop|break/.test(item.note ?? '')).length / items.length
    if (!best || bad < best.bad) best = { bit, bad }
  }
  return best?.bit ?? shortest
}

const middleOf = (numbers: number[]) => numbers.toSorted((a, b) => a - b)[numbers.length >> 1]

function spi(
  decoder: Decoder & { kind: 'spi' },
  clock: Line,
  data: (Line | undefined)[],
  select: Line | undefined,
) {
  const { mode, bits, order } = decoder
  const edges = clock.edges(mode === 0 || mode === 3 ? 1 : 0)
  const period = middleOf(edges.slice(1).map((time, i) => time - edges[i])) ?? 0
  const lanes: Item[][] = data.map(() => [])
  let word: number[] = []
  const finish = () => {
    if (!word.length) return
    const half = word.length > 1 ? (word.at(-1)! - word[0]) / (word.length - 1) / 2 : period / 2
    const whole = word.length === bits
    data.forEach((line, i) => {
      if (!line) return
      const value = word.reduce((sum, time, n) => {
        // What the other side saw at the edge is from just before it.
        const place = order === 'msb' ? word.length - 1 - n : n
        return sum + line.before(time) * 2 ** place
      }, 0)
      lanes[i].push({
        from: word[0] - half,
        to: word.at(-1)! + half,
        value,
        bits: word.length,
        ...(!whole && { bad: true, note: `only ${word.length} bits` }),
      })
    })
    word = []
  }
  let last = 0
  for (const time of edges) {
    if (select?.before(time)) continue
    const ended = select ? select.next(1, last)! < time : time - last > 4 * period
    if (word.length && ended) finish()
    word.push((last = time))
    if (word.length === bits) finish()
  }
  // The rest of a word can be after the end of the waves.
  if (select && word.length && select.next(1, last) !== undefined) finish()
  return { lanes, rate: period }
}

function i2c(clock: Line, data: Line) {
  const items: Item[] = []
  const rises = clock.edges(1)
  const period = middleOf(rises.slice(1).map((time, i) => time - rises[i])) ?? 0
  const events = [
    ...rises.map((time) => ({ time, clock: true })),
    ...data.times
      .slice(1)
      .filter((time) => clock.before(time) && clock.at(time))
      .map((time) => ({ time, clock: false })),
  ].sort((a, b) => a.time - b.time || +b.clock - +a.clock)
  let word: number[] | undefined
  let address = false
  let reading = false
  for (const { time, clock: rise } of events) {
    if (!rise) {
      if (word && word.length > 1)
        items.push({
          from: word[0],
          to: time,
          bits: 0,
          bad: true,
          note: `only ${word.length} bits`,
        })
      if (data.at(time)) {
        items.push({ from: word?.at(-1) ?? time, to: time + period / 4, bits: 0, note: 'Stop' })
        word = undefined
      } else {
        const to = clock.next(0, time) ?? time + period / 2
        items.push({ from: time, to, bits: 0, note: 'Start' })
        word = []
        address = true
      }
      continue
    }
    if (!word) continue
    word.push(time)
    if (word.length < 9) continue
    const value = word.slice(0, 8).reduce((sum, time) => sum * 2 + data.at(time), 0)
    const refused = data.at(time) === 1
    const half = (time - word[0]) / 16
    const item: Item = { from: word[0] - half, to: time + half, value, bits: 8 }
    if (address) {
      reading = value % 2 === 1
      Object.assign(item, { value: value >> 1, bits: 7, note: reading ? 'read' : 'write' })
    }
    // The end of a read is not an error.
    if (refused && (address || !reading)) {
      item.bad = true
      item.note = (item.note ? item.note + ', ' : '') + 'no answer'
    }
    items.push(item)
    address = false
    word = []
  }
  return { items, rate: period }
}

const last = (path: string) => path.slice(path.lastIndexOf('.') + 1)

export function decode(waves: Waves, signals: Map<string, Signal>, decoder: Decoder): Decoded {
  const end = Math.max(waves.end, 1)
  const line = (path: string) => {
    const signal = signals.get(path)
    return signal?.times.length ? new Line(waves, signal) : undefined
  }
  const rate = (time?: number) => (time ? 1e15 / (time * waves.unit) : undefined)
  if (decoder.kind === 'uart') {
    const { baud, bits, parity } = decoder
    const data = line(decoder.data)
    const bit = data && (baud ? 1e15 / baud / waves.unit : measure(data, end, bits, parity))
    const items = bit ? uart(data, end, bit, bits, parity) : []
    return { lanes: [{ name: last(decoder.data), items }], rate: rate(bit) }
  }
  const clock = line(decoder.clock)
  if (decoder.kind === 'i2c') {
    const data = line(decoder.data)
    const found = clock && data ? i2c(clock, data) : { items: [], rate: 0 }
    return { lanes: [{ name: last(decoder.data), items: found.items }], rate: rate(found.rate) }
  }
  const paths = [decoder.mosi, decoder.miso].filter(Boolean)
  const found = clock && spi(decoder, clock, paths.map(line), line(decoder.select))
  return {
    lanes: paths.map((path, i) => ({ name: last(path), items: found?.lanes[i] ?? [] })),
    rate: rate(found?.rate),
  }
}

/** The index of the last item that starts at or before `time`, or -1. */
export function itemAt(items: Item[], time: number) {
  let low = 0
  let high = items.length
  while (low < high) {
    const middle = (low + high) >> 1
    if (items[middle].from <= time) low = middle + 1
    else high = middle
  }
  return low - 1
}

const escapes: Record<number, string> = { 9: '\\t', 10: '\\n', 13: '\\r', 32: '␣' }
export function valueText(value: number, bits: number, radix: Radix) {
  if (radix === 'ASCII' && escapes[value]) return escapes[value]
  if (radix === 'ASCII' && value > 31 && value < 127) return String.fromCharCode(value)
  if (radix === 'Binary') return value.toString(2).padStart(bits, '0')
  if (radix === 'Unsigned') return String(value)
  if (radix === 'Signed') return String(value >= 2 ** (bits - 1) ? value - 2 ** bits : value)
  return value.toString(16).padStart(Math.ceil(bits / 4), '0')
}
export const itemText = ({ value, bits, note }: Item, radix: Radix) =>
  [value === undefined ? '' : valueText(value, bits, radix), note].filter(Boolean).join(' ')

export function linesOf(scopes: Scope[]): Signal[] {
  return scopes.flatMap(({ signals, scopes }) => [
    ...signals.filter((signal) => signal.width === 1 && signal.kind !== 'real'),
    ...linesOf(scopes),
  ])
}

const word = (names: string) => RegExp(`(^|_)(${names})(_?(n|b|i|o|in|out|pin))?$`, 'i')
const roles = {
  uart: { data: word('u?art|serial|txd?|rxd?') },
  spi: {
    clock: word('sck|sclk|spi_?clk'),
    mosi: word('mosi|copi|sdo'),
    miso: word('miso|cipo|sdi'),
    select: word('cs|ncs|csn|ss|nss|ssel|select'),
  },
  i2c: { clock: word('scl'), data: word('sda') },
}

/** A decoder for the signals whose names fit best, near the selected one. */
export function suggest(
  waves: Waves,
  lines: Signal[],
  selected: string | undefined,
  used: Decoder[],
  kind?: Kind,
): Settings {
  const inside = (path: string) => path.slice(0, path.lastIndexOf('.'))
  const taken = used.flatMap((d) => (d.kind === 'spi' ? [d.mosi, d.miso] : [d.data]))
  const rank = ({ path }: Signal) =>
    path === selected ? 0 : inside(path) === inside(selected ?? '') ? 1 : 2
  const free = lines.filter(({ path }) => !taken.includes(path)).sort((a, b) => rank(a) - rank(b))
  const find = (role: RegExp, scope?: string) =>
    free.find(
      ({ path }) => role.test(last(path)) && (scope === undefined || inside(path) === scope),
    )?.path ?? ''
  const { uart, spi, i2c } = roles
  if (!kind) {
    const fits = (['i2c', 'spi', 'uart'] as const).filter((kind) => {
      if (kind === 'uart') return find(uart.data)
      if (kind === 'i2c') return find(i2c.clock) && find(i2c.data)
      return find(spi.clock) && (find(spi.mosi) || find(spi.miso))
    })
    const own = fits.find((kind) =>
      Object.values(roles[kind]).some((role) => role.test(last(selected ?? ''))),
    )
    kind = own ?? fits[0] ?? 'uart'
  }
  if (kind === 'uart') {
    const data = find(uart.data) || (free.find(({ path }) => path === selected)?.path ?? '')
    return { kind, data, baud: 0, bits: 8, parity: 'none' }
  }
  const clock = find(roles[kind].clock)
  const beside = (role: RegExp) => find(role, inside(clock))
  if (kind === 'i2c') return { kind, clock, data: beside(i2c.data) }
  const signal = lines.find(({ path }) => path === clock)
  return {
    kind,
    clock,
    mosi: beside(spi.mosi),
    miso: beside(spi.miso),
    select: beside(spi.select),
    // Nearly every clock that rests high is for mode 3.
    mode: signal?.times.length && new Line(waves, signal).mostly(waves.end) ? 3 : 0,
    bits: 8,
    order: 'msb',
  }
}
