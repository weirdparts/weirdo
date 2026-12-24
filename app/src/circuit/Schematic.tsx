import { memo, useEffect, useMemo, useRef, useState } from 'react'
import { ChevronRight, Maximize2, Play, ZoomIn, ZoomOut } from 'lucide-react'
import type { Location } from '../QuickOpen'
import { explain, netlist } from '../moment/explain'
import { signalAt, useMoment, type Moment } from '../moment/store'
import { circuitLookup, lookup, viewed } from '../moment/scopes'
import { format } from '../simulation/vcd'
import { portBits, selected as taken, type State } from './evaluate'
import { graph, type Graph, type Part, type Wire } from './graph'
import { layout, type Layout } from './layout'
import type { Bit, Place, Report } from './report'

/** The instances from the top of the circuit to the one in view. */
export type Way = { id: string; instance: string }[]

/** Placing more parts than this takes long, and nobody can read the result. */
const most = 700

const outline: Partial<Record<Part['shape'], (w: number, h: number) => string>> = {
  and: (w, h) => `M0 0H${w - h / 2}A${h / 2} ${h / 2} 0 0 1 ${w - h / 2} ${h}H0Z`,
  or: (w, h) =>
    `M0 0H${w * 0.35}Q${w * 0.8} 0 ${w} ${h / 2}Q${w * 0.8} ${h} ${w * 0.35} ${h}H0Q${w * 0.25} ${h / 2} 0 0Z`,
  xor: (w, h) =>
    `M6 0H${w * 0.4}Q${w * 0.8} 0 ${w} ${h / 2}Q${w * 0.8} ${h} ${w * 0.4} ${h}H6Q${w * 0.35} ${h / 2} 6 0ZM0 0Q${w * 0.25} ${h / 2} 0 ${h}`,
  not: (w, h) => `M0 0L${w - 7} ${h / 2}L0 ${h}Z`,
  mux: (w, h) => `M0 0L${w} 10V${h - 10}L0 ${h}Z`,
}

type Point = { x: number; y: number }
const lineOf = (points: Point[]) => 'M' + points.map((p) => p.x + ' ' + p.y).join('L')

const WireLine = memo(function WireLine({
  wire,
  placed,
  state,
  pulse,
  hover,
  select,
}: {
  wire: Wire
  placed: Layout['wires'][string]
  /** Classes for what is on it. */
  state: string
  /** Changes when the value does, to send a pulse along the wire. */
  pulse?: number
  hover: (wire?: Wire) => void
  select: (wire: Wire) => void
}) {
  const { points, label } = placed
  const line = useMemo(() => lineOf(points), [points])
  return (
    <g
      className={'wire' + (wire.bits > 1 ? ' bus' : '') + state}
      onPointerEnter={() => hover(wire)}
      onPointerLeave={() => hover()}
      onClick={() => select(wire)}
    >
      {pulse !== undefined && <path key={pulse} className="pulse" pathLength={1} d={line} />}
      <path d={line} />
      <path className="target" d={line} />
      {label && (
        <text x={label.x + 3} y={label.y + 7}>
          {wire.label}
        </text>
      )}
    </g>
  )
})

