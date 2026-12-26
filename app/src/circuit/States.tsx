import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { Maximize2, Play, ZoomIn, ZoomOut } from 'lucide-react'
import type { Location } from '../QuickOpen'
import { viewed } from '../moment/scopes'
import { useMoment, type Moment } from '../moment/store'
import { bits, changeAt } from '../simulation/vcd'
import { anywhere, layoutStates, moveLabel, stateHeight, stateWidth, type Layout } from './layout'
import type { Place } from './report'
import type { Machine, Placed } from './machines'
import { useView } from './useView'

type Point = { x: number; y: number }

/** A line with round corners. */
function curve(points: Point[]) {
  let line = `M${points[0].x} ${points[0].y}`
  for (let i = 1; i < points.length - 1; i++) {
    const [before, corner, after] = [points[i - 1], points[i], points[i + 1]]
    const toward = (to: Point) => {
      const length = Math.hypot(to.x - corner.x, to.y - corner.y) || 1
      const by = Math.min(9, length / 2) / length
      return `${corner.x + (to.x - corner.x) * by} ${corner.y + (to.y - corner.y) * by}`
    }
    line += `L${toward(before)}Q${corner.x} ${corner.y} ${toward(after)}`
  }
  const end = points.at(-1)!
  return line + `L${end.x} ${end.y}`
}

/** What a run did with the machine: when it was where, and which moves it made. */
function history({ moves }: Machine, times: Float64Array, read: (change: number) => string) {
  const entered = new Map<string, number[]>()
  const taken = moves.map((): number[] => [])
  let impossible: { from: string; to: string; time: number } | undefined
  let before = ''
  times.forEach((time, change) => {
    const value = read(change)
    const list = entered.get(value)
    if (list) list.push(time)
    else entered.set(value, [time])
    if (before && before !== value && !/[xz]/.test(before + value)) {
      const direct = moves.findIndex((move) => move.from === before && move.to === value)
      const at =
        direct < 0
          ? moves.findIndex((move) => move.from === undefined && move.to === value)
          : direct
      if (at >= 0) taken[at].push(time)
      else impossible ??= { from: before, to: value, time }
    }
    before = value
  })
  return { entered, taken, impossible }
}

