import { bits, changeAt, format, type Radix, type Waves } from '../simulation/vcd.ts'
import { parseFile } from '../verilog/parse.ts'
import { instanceOf, type Instance } from './scopes.ts'

export type LineValues = {
  line: number
  signals: { name: string; path: string; value: string; changed: boolean }[]
}

/** The value of each signal that a line of code names, for the lines in view. */
export function lineValues(
  path: string,
  text: string,
  [first, last]: [number, number],
  waves: Waves,
  all: Map<string, Instance>,
  moment: { time: number; before: number; signal?: string; radix: Record<string, Radix> },
): LineValues[] {
  const lines = new Map<number, LineValues>()
  const { tokens, modules } = parseFile(path, text)
  for (const module of modules) {
    if (module.line > last) continue
    const instance = instanceOf(all, module.name, moment.signal)
    if (!instance) continue
    for (let i = 0; i < tokens.length; i++) {
      const token = tokens[i]
      if (token.at < module.from || token.at >= module.to) continue
      if (token.line < first || token.line > last) continue
      // `.name(` is a port of another module.
      if (tokens[i - 1]?.text === '.' || /^(clk|clock)$/i.test(token.text)) continue
      const signal = instance.signals.get(token.text)
      if (!signal || signal.kind === 'parameter') continue
      let row = lines.get(token.line)
      if (!row) lines.set(token.line, (row = { line: token.line, signals: [] }))
      if (row.signals.some((s) => s.path === signal.path)) continue
      const change = changeAt(signal, moment.time)
      row.signals.push({
        name: token.text,
        path: signal.path,
        value: format(bits(waves, signal, change), signal.kind, moment.radix[signal.path] ?? 'Hex'),
        changed: change > 0 && signal.times[change] > moment.before,
      })
    }
  }
  return [...lines.values()]
}