const Symbol = memo(function Symbol({ part }: { part: Part }) {
  const { shape, width: w, height: h, label, pins } = part
  if (shape === 'constant')
    return (
      <text x={w - 4} y={h / 2} textAnchor="end">
        {label}
      </text>
    )
  if (shape === 'join') return <rect className="solid" width={w} height={h} rx={1} />
  if (shape === 'operator')
    return (
      <>
        <circle cx={w / 2} cy={h / 2} r={w / 2} />
        <text className="sign" x={w / 2} y={h / 2} textAnchor="middle">
          {label}
        </text>
      </>
    )
  if (shape === 'port')
    return (
      <>
        <path
          d={
            part.output
              ? `M0 ${h / 2}L8 0H${w}V${h}H8Z`
              : `M0 0H${w - 8}L${w} ${h / 2}L${w - 8} ${h}H0Z`
          }
        />
        <text x={part.output ? w - 6 : 6} y={h / 2} textAnchor={part.output ? 'end' : 'start'}>
          {label}
        </text>
      </>
    )
  const path = outline[shape]
  if (path)
    return (
      <>
        <path d={path(w, h)} />
        {(shape === 'not' || part.inverted) && <circle cx={w - 3.5} cy={h / 2} r={3.5} />}
        {pins.map(
          (pin) =>
            pin.label && (
              <text className="pin" key={pin.id} x={5} y={pin.y}>
                {pin.label}
              </text>
            ),
        )}
      </>
    )
  return (
    <>
      <rect width={w} height={h} rx={shape === 'box' ? 4 : 1} />
      <text className="name" x={w / 2} y={13} textAnchor="middle">
        {label}
      </text>
      {shape === 'register' && <path className="clock" d={`M0 ${h - 13}l7 5l-7 5`} />}
      {pins.map(
        (pin) =>
          pin.label && (
            <text
              className="pin"
              key={pin.id}
              x={pin.side === 'left' ? 6 : w - 6}
              y={pin.y}
              textAnchor={pin.side === 'left' ? 'start' : 'end'}
            >
              {pin.label}
            </text>
          ),
      )}
    </>
  )
})

/** The way through a multiplexer. */
function Taken({ part, now }: { part: Part; now: State }) {
  const { cell, width, height } = part
  const ways = taken(now.read(portBits(cell!, 'S')))
  if (ways.length > 1) return null
  const y = 16 + ways[0] * 20
  return <path className="taken" d={`M13 ${y}L${width} ${height / 2}`} />
}

type View = { x: number; y: number; scale: number }