/** The states that a register goes through, and what moves it from one to the next. */
export default function States({
  machines,
  chosen,
  choose,
  go,
  moment,
  simulate,
  matches,
  exact,
  tabs,
}: {
  machines: Placed[]
  /** The name of the one in view. */
  chosen?: string
  choose: (name: string) => void
  go: (location: Location) => void
  moment: Moment
  simulate: () => void
  matches: boolean
  /** The waves have every clock. */
  exact: boolean
  tabs: ReactNode
}) {
  const { machine, module, way, name } = machines.find((m) => m.name === chosen) ?? machines[0]
  const { states, moves } = machine
  // Editing another file finds the same machines again.
  const key = useMemo(() => JSON.stringify(machine), [machine])
  const [result, setResult] = useState<{ key: string; placed: Layout }>()
  const placed = result?.key === key ? result.placed : undefined
  const [error, setError] = useState('')
  const [selected, setSelected] = useState<string>()
  const [hovered, setHovered] = useState<string>()
  const svg = useRef<SVGSVGElement>(null)
  useEffect(() => {
    setError('')
    setSelected(undefined)
    setHovered(undefined)
    let current = true
    layoutStates(machine).then(
      (placed) => current && setResult({ key, placed }),
      (e: Error) => current && setError(e.message),
    )
    return () => {
      current = false
    }
  }, [key])
  const { view, fit, zoom, drag, handlers } = useView(svg, placed, { largest: 1.5 })

  const { run: last, time, signal: near } = useMoment(moment)
  const run = matches ? last : undefined
  const signal = useMemo(
    () => run && viewed(run.instances, way, module.name, near)?.signals.get(machine.register),
    [run, way, module, near, machine],
  )
  const seen = useMemo(
    () =>
      run && signal && signal.width === states[0].value.length
        ? history(machine, signal.times, (change) => bits(run.waves, signal, change))
        : undefined,
    [run, signal, machine],
  )
  const change = seen ? changeAt(signal!, time) : -1
  const now = change < 0 ? undefined : bits(run!.waves, signal!, change)
  const moved = change < 0 ? undefined : signal!.times[change]
  const latest = moved === undefined ? -1 : seen!.taken.findIndex((all) => all.includes(moved))
  const title = (value?: string) => states.find((s) => s.value === value)?.name ?? value

  /** Select something, and go to the next time that it happened. */
  function visit(id: string, times: number[] = []) {
    setSelected(id)
    if (!signal || !times.length) return
    const next = times.find((at) => at > time) ?? times[0]
    moment.set({ time: next, signal: signal.path, playing: false })
  }
  const jump = (at: Place) => go({ ...at, length: 0 })
  const press = (id: string, times?: number[]) => ({
    role: 'button',
    tabIndex: 0,
    onPointerUp: () => {
      if (drag.current?.moved) return
      drag.current = undefined
      visit(id, times)
    },
    onKeyDown: (e: React.KeyboardEvent) => e.key === 'Enter' && visit(id, times),
    onPointerEnter: () => setHovered(id),
    onPointerLeave: () => setHovered(undefined),
  })
  const about = hovered ?? selected
  const move = about?.startsWith('move') ? moves[+about.slice(4)] : undefined
  const state = states.find((s) => s.value === about)
  const often = (times: number[] = []) =>
    `${times.length} ${times.length === 1 ? 'time' : 'times'} in this run`
  const at = move ? move.at : state ? machine.at : undefined

  return (
    <div className="schematic states">
      <nav aria-label="State machines">
        {tabs}
        {machines.length > 1 ? (
          <select aria-label="State machine" value={name} onChange={(e) => choose(e.target.value)}>
            {machines.map((m) => (
              <option key={m.name}>{m.name}</option>
            ))}
          </select>
        ) : (
          <span>{name}</span>
        )}
        <span className="grow" />
        <button title="Zoom out" onClick={() => zoom(1 / 1.4)}>
          <ZoomOut size={15} />
        </button>
        <button title="Zoom in" onClick={() => zoom(1.4)}>
          <ZoomIn size={15} />
        </button>
        <button title="Show everything" onClick={fit}>
          <Maximize2 size={15} />
        </button>
      </nav>
      <svg ref={svg} aria-label={'States of ' + name} {...handlers}>
        <defs>
          {['', '-on'].map((kind) => (
            <marker
              key={kind}
              id={'arrow' + kind}
              viewBox="0 0 8 8"
              refX={7}
              refY={4}
              markerWidth={7}
              markerHeight={7}
              markerUnits="userSpaceOnUse"
              orient="auto"
            >
              <path d="M0 0L8 4L0 8Z" />
            </marker>
          ))}
        </defs>
        {placed && view && (
          <g transform={`translate(${view.x} ${view.y}) scale(${view.scale})`}>
            {moves.map(({ from, to, when }, i) => {
              const { points, label } = placed.wires[i]
              const line = curve(points)
              const id = 'move' + i
              const on = i === latest
              const times = seen?.taken[i]
              const text = when.filter(Boolean).join(' or ')
              return (
                <g
                  key={i}
                  className={
                    'move' +
                    (on ? ' on' : '') +
                    (about === id ? ' lit' : '') +
                    (times && !times.length ? ' never' : '')
                  }
                  aria-label={`${from === undefined ? 'Any state' : title(from)} to ${title(to)}${text && ' when ' + text}`}
                  {...press(id, times)}
                >
                  {on && moved === time && (
                    <path key={time} className="pulse" pathLength={1} d={line} />
                  )}
                  <path d={line} markerEnd={`url(#arrow${on ? '-on' : ''})`} />
                  <path className="target" d={line} />
                  {from === undefined && (
                    <circle
                      cx={placed.parts[anywhere(i)].x + 5}
                      cy={placed.parts[anywhere(i)].y + 5}
                      r={5}
                    />
                  )}
                  {label && (
                    <text x={label.x + 3} y={label.y + 7}>
                      <title>{text}</title>
                      {moveLabel(when)}
                    </text>
                  )}
                </g>
              )
            })}
            {states.map(({ value, name, reached }) => {
              const { x, y } = placed.parts[value]
              const width = stateWidth(name)
              const times = seen?.entered.get(value)
              return (
                <g
                  key={value}
                  className={
                    'state' +
                    (value === now ? ' on' : '') +
                    (about === value ? ' lit' : '') +
                    (value === machine.start ? ' start' : '') +
                    (!reached || (seen && !times) ? ' never' : '')
                  }
                  aria-label={'State ' + name}
                  aria-current={value === now || undefined}
                  transform={`translate(${x} ${y})`}
                  {...press(value, times)}
                >
                  {value === machine.start && (
                    <rect
                      className="ring"
                      x={-3.5}
                      y={-3.5}
                      width={width + 7}
                      height={stateHeight + 7}
                      rx={stateHeight / 2 + 3.5}
                    />
                  )}
                  <rect width={width} height={stateHeight} rx={stateHeight / 2} />
                  <text x={width / 2} y={stateHeight / 2} textAnchor="middle">
                    {name}
                  </text>
                </g>
              )
            })}
          </g>
        )}
      </svg>
      {!placed && <p className="schematic-wait">{error || 'Drawing…'}</p>}
      <div className="schematic-part">
        {move ? (
          <span>
            <strong>
              {move.from === undefined ? 'Any state' : title(move.from)} → {title(move.to)}
            </strong>{' '}
            {move.when.filter(Boolean).length > 0 && (
              <code>{move.when.filter(Boolean).join(' or ')}</code>
            )}{' '}
            {seen && 'Made ' + often(seen.taken[moves.indexOf(move)]) + '.'}
          </span>
        ) : state ? (
          <span>
            <strong>{state.name}</strong> <code>{state.value}</code>{' '}
            {state.reached
              ? [
                  state.value === machine.start && 'It starts here.',
                  seen && 'Entered ' + often(seen.entered.get(state.value)) + '.',
                ]
                  .filter(Boolean)
                  .join(' ')
              : 'Nothing in the code leads here.'}
          </span>
        ) : seen?.impossible && exact ? (
          <button
            className="bad"
            onClick={() =>
              moment.set({ time: seen.impossible!.time, signal: signal!.path, playing: false })
            }
          >
            It went from {title(seen.impossible.from)} to {title(seen.impossible.to)}, which the
            code can’t do.
          </button>
        ) : (
          <span>
            {seen
              ? `This run made ${seen.taken.filter((all) => all.length).length} of ${moves.length} moves. Select one to go to the next time.`
              : 'Select a state or a move to see when it happens.'}
          </span>
        )}
        {at && (
          <button onClick={() => jump(at)}>
            {at.path}:{at.line}
          </button>
        )}
        {!run && (
          <button className="ml-auto" onClick={simulate}>
            <Play size={12} fill="currentColor" /> Simulate to see it run
          </button>
        )}
        {run && !seen && <span className="ml-auto">Its register is not in the waves.</span>}
      </div>
    </div>
  )
}
