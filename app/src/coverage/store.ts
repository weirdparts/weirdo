import { isBench, isCircuit } from '../verilog/files.ts'
import type { Files } from '../workspace'

/** How many are covered, of how many. */
export type Count = [number, number]
export type Gap = { line: number; end: number; text: string }
export type CoverageReport = {
  lines: Count
  branches: Count
  bits: Count
  files: {
    path: string
    /** What happened on each line that does something. */
    lines: Record<number, 'hit' | 'part' | 'missed'>
    gaps: Gap[]
    /** Signals with bits that never changed. */
    signals: Gap[]
    /** Blocks that can't be measured. */
    unread: number[]
  }[]
}

/** Never 100 unless all are covered. */
export const percent = ([hit, all]: Count) => (all ? Math.floor((100 * hit) / all) : 100)

/** What the last simulation reached, which the code shows on request. */
export class Coverage {
  report?: CoverageReport
  open = false
  private files: Files = {}
  private current = true
  private version = 0
  private listeners = new Set<() => void>()
  private tell() {
    this.version++
    for (const listener of this.listeners) listener()
  }
  show(report: CoverageReport | undefined, files: Files = {}) {
    Object.assign(this, { report, files, current: true })
    this.tell()
  }
  toggle = () => {
    this.open = !this.open
    this.tell()
  }
  /** The project has these files now. */
  follow(files: Files) {
    const names = new Set([...Object.keys(files), ...Object.keys(this.files)])
    const current = [...names]
      .filter((path) => isCircuit(path) && !isBench(path))
      .every((path) => files[path] === this.files[path])
    if (current === this.current) return
    this.current = current
    this.tell()
  }
  /** What to show in a file. */
  of(path: string) {
    if (!this.open || !this.current) return
    return this.report?.files.find((file) => file.path === path)
  }
  subscribe = (listener: () => void) => {
    this.listeners.add(listener)
    return () => void this.listeners.delete(listener)
  }
  read = () => this.version
}
