export type Signal = {
  name: string
  /** Scopes and name, such as "blinker_tb.dut.count". */
  path: string
  kind: string
  width: number
  /** When it changed, in units of the dump, and where the new value is in `bytes`. */
  times: Float64Array
  values: Uint32Array
}
export type Scope = { name: string; path: string; scopes: Scope[]; signals: Signal[] }
export type Waves = {
  bytes: Uint8Array
  /** One unit of time in femtoseconds. */
  unit: number
  end: number
  scopes: Scope[]
}

const units: Record<string, number> = { s: 1e15, ms: 1e12, us: 1e9, ns: 1e6, ps: 1e3, fs: 1 }
const text = new TextDecoder()

/** Read a value change dump (IEEE 1364, section 18). */
export function parse(bytes: Uint8Array): Waves {
  let at = 0
  const token = () => {
    while (at < bytes.length && bytes[at] <= 32) at++
    const start = at
    while (at < bytes.length && bytes[at] > 32) at++
    return text.decode(bytes.subarray(start, at))
  }
  const words = () => {
    const out: string[] = []
    for (let word = token(); word && word !== '$end'; word = token()) out.push(word)
    return out
  }
  // Codes are short strings. Read them as numbers, which are faster to look up.
  const code = (from: number, to: number) => {
    let id = 0
    for (let i = from; i < to; i++) id = id * 94 + bytes[i] - 32
    return id
  }

  const top: Scope = { name: '', path: '', scopes: [], signals: [] }
  const stack = [top]
  const signals = new Map<number, Signal[]>()
  let unit = 1e6
  header: while (at < bytes.length) {
    switch (token()) {
      case '$timescale': {
        const [, count, name] = words()
          .join('')
          .match(/^(\d+)(\w+)$/) ?? ['', '1', 'ns']
        unit = +count * (units[name] ?? 1e6)
        break
      }
      case '$scope': {
        const [, name] = words()
        const parent = stack.at(-1)!
        const path = (parent.path && parent.path + '.') + name
        const scope = { name, path, scopes: [], signals: [] }
        parent.scopes.push(scope)
        stack.push(scope)
        break
      }
      case '$upscope':
        words()
        if (stack.length > 1) stack.pop()
        break
      case '$var': {
        const [kind, width, id, ...name] = words()
        const scope = stack.at(-1)!
        const signal: Signal = {
          name: name.join(' '),
          path: scope.path + '.' + name[0],
          kind,
          width: +width,
          times: new Float64Array(),
          values: new Uint32Array(),
        }
        scope.signals.push(signal)
        let value = 0
        for (const c of id) value = value * 94 + c.charCodeAt(0) - 32
        signals.set(value, [...(signals.get(value) ?? []), signal])
        break
      }
      case '$enddefinitions':
        words()
        break header
      default:
        break
    }
  }

  let end = 0
  const changes = (visit: (id: number, time: number, value: number) => void) => {
    at = body
    let time = 0
    while (at < bytes.length) {
      while (at < bytes.length && bytes[at] <= 32) at++
      const start = at
      while (at < bytes.length && bytes[at] > 32) at++
      // A dump that was cut short can end inside a line.
      if (at === bytes.length && bytes[at - 1] > 32) break
      const first = bytes[start]
      if (first === 35) {
        time = 0
        for (let i = start + 1; i < at; i++) time = time * 10 + bytes[i] - 48
        end = time
      } else if (first === 36) {
        if (text.decode(bytes.subarray(start, at)) === '$comment') words()
      } else if ((first | 32) === 98 || (first | 32) === 114) {
        while (at < bytes.length && bytes[at] <= 32) at++
        const id = at
        while (at < bytes.length && bytes[at] > 32) at++
        if (at < bytes.length) visit(code(id, at), time, start + 1)
      } else if (at > start) visit(code(start + 1, at), time, start)
    }
  }
  const body = at
  const counts = new Map<number, number>()
  changes((id) => counts.set(id, (counts.get(id) ?? 0) + 1))
  const tracks = new Map(
    Array.from(counts, ([id, n]) => [
      id,
      { times: new Float64Array(n), values: new Uint32Array(n), next: 0 },
    ]),
  )
  changes((id, time, value) => {
    const track = tracks.get(id)!
    track.times[track.next] = time
    track.values[track.next++] = value
  })
  for (const [id, { times, values }] of tracks)
    for (const signal of signals.get(id) ?? []) Object.assign(signal, { times, values })
  return { bytes, unit, end, scopes: top.scopes }
}

/** The index of the last change at or before `time`, or -1. */
export function changeAt({ times }: Signal, time: number) {
  let low = 0
  let high = times.length
  while (low < high) {
    const middle = (low + high) >> 1
    if (times[middle] <= time) low = middle + 1
    else high = middle
  }
  return low - 1
}

/** The bits of a change, most significant first, or a real number's digits. */
export function bits({ bytes }: Waves, { kind, width, values }: Signal, change: number) {
  if (change < 0) return kind === 'real' ? '' : 'x'.repeat(width)
  const start = values[change]
  let end = start + 1
  if (width > 1 || kind === 'real') while (bytes[end] > 32) end++
  const value = text.decode(bytes.subarray(start, end)).toLowerCase()
  if (kind === 'real') return value
  return value.padStart(width, /^[xz]/.test(value) ? value[0] : '0')
}

export const radixes = ['Hex', 'Unsigned', 'Signed', 'Binary', 'ASCII'] as const
/** `Name` is for signals with values that the code has names for. */
export type Radix = (typeof radixes)[number] | 'Name'

/** A value to read, without the zeros in front unless it is binary. */
export function format(value: string, kind: string, radix: Radix) {
  if (kind === 'real' || value.length < 2) return value
  if (radix === 'Binary') return value
  const hex = radix === 'Hex' || radix === 'Name'
  if (/[xz]/.test(value) && !hex) return /^z+$/.test(value) ? 'z' : 'x'
  if (radix === 'Unsigned') return String(BigInt('0b' + value))
  if (radix === 'Signed') return String(BigInt.asIntN(value.length, BigInt('0b' + value)))
  const group = hex ? 4 : 8
  const digits = value.padStart(
    Math.ceil(value.length / group) * group,
    /^[xz]/.test(value) ? value[0] : '0',
  )
  let out = ''
  for (let i = 0; i < digits.length; i += group) {
    const part = digits.slice(i, i + group)
    if (radix === 'ASCII') {
      const c = parseInt(part, 2)
      out += c > 31 && c < 127 ? String.fromCharCode(c) : c ? '·' : ''
    } else out += /^z+$/.test(part) ? 'z' : /[xz]/.test(part) ? 'x' : parseInt(part, 2).toString(16)
  }
  return hex ? out.replace(/^(0+|x+(?=x)|z+(?=z))(?=.)/, '') : out
}

const names = ['fs', 'ps', 'ns', 'µs', 'ms', 's']
/** A time in the largest unit that keeps it above one, such as "1.4 µs". */
export function formatTime(time: number, unit: number, step = time) {
  let scale = 0
  for (
    let size = Math.abs(step || 1) * unit;
    size >= 1000 && scale < names.length - 1;
    size /= 1000
  )
    scale++
  const value = (time * unit) / 1000 ** scale
  return value.toLocaleString('en-US', { maximumFractionDigits: 3 }) + ' ' + names[scale]
}