export default function Schematic({
  report,
  path,
  open,
  go,
  moment,
  simulate,
  matches,
}: {
  report: Report
  path: Way
  open: (path: Way) => void
  go: (location: Location) => void
  moment: Moment
  simulate: () => void
  matches: boolean
}) {
  const { modules } = report
  const module = modules.find((m) => m.id === path.at(-1)!.id)!
  const drawing = useMemo(() => graph(module, modules), [module, modules])
  const large = drawing.parts.length > most
  const [result, setResult] = useState<{ drawing: Graph; placed: Layout }>()
  // A layout only fits the drawing it was made for.
  const placed = result?.drawing === drawing ? result.placed : undefined
  const [error, setError] = useState('')
  const [view, setView] = useState<View>()
  const [selected, setSelected] = useState<string>()
  const [hovered, setHovered] = useState<Wire>()
  const svg = useRef<SVGSVGElement>(null)
  const drag = useRef<{ x: number; y: number; moved: boolean } | undefined>(undefined)

  useEffect(() => {
    setError('')
    setSelected(undefined)
    setHovered(undefined)
    if (large) return
    let current = true
    layout(drawing).then(
      (placed) => current && setResult({ drawing, placed }),
      (e: Error) => current && setError(e.message),
    )
    return () => {
      current = false
    }
  }, [drawing, large])

  function fit() {
    if (!placed || !svg.current) return
    const { clientWidth, clientHeight } = svg.current
    // Small modules stay at their size. Large ones start at the left, where
    // they can be read.
    const scale = Math.min(1.25, clientWidth / placed.width, clientHeight / placed.height)
    setView({
      scale,
      x: (clientWidth - placed.width * scale) / 2,
      y: (clientHeight - placed.height * scale) / 2,
    })
  }
  useEffect(fit, [placed])

  function zoom(factor: number, at?: { x: number; y: number }) {
    setView((old) => {
      if (!old) return old
      const { clientWidth, clientHeight } = svg.current!
      const { x, y } = at ?? { x: clientWidth / 2, y: clientHeight / 2 }
      const scale = Math.max(0.05, Math.min(4, old.scale * factor))
      const by = scale / old.scale
      return { scale, x: x - (x - old.x) * by, y: y - (y - old.y) * by }
    })
  }
  // React's wheel listeners can't stop the page from zooming.
  useEffect(() => {
    const element = svg.current
    if (!element) return
    const wheel = (event: WheelEvent) => {
      event.preventDefault()
      const box = element.getBoundingClientRect()
      if (event.ctrlKey || event.metaKey)
        zoom(Math.exp(-event.deltaY / 200), {
          x: event.clientX - box.left,
          y: event.clientY - box.top,
        })
      else setView((old) => old && { ...old, x: old.x - event.deltaX, y: old.y - event.deltaY })
    }
    element.addEventListener('wheel', wheel, { passive: false })
    return () => element.removeEventListener('wheel', wheel)
  }, [large])

  const jump = (at: Place) => go({ ...at, length: 0 })
  const part = drawing.parts.find((p) => p.id === selected)
  function activate(target: Part) {
    if (target.opens) open([...path, { id: target.opens, instance: target.label }])
    else if (target.at) jump(target.at)
  }
  // What everything has at the moment that the waves and the code show too.
  const { run: last, time, signal, playing, rate, radix } = useMoment(moment)
  const run = matches ? last : undefined
  const circuit = useMemo(() => netlist(report, module), [report, module])
  const instance = useMemo(
    () => run && viewed(run.instances, path, module.name, signal),
    [run, path, module, signal],
  )
  const inside = instance?.path
  const top = path.length === 1 && !module.at
  const [now, old] = useMemo(() => {
    if (!run || !(instance || top)) return []
    const at = (time: number) =>
      circuit.at(
        instance
          ? lookup(run.waves, instance, time, module)
          : circuitLookup(run.waves, run.instances, report, module, time),
      )
    return [at(time), at(moment.before())]
  }, [run, inside, top, circuit, time])
  /** The recorded signal that some bits are, or are a part of. */
  function pathOf(bits: Bit[]) {
    const names = (circuit.names.get(bits.find((bit) => typeof bit === 'number')!) ?? [])
      .filter((net) => instance?.signals.has(net.name))
      .sort((a, b) => +(b.size === bits.length) - +(a.size === bits.length) || a.size - b.size)
    return names[0] && inside + '.' + names[0].name
  }
  const nameOf = (wire: Wire) =>
    wire.label.match(/^[^[]/) ? wire.label : (pathOf(wire.carries)?.split('.').at(-1) ?? 'Wire')
  const pick = (bits: Bit[] = []) => {
    const signal = pathOf(bits)
    if (signal) moment.set({ signal })
  }
  // The same function each time, so that wires without news are not drawn again.
  const latest = useRef(pick)
  latest.current = pick
  const [choose] = useState(() => (wire: Wire) => latest.current(wire.carries))
  const show = (bits: Bit[]) => {
    const value = [...now!.read(bits)].reverse().join('')
    const signal = signalAt(run, pathOf(bits))
    const own = signal?.width === bits.length && radix[signal.path]
    return format(value, 'wire', own || 'Hex')
  }
  // Why the selected signal has its value, and what everything was at that time.
  const reason = useMemo(() => {
    if (!run || !instance || !signal || playing) return
    if (inside !== signal.slice(0, signal.lastIndexOf('.'))) return
    const through = explain(run.waves, run.instances, report, signal, time)?.through
    if (through?.instance !== inside) return
    const state = circuit.at(lookup(run.waves, instance, through.time, module))
    return { bits: through.bits, state }
  }, [run, report, signal, time, playing, inside, circuit])
  const chosen = new Set(
    inside && signal?.startsWith(inside + '.')
      ? module.nets.find((net) => inside + '.' + net.name === signal)?.bits
      : [],
  )
  const parts = useMemo(() => new Map(drawing.parts.map((p) => [p.id, p])), [drawing])
  /** Whether what caused the selected signal's value came through this wire. */
  const onWay = (wire: Wire): boolean => {
    if (!reason || !wire.carries.some((bit) => reason.bits.has(bit))) return false
    const [to, pin] = [
      wire.to.slice(0, wire.to.lastIndexOf('/')),
      +wire.to.slice(wire.to.lastIndexOf('/') + 1),
    ]
    const part = parts.get(to)!
    if (part.shape === 'join')
      return drawing.wires.some((next) => next.from.startsWith(to + '/') && onWay(next))
    if (part.holds) return part.holds.some((bit) => chosen.has(bit))
    if (!part.cell) return false
    if (part.shape === 'mux' && pin < part.pins.length - 2)
      if (!taken(reason.state.read(portBits(part.cell, 'S'))).includes(pin)) return false
    return portBits(part.cell, 'Y').some((bit) => reason.bits.has(bit))
  }
  /** Too fast to follow a pulse along each wire. */
  const still = playing && rate > 10
  function carrying(wire: Wire) {
    if (!now || !old) return {}
    const value = now.read(wire.carries)
    // Most of the generated module is not in a simulation.
    const unknown = top ? '' : ' unknown'
    const state = value.includes('x') ? unknown : value.includes('1') ? ' high' : ' low'
    const why = onWay(wire) ? ' why' : ''
    const on = wire.carries.some((bit) => typeof bit === 'number' && chosen.has(bit)) ? ' lit' : ''
    const changed = !still && value !== old.read(wire.carries)
    return { state: state + why + on, pulse: changed ? time : undefined }
  }
  // Each value is written once, where its wires start.
  const values = new Map<string, Wire>()
  if (now)
    for (const wire of drawing.wires)
      if (wire.bits > 1 && !/^(constant|join)/.test(wire.from)) {
        const other = values.get(wire.from)
        if (!other || wire.bits > other.bits) values.set(wire.from, wire)
      }
  const registers = new Set(
    drawing.parts.flatMap((p) => (p.shape === 'register' ? p.pins.map((pin) => pin.id) : [])),
  )

  // The wires of one signal light up together, and a part's when it is selected.
  const lit = new Set<string>()
  for (const wire of drawing.wires)
    if (
      wire.from === hovered?.from ||
      part?.pins.some((pin) => pin.id === wire.from || pin.id === wire.to)
    )
      lit.add(wire.id)

  return (
    <div className="schematic">
      <nav aria-label="Modules">
        {path.map(({ id, instance }, i) => (
          <span key={i}>
            {i > 0 && <ChevronRight size={13} />}
            <button
              title={instance}
              disabled={i === path.length - 1}
              onClick={() => open(path.slice(0, i + 1))}
            >
              {modules.find((m) => m.id === id)?.name}
            </button>
          </span>
        ))}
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
      {large ? (
        <div className="schematic-list">
          <p>
            {module.name} has {drawing.parts.length} parts, too many to draw.
            {module.cells.some((c) => modules.some((m) => m.id === c.type)) &&
              ' Open one of its modules.'}
          </p>
          {module.cells.map((cell) => {
            const inside = modules.find((m) => m.id === cell.type)
            return (
              inside && (
                <button
                  key={cell.name}
                  onClick={() => open([...path, { id: inside.id, instance: cell.name }])}
                >
                  {cell.name} <small>{inside.name}</small>
                </button>
              )
            )
          })}
        </div>
      ) : (
        <svg
          ref={svg}
          aria-label={'Schematic of ' + module.name}
          onPointerDown={(e) => {
            if (e.button) return
            drag.current = { x: e.clientX, y: e.clientY, moved: false }
          }}
          onPointerMove={(e) => {
            const from = drag.current
            if (!from) return
            const [dx, dy] = [e.clientX - from.x, e.clientY - from.y]
            if (!from.moved && Math.hypot(dx, dy) < 4) return
            // Capturing a plain click would send it here instead of to the part.
            if (!from.moved) e.currentTarget.setPointerCapture(e.pointerId)
            drag.current = { x: e.clientX, y: e.clientY, moved: true }
            setView((old) => old && { ...old, x: old.x + dx, y: old.y + dy })
          }}
          onPointerUp={() => {
            if (drag.current && !drag.current.moved) setSelected(undefined)
            drag.current = undefined
          }}
          onPointerCancel={() => (drag.current = undefined)}
        >
          {placed && view && (
            <g transform={`translate(${view.x} ${view.y}) scale(${view.scale})`}>
              {drawing.wires.map((wire) => {
                const { state = '', pulse } = carrying(wire)
                return (
                  <WireLine
                    key={wire.id}
                    wire={wire}
                    placed={placed.wires[wire.id]}
                    state={state + (lit.has(wire.id) ? ' lit' : '')}
                    pulse={pulse}
                    hover={setHovered}
                    select={choose}
                  />
                )
              })}
              {placed.dots.map((dot) => (
                <circle className="dot" key={dot.x + ',' + dot.y} cx={dot.x} cy={dot.y} r={2.2} />
              ))}
              {drawing.parts.map((p) => {
                const at = placed.parts[p.id]
                const passive = p.shape === 'constant' || p.shape === 'join'
                const select = () => {
                  setSelected(p.id)
                  pick(p.holds)
                }
                return (
                  <g
                    key={p.id}
                    className={
                      'part ' +
                      p.shape +
                      (p.opens ? ' opens' : '') +
                      (selected === p.id ? ' on' : '')
                    }
                    transform={`translate(${at.x} ${at.y})`}
                    {...(!passive && {
                      role: 'button',
                      tabIndex: 0,
                      'aria-label': [p.title, p.label].filter(Boolean).join(' '),
                      onPointerUp: (e) => {
                        if (drag.current?.moved) return
                        e.stopPropagation()
                        drag.current = undefined
                        select()
                      },
                      onDoubleClick: () => activate(p),
                      onFocus: select,
                      onKeyDown: (e) => e.key === 'Enter' && activate(p),
                    })}
                  >
                    <title>{p.title}</title>
                    <Symbol part={p} />
                    {now && p.shape === 'register' && (
                      <text className="value" x={p.width / 2} y={28} textAnchor="middle">
                        {show(p.holds!)}
                      </text>
                    )}
                    {now && p.shape === 'mux' && <Taken part={p} now={now} />}
                  </g>
                )
              })}
              {[...values.values()].map((wire) => {
                if (registers.has(wire.from)) return null
                const [start] = placed.wires[wire.id].points
                const text = show(wire.carries)
                return (
                  <g
                    key={wire.from}
                    className="wire-value"
                    transform={`translate(${start.x + 4} ${start.y - 9})`}
                  >
                    <rect x={-2} y={-6} width={text.length * 6 + 4} height={12} rx={2} />
                    <text>{text}</text>
                  </g>
                )
              })}
            </g>
          )}
        </svg>
      )}
      {!large && !placed && <p className="schematic-wait">{error || 'Drawing…'}</p>}
      <div className="schematic-part">
        {hovered && now ? (
          <span>
            <strong>{nameOf(hovered)}</strong> <code>{show(hovered.carries)}</code>
          </span>
        ) : part ? (
          <>
            <span>
              <strong>{part.title}</strong> {part.label}
            </span>
            {part.opens && <button onClick={() => activate(part)}>Open module</button>}
            {part.at && (
              <button onClick={() => jump(part.at!)}>
                {part.at.path}:{part.at.line}
              </button>
            )}
          </>
        ) : (
          <span>
            {now
              ? 'Select a wire or a register to follow its signal.'
              : 'Select a part to see its line. Drag to move, hold Ctrl or ⌘ and scroll to zoom.'}
          </span>
        )}
        {!run && (
          <button className="ml-auto" onClick={simulate}>
            <Play size={12} fill="currentColor" /> Simulate to see it run
          </button>
        )}
        {run && !now && <span className="ml-auto">This module is not in the waves.</span>}
      </div>
    </div>
  )
}
