import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { Maximize2, Play, Timer, ZoomIn, ZoomOut } from 'lucide-react'
import { useColorMode } from '../ColorMode'
import type { Location } from '../QuickOpen'
import { useMoment, type Moment } from '../moment/store'
import { prepare } from '../simulation/draw'
import { bits, changeAt } from '../simulation/vcd'
import { usePreference } from '../usePreference'
import {
  columns,
  padsAt,
  partsOf,
  recorded,
  rows,
  slowest,
  tileAt,
  type Chip,
  type ChipCell,
} from './chip'
import type { Report } from './report'
import { spareText, type Spare } from './spare'
import { useView } from './useView'

const tile = 48
const margin = 22
const size = { width: columns * tile + 2 * margin, height: rows * tile + 2 * margin }
type Mode = 'parts' | 'time' | 'run'
type Spot = { x: number; y: number; size: number }
type Point = [number, number]

const left = (x: number) => x * tile
/** The first row is at the bottom. */
const top = (y: number) => (rows - 1 - y) * tile
const middle = (x: number, y: number): Point => [left(x) + tile / 2, top(y) + tile / 2]

/** Where a pad is, at the edge of the chip. */
function padSpot(x: number, y: number, index: number): Spot {
  const count = padsAt(x, y)
  const step = tile / count
  const along = step * (index + 0.5) - 3.25
  const far = tile - 14
  return x === 0 || x === columns - 1
    ? { x: left(x) + (x ? far : 7.5), y: top(y) + along, size: 6.5 }
    : { x: left(x) + along, y: top(y) + (y ? 7.5 : far), size: 6.5 }
}

/**
 * A place for each cell. The slices of a tile and the pads are in their order on
 * the chip. The connections of the processor share a tile's place.
 */
function arrange(cells: ChipCell[]): Spot[] {
  const pad = ({ x, y, z, kind }: ChipCell) => kind === 'pin' && z % 100 < padsAt(x, y)
  const others = new Map<string, ChipCell[]>()
  for (const cell of cells)
    if (cell.kind !== 'memory' && cell.kind !== 'logic' && !pad(cell)) {
      const key = cell.x + ',' + cell.y
      others.set(key, [...(others.get(key) ?? []), cell])
    }
  return cells.map((cell) => {
    const { x, y, z, kind } = cell
    if (kind === 'memory') return { x: left(x) + 5, y: top(y) + 5, size: tile - 10 }
    if (pad(cell)) return padSpot(x, y, z % 100)
    const own = kind === 'logic' ? undefined : others.get(x + ',' + y)!
    const index = own ? own.indexOf(cell) : z
    const side = Math.max(4, Math.ceil(Math.sqrt(own?.length ?? 16)))
    const step = 42 / side
    return {
      x: left(x) + 3.75 + (index % side) * step,
      y: top(y) + tile - 3.75 - (Math.floor(index / side) + 1) * step,
      size: step - 2,
    }
  })
}

function palette() {
  const style = getComputedStyle(document.body)
  const read = (name: string) => style.getPropertyValue('--' + name).trim()
  return {
    parts: [1, 2, 3, 4].map((n) => read('part-' + n)),
    other: read('part-other'),
    ink: read('ink'),
    surface: read('surface'),
    tint: read('tint'),
    soft: read('soft'),
    line: read('line'),
    strong: read('line-strong'),
    muted: read('muted'),
    green: read('green'),
    warn: read('warn'),
    danger: read('danger'),
    mark: read('mark'),
  }
}

