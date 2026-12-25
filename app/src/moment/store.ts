import { useSyncExternalStore } from 'react'
import { format, type Radix, type Signal, type Waves } from '../simulation/vcd.ts'
import { tickAt, type Instance } from './scopes.ts'

/** One run of the circuit, simulated or captured on the board. */
export type Run = {
  waves: Waves
  instances: Map<string, Instance>
  ticks: Float64Array
}
export type State = {
  run?: Run
  time: number
  /** The path of the selected signal. */
  signal?: string
  playing: boolean
  /** Ticks to play in a second. */
  rate: number
  radix: Record<string, Radix>
  /** What the code calls the values of a signal, by its path. */
  names?: Names
}
export type Names = Map<string, Map<string, string>>

/** How to write a signal's values, by name if they have one. */
export const radixOf = ({ radix, names }: Pick<State, 'radix' | 'names'>, path: string): Radix =>
  radix[path] ?? (names?.has(path) ? 'Name' : 'Hex')

export function valueOf(
  state: Pick<State, 'radix' | 'names'>,
  { path, kind }: Pick<Signal, 'path' | 'kind'>,
  value: string,
) {
  const radix = radixOf(state, path)
  return (radix === 'Name' && state.names?.get(path)?.get(value)) || format(value, kind, radix)
}

/**
 * The moment that the waves, the code and the schematic all show. It changes on
 * every frame while it plays, so only what shows it subscribes to it.
 */
export class Moment {
  state: State = { time: 0, playing: false, rate: 10, radix: {} }
  private listeners = new Set<() => void>()
  set(next: Partial<State>) {
    this.state = { ...this.state, ...next }
    for (const listener of this.listeners) listener()
  }
  subscribe = (listener: () => void) => {
    this.listeners.add(listener)
    return () => void this.listeners.delete(listener)
  }
  read = () => this.state

  /** Go to the clock edge that is so many away. */
  step(count: number) {
    const { run, time } = this.state
    if (!run?.ticks.length) return
    const at = tickAt(run.ticks, time)
    const from = count < 0 && run.ticks[at] !== time ? at + 1 : at
    const next = Math.max(0, Math.min(run.ticks.length - 1, from + count))
    this.set({ time: run.ticks[next] })
  }
  /** The start of the clock before the one in view, to tell what just changed. */
  before() {
    const { run, time } = this.state
    if (!run) return time
    const at = tickAt(run.ticks, time)
    return at > 0 ? (run.ticks[at] === time ? run.ticks[at - 1] : run.ticks[at]) : -1
  }
}

export const useMoment = (moment: Moment) => useSyncExternalStore(moment.subscribe, moment.read)

/** A signal of the design that does something, to have one selected. */
export function firstSignal({ waves, instances }: Run) {
  const busy = [...instances.values()].flatMap(({ parent, signals }) =>
    [...signals.values()]
      .filter((s) => s.times.length > 2 && !/^(clk|clock)$/i.test(s.name))
      .map(({ path, kind }) => ({ path, rank: (parent ? 2 : 0) + (kind === 'reg' ? 1 : 0) })),
  )
  busy.sort((a, b) => b.rank - a.rank)
  return busy[0]?.path ?? waves.scopes[0]?.signals[0]?.path
}

export function signalAt(run: Run | undefined, path = ''): Signal | undefined {
  const dot = path.lastIndexOf('.')
  return run?.instances.get(path.slice(0, dot))?.signals.get(path.slice(dot + 1))
}
