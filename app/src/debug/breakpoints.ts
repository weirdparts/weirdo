import { useSyncExternalStore } from 'react'
import type { Breakpoint } from './debugger.ts'

/** The project's own files with code for the processor. */
export const isCode = (path: string) =>
  /\.(c|cc|cpp|cxx|h|hpp|ino|rs)$/.test(path) && !path.startsWith('vendor/')

/** The lines to stop at in a project, kept in this browser. */
export class Breakpoints {
  list: Breakpoint[]
  private key: string
  private listeners = new Set<() => void>()
  constructor(project: string) {
    this.key = 'weirdo:breakpoints:' + project
    try {
      this.list = JSON.parse(localStorage.getItem(this.key) ?? '[]')
    } catch {
      this.list = []
    }
  }
  subscribe = (listener: () => void) => {
    this.listeners.add(listener)
    return () => void this.listeners.delete(listener)
  }
  read = () => this.list
  set(list: Breakpoint[]) {
    this.list = list
    try {
      localStorage.setItem(this.key, JSON.stringify(list))
    } catch {
      // They last until this tab closes.
    }
    for (const listener of this.listeners) listener()
  }
  in(path: string) {
    return this.list.filter((b) => b.path === path).map((b) => b.line)
  }
  toggle(path: string, line: number) {
    const rest = this.list.filter((b) => b.path !== path || b.line !== line)
    this.set(rest.length < this.list.length ? rest : [...rest, { path, line }])
  }
  /** Replace the lines of one file, which moved with an edit. */
  move(path: string, lines: number[]) {
    const old = this.in(path)
    if (old.length === lines.length && old.every((line, i) => line === lines[i])) return
    const rest = this.list.filter((b) => b.path !== path)
    this.set([...rest, ...[...new Set(lines)].map((line) => ({ path, line }))])
  }
}

export const useBreakpoints = (breakpoints: Breakpoints) =>
  useSyncExternalStore(breakpoints.subscribe, breakpoints.read)
