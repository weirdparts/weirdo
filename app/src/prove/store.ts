import type { Report } from '../circuit/report'
import type { ProofCircuit } from '../cli'
import { isBench, isCircuit, isUnit, isVhdl } from '../verilog/files.ts'
import type { Files } from '../workspace'
import type { Check } from './run'

/** The results of the last proof, which the code shows while they are true. */
export class Proof {
  checks: Check[] = []
  files: Files = {}
  /** The netlist of each module that was proved, to explain its signals. */
  circuits = new Map<string, Report>()
  current = false
  private listeners = new Set<() => void>()
  private tell() {
    for (const listener of this.listeners) listener()
  }
  start(files: Files) {
    Object.assign(this, { checks: [], files, circuits: new Map(), current: true })
    this.tell()
  }
  add({ module, modules }: ProofCircuit) {
    const nothing = {
      pins: [],
      space: [],
      clocks: [],
      path: null,
      packaged: false,
      warnings: [],
      rules: [],
    }
    this.circuits.set(module, { ...nothing, modules })
  }
  show(check: Check) {
    this.checks = [...this.checks, check]
    this.tell()
  }
  /** The project has these files now. */
  follow(files: Files) {
    const names = new Set([...Object.keys(files), ...Object.keys(this.files)])
    const rules = this.checks.some((check) => check.rule)
    const current = [...names]
      .filter((path) => (isCircuit(path) && !isBench(path)) || (rules && path === 'weird.toml'))
      .every((path) => files[path] === this.files[path])
    if (current === this.current) return
    this.current = current
    this.tell()
  }
  /** What a file's lines should show. The worst result counts where a line has more than one. */
  marks(path: string) {
    const lines = new Map<number, Check>()
    if (!this.current) return lines
    for (const check of this.checks) {
      const { line } = check.at
      if (check.at.path === path && rank(check) >= rank(lines.get(line))) lines.set(line, check)
    }
    return lines
  }
  /** The results while they are true. */
  results = () => (this.current ? this.checks : nothing)
  subscribe = (listener: () => void) => {
    this.listeners.add(listener)
    return () => void this.listeners.delete(listener)
  }
}

const nothing: Check[] = []
const order = ['proved', 'reached', 'holds', 'timeout', 'skipped', 'missed', 'failed']
const rank = (check?: Check) => (check ? order.indexOf(check.outcome) : -1)
export const good = ({ outcome }: Check) => outcome === 'proved' || outcome === 'reached'
export const bad = ({ outcome }: Check) => outcome === 'failed' || outcome === 'missed'

/** Whether a circuit has something to prove. */
export const provable = (path: string, text: string) =>
  isUnit(path) &&
  !isBench(path) &&
  (isVhdl(path) ? /^(?!.*--.*assert).*\bassert\b/im : /\b(assert|cover)\s*(property\s*)?\(/).test(
    text,
  )
