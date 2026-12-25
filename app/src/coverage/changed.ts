import type { Scope, Waves } from '../simulation/vcd'

/** The bits that a signal had, from the left: `-` for none, `0`, `1` or `b` for both. */
export type Values = { path: string; range: string; bits: string }
/** What one simulation reached. */
export type Covered = { marks: string[]; values: Values[] }

const skipped = ['parameter', 'real', 'event', 'integer']
const letters = ['-', '0', '1', 'b']

/** What each signal did in a simulation. */
export function changed({ bytes, scopes }: Waves) {
  const out: Values[] = []
  // A signal is in the waves once for each module that has it.
  const known = new Map<Uint32Array, string>()
  const read = (values: Uint32Array, width: number) => {
    const seen = new Uint8Array(width)
    for (const start of values) {
      let end = start + 1
      if (width > 1) while (bytes[end] > 32) end++
      const zeros = width - (end - start)
      if (zeros && bytes[start] >> 1 === 24) for (let i = 0; i < zeros; i++) seen[i] |= 1
      for (let i = Math.max(0, zeros); i < width; i++) {
        const bit = bytes[start + i - zeros]
        if (bit >> 1 === 24) seen[i] |= bit - 47
      }
    }
    return Array.from(seen, (bit) => letters[bit]).join('')
  }
  const visit = (scope: Scope) => {
    for (const { name, path, kind, width, values } of scope.signals) {
      if (skipped.includes(kind)) continue
      const bits = known.get(values) ?? read(values, width)
      if (values.length) known.set(values, bits)
      const [, range = ''] = name.split(' ')
      out.push({ path, range: range.startsWith('[') ? range : '', bits })
    }
    scope.scopes.forEach(visit)
  }
  scopes.forEach(visit)
  return out
}
