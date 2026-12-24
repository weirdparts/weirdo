import { useEffect, useMemo, useRef, useState } from 'react'
import { ChevronRight, Maximize2, ZoomIn, ZoomOut } from 'lucide-react'
import type { Location } from '../QuickOpen'
import { graph, type Graph, type Part } from './graph'
import { layout, type Layout } from './layout'
import type { Module, Place } from './report'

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

function Symbol({ part }: { part: Part }) {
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
}

type View = { x: number; y: number; scale: number }

export default function Schematic({
  modules,
  path,
  open,
  go,
}: {
  modules: Module[]
  /** Ids of the modules from the first one to the one in view. */
  path: string[]
  open: (path: string[]) => void
  go: (location: Location) => void
}) {
  const module = modules.find((m) => m.id === path.at(-1))!
  const drawing = useMemo(() => graph(module, modules), [module, modules])
  const large = drawing.parts.length > most
  const [result, setResult] = useState<{ drawing: Graph; placed: Layout }>()
  // A layout only fits the drawing it was made for.
  const placed = result?.drawing === drawing ? result.placed : undefined
  const [error, setError] = useState('')
  const [view, setView] = useState<View>()
  const [selected, setSelected] = useState<string>()
  const [hovered, setHovered] = useState<string>()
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
    if (target.opens) open([...path, target.opens])
    else if (target.at) jump(target.at)
  }
  // The wires of one signal light up together, and a part's when it is selected.
  const lit = new Set<string>()
  for (const wire of drawing.wires)
    if (
      wire.from === hovered ||
      part?.pins.some((pin) => pin.id === wire.from || pin.id === wire.to)
    )
      lit.add(wire.id)

  return (
    <div className="schematic">
      <nav aria-label="Modules">
        {path.map((id, i) => (
          <span key={i}>
            {i > 0 && <ChevronRight size={13} />}
            <button disabled={i === path.length - 1} onClick={() => open(path.slice(0, i + 1))}>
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
                <button key={cell.name} onClick={() => open([...path, inside.id])}>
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
                const { points, label } = placed.wires[wire.id]
                const line = points.map((p) => p.x + ' ' + p.y).join('L')
                return (
                  <g
                    key={wire.id}
                    className={
                      'wire' + (wire.bits > 1 ? ' bus' : '') + (lit.has(wire.id) ? ' lit' : '')
                    }
                    onPointerEnter={() => setHovered(wire.from)}
                    onPointerLeave={() => setHovered(undefined)}
                  >
                    <path d={'M' + line} />
                    <path className="target" d={'M' + line} />
                    {label && (
                      <text x={label.x + 3} y={label.y + 7}>
                        {wire.label}
                      </text>
                    )}
                  </g>
                )
              })}
              {placed.dots.map((dot) => (
                <circle className="dot" key={dot.x + ',' + dot.y} cx={dot.x} cy={dot.y} r={2.2} />
              ))}
              {drawing.parts.map((p) => {
                const at = placed.parts[p.id]
                const passive = p.shape === 'constant' || p.shape === 'join'
                const select = () => setSelected(p.id)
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
                  </g>
                )
              })}
            </g>
          )}
        </svg>
      )}
      {!large && !placed && <p className="schematic-wait">{error || 'Drawing…'}</p>}
      <div className="schematic-part">
        {part ? (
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
            Select a part to see its line. Drag to move, hold Ctrl or ⌘ and scroll to zoom.
          </span>
        )}
      </div>
    </div>
  )
}
