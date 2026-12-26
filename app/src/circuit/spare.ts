import { isVhdl } from '../verilog/files.ts'
import { parseFile } from '../verilog/parse.ts'
import type { ChipSignal } from './chip'

export type LineSpare = { line: number; name: string; ns: number }

/** What a statement can come after, where `<=` is not a comparison. */
const starts = /^(;|begin|end|else|\)|:|\*|generate)$/
const vhdlStarts = /^(;|begin|then|else|loop|=>|:|is|generate)$/i

/** The time to spare on each line that sets a signal. */
export function lineSpare(path: string, text: string, signals: ChipSignal[]): LineSpare[] {
  const lines = new Map<number, LineSpare>()
  const { tokens, modules } = parseFile(path, text)
  const vhdl = isVhdl(path)
  const [open, close] = vhdl ? '()' : '[]'
  for (const module of modules) {
    const own = new Map(signals.filter((s) => s.module === module.name).map((s) => [s.name, s]))
    if (!own.size) continue
    tokens.forEach((token, i) => {
      if (token.at < module.from || token.at >= module.to) return
      const signal = own.get(token.text)
      if (!signal) return
      let next = i + 1
      // Skip the bits of `name[3:0] <=`.
      for (let depth = 0; next < tokens.length; next++) {
        const { text } = tokens[next]
        if (text === open) depth++
        else if (text === close) depth--
        else if (!depth) break
      }
      const [a, b] = [tokens[next]?.text, tokens[next + 1]?.text]
      const before = tokens[i - 1]?.text ?? ''
      const nonblocking = a === '<' && b === '=' && starts.test(before)
      const sets = vhdl
        ? /^[<:]=$/.test(a) && vhdlStarts.test(before)
        : nonblocking || (a === '=' && b !== '=')
      if (!sets) return
      const old = lines.get(token.line)
      if (!old || signal.slack < old.ns)
        lines.set(token.line, { line: token.line, name: signal.name, ns: signal.slack })
    })
  }
  return [...lines.values()]
}

/** How much time the lines of code have, as the editor shows it. */
export class Spare {
  signals: ChipSignal[] = []
  /** One clock, in nanoseconds. */
  period = 0
  all = false
  private listeners = new Set<() => void>()
  set(next: Partial<Pick<Spare, 'signals' | 'period' | 'all'>>) {
    Object.assign(this, next)
    for (const listener of this.listeners) listener()
  }
  subscribe = (listener: () => void) => {
    this.listeners.add(listener)
    return () => void this.listeners.delete(listener)
  }
  level = (ns: number) => (ns < 0 ? 'bad' : ns < this.period / 10 ? 'tight' : '')
  /** Every line, or only those with little or no time left. */
  lines(path: string, text: string) {
    if (!this.signals.length) return []
    return lineSpare(path, text, this.signals).filter(({ ns }) => this.all || this.level(ns))
  }
}

const number = (ns: number) => Math.abs(ns).toLocaleString('en-US', { maximumFractionDigits: 1 })
export const spareText = (ns: number) =>
  ns < 0 ? number(ns) + ' ns too slow' : number(ns) + ' ns to spare'