/** The circuit where it sits on the FPGA. */
export default function ChipView({
  report,
  chip,
  moment,
  simulate,
  matches,
  spare,
  go,
  tabs,
}: {
  report: Report
  chip: Chip
  moment: Moment
  simulate: () => void
  matches: boolean
  spare: Spare
  go: (location: Location) => void
  tabs: ReactNode
}) {
  const canvas = useRef<HTMLCanvasElement>(null)
  const [mode, setMode] = usePreference<Mode>('chip', 'parts')
  const [inCode, setInCode] = usePreference<boolean>('spare', false)
  const [selected, setSelected] = useState<number>()
  const [hovered, setHovered] = useState<number>()
  const [room, setRoom] = useState({ width: 0, height: 0 })
  const theme = useColorMode()
  const { view, fit, zoom, drag, handlers } = useView(canvas, size, { largest: 1.6 })
  const { cells, wires } = chip
  const spots = useMemo(() => arrange(cells), [cells])
  const { parts, others, of } = useMemo(() => partsOf(cells), [cells])
  const slow = useMemo(() => slowest(chip), [chip])
  const period = 1000 / Math.min(...report.clocks.map((clock) => clock.target))
  // Wires next to each other instead of on top of each other.
  const lanes = useMemo(
    () => wires.map((_, i): Point => [((i * 7) % 23) - 11, ((i * 13) % 23) - 11]),
    [wires],
  )

  const { run: last, time, playing } = useMoment(moment)
  const run = matches ? last : undefined
  const signals = useMemo(() => run && recorded(report, run), [run, report])
  const live = mode === 'run' && signals
  const values = useMemo(() => {
    if (!live || !run) return
    const read = (time: number) =>
      live.map((own) => own && bits(run.waves, own.signal, changeAt(own.signal, time))[own.at])
    return { now: read(time), before: read(moment.before()) }
  }, [live, run, time])

  const fitted = useRef('')
  useEffect(() => {
    // The canvas can close before this stops watching it.
    const own = canvas.current!
    const watch = new ResizeObserver(() => {
      const { clientWidth, clientHeight } = own
      setRoom({ width: clientWidth, height: clientHeight })
    })
    watch.observe(own)
    return () => watch.disconnect()
  }, [])
  useEffect(() => {
    const key = room.width + ',' + room.height
    if (room.width && fitted.current !== key) fit()
    fitted.current = key
  }, [room])

  const center = (index: number): Point => {
    const spot = spots[index]
    return [spot.x + spot.size / 2, spot.y + spot.size / 2]
  }
  const shown = hovered ?? selected
  const cell = shown === undefined ? undefined : cells[shown]

  useEffect(() => {
    const draw = prepare(canvas.current!, room.width, room.height)
    if (!draw || !view) return
    const color = palette()
    draw.translate(view.x, view.y)
    draw.scale(view.scale, view.scale)
    draw.translate(margin, margin)
    draw.lineJoin = draw.lineCap = 'round'
    const box = (x: number, y: number, w: number, h: number, r: number) => {
      draw.beginPath()
      draw.roundRect(x, y, w, h, r)
    }

    // The empty chip.
    box(-14, -14, columns * tile + 28, rows * tile + 28, 18)
    draw.fillStyle = color.tint
    draw.strokeStyle = color.strong
    draw.fill()
    draw.stroke()
    box(2, 2, 14 * tile - 4, 9 * tile - 4, 8)
    draw.fillStyle = color.soft
    draw.strokeStyle = color.line
    draw.fill()
    draw.stroke()
    draw.fillStyle = color.muted
    draw.font = '500 15px Rubik, sans-serif'
    draw.fillText('RISC-V processor', 26, 34)
    draw.font = '9px "Sometype Mono", monospace'
    draw.textAlign = 'center'
    for (let x = 0; x < columns; x++)
      for (let y = 0; y < rows; y++) {
        const kind = tileAt(x, y)
        if (!kind) continue
        draw.strokeStyle = color.line
        for (let i = 0; i < padsAt(x, y); i++) {
          const pad = padSpot(x, y, i)
          box(pad.x, pad.y, pad.size, pad.size, 1.5)
          draw.stroke()
        }
        if (kind === 'pins') continue
        box(left(x) + 2, top(y) + 2, tile - 4, tile - 4, 5)
        draw.fillStyle = kind === 'logic' || kind === 'RAM' ? color.surface : color.soft
        draw.fill()
        draw.stroke()
        if (kind !== kind.toUpperCase()) continue
        draw.fillStyle = color.muted
        draw.fillText(kind, ...middle(x, y))
      }

    const wire = (index: number, branch?: number) => {
      const { from, to, route } = wires[index]
      const [dx, dy] = lanes[index]
      const lane = (x: number, y: number): Point => {
        const [a, b] = middle(x, y)
        return [a + dx, b + dy]
      }
      const start = cells[from]
      const ends = branch === undefined ? to : [to[branch]]
      const steps = branch === undefined ? route : to[branch].route.map((step) => route[step])
      draw.beginPath()
      draw.moveTo(...center(from))
      if (steps.length) draw.lineTo(...lane(start.x, start.y))
      for (const [a, b, c, d] of steps) {
        draw.moveTo(...lane(a, b))
        draw.lineTo(...lane(c, d))
      }
      for (const end of ends) {
        const { x, y } = cells[end.cell]
        draw.moveTo(...(steps.length ? lane(x, y) : center(from)))
        draw.lineTo(...center(end.cell))
      }
      draw.stroke()
    }
    draw.lineWidth = 0.8
    const near = new Set<number>()
    const focus: number[] = []
    if (shown !== undefined) {
      near.add(shown)
      wires.forEach(({ from, to }, i) => {
        if (from !== shown && !to.some((end) => end.cell === shown)) return
        focus.push(i)
        near.add(from)
        if (from === shown) for (const end of to) near.add(end.cell)
      })
    }
    const high = (i: number) => values?.now[i] === '1'
    wires.forEach(({ from }, i) => {
      const on = high(from)
      draw.strokeStyle = on ? color.green : color.muted
      draw.lineWidth = on ? 1.6 : 0.8
      draw.globalAlpha = shown !== undefined ? 0.07 : on ? 0.9 : mode === 'run' ? 0.08 : 0.16
      wire(i)
    })
    draw.globalAlpha = 1
    if (mode === 'time' && shown === undefined) {
      draw.strokeStyle = slow.least < 0 ? color.danger : color.warn
      draw.lineWidth = 2
      for (const { wire: index, branch } of slow.branches) wire(index, branch)
    }

    cells.forEach((own, i) => {
      const { x, y, size } = spots[i]
      const dim = shown !== undefined && !near.has(i)
      let fill = of[i] < 0 ? color.other : color.parts[of[i]]
      let alpha = own.register || own.kind !== 'logic' ? 1 : 0.55
      if (mode === 'time') {
        // Less time to spare is stronger.
        const share = own.slack === null ? 1 : Math.max(0, Math.min(1, own.slack / period))
        const level = own.slack === null ? '' : spare.level(own.slack)
        fill = level === 'bad' ? color.danger : level ? color.warn : color.green
        if (own.slack === null) fill = color.strong
        alpha = own.slack === null ? 0.7 : 0.16 + 0.84 * (1 - share)
      } else if (mode === 'run') {
        const value = values?.now[i]
        fill = value === '1' ? color.green : color.muted
        alpha = value === undefined ? 0.4 : value === '1' ? 1 : 0.55
      }
      draw.globalAlpha = dim ? alpha * 0.25 : alpha
      const round = own.kind === 'memory' ? 5 : 2
      if (mode === 'run' && values?.now[i] === undefined) {
        // Not in the waves.
        draw.strokeStyle = color.muted
        draw.lineWidth = 0.8
        box(x + 0.5, y + 0.5, size - 1, size - 1, round)
        draw.stroke()
      } else {
        draw.fillStyle = fill
        box(x, y, size, size, round)
        draw.fill()
      }
      if (values && !playing && values.now[i] !== values.before[i]) {
        draw.strokeStyle = color.warn
        draw.lineWidth = 1.6
        box(x - 1.5, y - 1.5, size + 3, size + 3, 3)
        draw.stroke()
      }
    })
    draw.globalAlpha = 1
    draw.lineWidth = 1.6
    for (const index of focus) {
      draw.strokeStyle = wires[index].from === shown ? color.green : color.warn
      const { from, to } = wires[index]
      if (from === shown) wire(index)
      else to.forEach((end, branch) => end.cell === shown && wire(index, branch))
    }
    if (shown !== undefined) {
      const { x, y, size } = spots[shown]
      draw.strokeStyle = color.ink
      draw.lineWidth = 1.8
      box(x - 2, y - 2, size + 4, size + 4, 4)
      draw.stroke()
    }
    draw.font = '9px "Sometype Mono", monospace'
    draw.fillStyle = color.ink
    if (view.scale > 0.5)
      cells.forEach(({ kind, signal, x, y }, i) => {
        if (kind !== 'pin' || !signal?.includes(' ')) return
        const side = x === 0 || x === columns - 1
        const before = side ? x > 0 : y === 0
        const half = spots[i].size / 2
        draw.save()
        draw.translate(spots[i].x + half, spots[i].y + half)
        if (!side) draw.rotate(Math.PI / 2)
        draw.textAlign = before ? 'right' : 'left'
        draw.textBaseline = 'middle'
        draw.fillText(signal.split(' ')[0], before ? -half - 3 : half + 3, 0)
        draw.restore()
      })
  }, [view, room, theme, mode, chip, shown, values, playing, slow])

  function hit(e: { clientX: number; clientY: number }) {
    if (!view) return
    const area = canvas.current!.getBoundingClientRect()
    const x = (e.clientX - area.left - view.x) / view.scale - margin
    const y = (e.clientY - area.top - view.y) / view.scale - margin
    const at = spots.findIndex(
      (s) => x >= s.x - 1 && x <= s.x + s.size + 1 && y >= s.y - 1 && y <= s.y + s.size + 1,
    )
    return at < 0 ? undefined : at
  }
  function choose(index?: number) {
    setSelected(index)
    const own = index === undefined ? undefined : signals?.[index]
    if (own) moment.set({ signal: own.signal.path })
  }
  /** Move between the cells with a signal, in the order of the circuit. */
  function key(e: React.KeyboardEvent) {
    const by = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key]
    if (e.key === 'Escape') choose()
    else if (e.key === 'Enter' && cell?.at) go({ ...cell.at, length: 0 })
    else if (by) {
      const named = cells.flatMap((c, i) => (c.signal ? i : []))
      const at = named.indexOf(selected ?? -1)
      if (named.length) choose(named[(at + by + named.length) % named.length])
    } else return
    e.preventDefault()
  }
  const kind = (own: ChipCell) =>
    own.kind === 'logic'
      ? own.register
        ? 'Register'
        : 'Logic'
      : { pin: 'Pin', memory: 'Memory', processor: 'Processor', clock: 'Clock' }[own.kind]
  const modes: [Mode, string][] = [
    ['parts', 'Parts'],
    ['time', 'Time'],
    ['run', 'Running'],
  ]
  return (
    <div className="schematic chip">
      <nav aria-label="Chip">
        {tabs}
        <div className="chip-modes" role="group" aria-label="Color by">
          {modes.map(([id, label]) => (
            <button key={id} aria-pressed={mode === id} onClick={() => setMode(id)}>
              {label}
            </button>
          ))}
        </div>
        <span className="grow" />
        <button
          className="chip-code"
          aria-pressed={inCode}
          title="Show the time to spare after each line of Verilog"
          onClick={() => {
            setInCode(!inCode)
            spare.set({ all: !inCode })
          }}
        >
          <Timer size={15} /> In the code
        </button>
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
      <canvas
        ref={canvas}
        tabIndex={0}
        role="img"
        aria-label={`The circuit on the FPGA, ${cells.length} used places`}
        {...handlers}
        onPointerMove={(e) => {
          handlers.onPointerMove(e)
          const at = drag.current ? undefined : hit(e)
          if (at !== hovered) setHovered(at)
        }}
        onPointerLeave={() => setHovered(undefined)}
        onPointerUp={(e) => {
          if (drag.current && !drag.current.moved) choose(hit(e))
          drag.current = undefined
        }}
        onDoubleClick={(e) => {
          const at = cells[hit(e) ?? -1]?.at
          if (at) go({ ...at, length: 0 })
        }}
        onKeyDown={key}
      />
      <div className="chip-legend">
        {mode === 'parts' && (
          <>
            {parts.map(({ name, cells }, i) => (
              <span key={name}>
                <i style={{ background: `var(--part-${i + 1})` }} />
                {name} <small>{cells}</small>
              </span>
            ))}
            {others > 0 && (
              <span>
                <i style={{ background: 'var(--part-other)' }} />
                Others <small>{others}</small>
              </span>
            )}
          </>
        )}
        {mode === 'time' && Number.isFinite(slow.least) && (
          <>
            <span>
              <i className="chip-scale" />
              All of the clock to none of it
            </span>
            <span>
              <i style={{ background: slow.least < 0 ? 'var(--danger)' : 'var(--warn)' }} />
              Slowest path
            </span>
          </>
        )}
        {mode === 'run' && values && (
          <>
            <span>
              <i style={{ background: 'var(--green)' }} />1
            </span>
            <span>
              <i style={{ background: 'var(--muted)', opacity: 0.55 }} />0
            </span>
            <span>
              <i className="chip-unseen" />
              Not in the waves
            </span>
            {!playing && (
              <span>
                <i className="chip-changed" />
                Changed
              </span>
            )}
          </>
        )}
      </div>
      <div className="schematic-part" role="status">
        {cell ? (
          <>
            <span className="truncate">
              <strong>{cell.signal ?? (cell.helps ? 'For ' + cell.helps : kind(cell))}</strong>
              {(cell.signal || cell.helps) && kind(cell)}
              {values && values.now[shown!] !== undefined && (
                <>
                  {' '}
                  <code>{values.now[shown!]}</code>
                </>
              )}
            </span>
            {cell.slack !== null && (
              <span className={'chip-' + spare.level(cell.slack)}>{spareText(cell.slack)}</span>
            )}
            {cell.at && (
              <button onClick={() => go({ ...cell.at!, length: 0 })}>
                {cell.at.path}:{cell.at.line}
              </button>
            )}
          </>
        ) : (
          <span>Select a place to see its signal and its wires.</span>
        )}
        {mode === 'run' && !run && (
          <button className="ml-auto" onClick={simulate}>
            <Play size={12} fill="currentColor" /> Simulate to see it run
          </button>
        )}
      </div>
    </div>
  )
}
