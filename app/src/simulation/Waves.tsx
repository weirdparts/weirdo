import { useEffect, useMemo, useRef, useState } from 'react'
import {
  ChevronDown,
  ChevronRight,
  ChevronsLeft,
  ChevronsRight,
  Download,
  Maximize2,
  ZoomIn,
  ZoomOut,
} from 'lucide-react'
import { useColorMode } from '../ColorMode'
import { useMoment, type Moment } from '../moment/store'
import { colors, drawSignal, prepare } from './draw'
import {
  bits,
  changeAt,
  format,
  formatTime,
  radixes,
  type Radix,
  type Scope,
  type Signal,
  type Waves,
} from './vcd'

const height = 26
const ruler = 26
type Row = { depth: number; scope?: Scope; signal?: Signal }
type Saved = { radix: Record<string, Radix>; closed: string[] }

/** The next power of ten, or two or five times one, for ruler labels. */
function tick(min: number) {
  const power = 10 ** Math.floor(Math.log10(min))
  return [1, 2, 5, 10].map((n) => n * power).find((n) => n >= min)!
}

export default function WaveView({
  moment,
  waves,
  bench,
  trigger,
  stale,
  save,
}: {
  /** Holds the cursor and the selected signal, which the code and schematic share. */
  moment: Moment
  waves: Waves
  bench: string
  /** The time to put a marker at. */
  trigger?: number
  /** Why the waves are out of date. */
  stale?: string
  save: () => void
}) {
  const key = 'weirdo:waves:' + bench
  const [saved] = useState<Saved>(() => {
    try {
      return { radix: {}, closed: [], ...JSON.parse(localStorage.getItem(key) ?? '{}') }
    } catch {
      return { radix: {}, closed: [] }
    }
  })
  const [closed, setClosed] = useState(saved.closed)
  const { time: cursor, signal: selected, radix } = useMoment(moment)
  const setCursor = (time: number) => moment.set({ time, playing: false })
  const setSelected = (signal: string) => moment.set({ signal })
  useEffect(() => moment.set({ radix: saved.radix }), [])
  useEffect(() => {
    localStorage.setItem(key, JSON.stringify({ radix, closed }))
  }, [key, radix, closed])
  const [filter, setFilter] = useState('')
  const [marker, setMarker] = useState(trigger)
  // The visible time range, or everything when it is not set.
  const [range, setRange] = useState<[number, number]>()
  const [size, setSize] = useState({ width: 0, height: 0 })
  const [scrolled, setScroll] = useState(0)
  useColorMode() // Draws again in the new colors.
  const pane = useRef<HTMLDivElement>(null)
  const canvas = useRef<HTMLCanvasElement>(null)

  const end = Math.max(waves.end, 1)
  const [from, to] = range ?? [0, end]
  const scale = size.width / (to - from)

  const rows = useMemo(() => {
    const out: Row[] = []
    const match = filter.trim().toLowerCase()
    const add = (scope: Scope, depth: number) => {
      const at = out.length
      out.push({ depth, scope })
      if (match || !closed.includes(scope.path)) {
        for (const signal of scope.signals)
          if (!match || signal.path.toLowerCase().includes(match))
            out.push({ depth: depth + 1, signal })
        for (const child of scope.scopes) add(child, depth + 1)
      }
      if (match && out.length === at + 1) out.pop()
    }
    // The recorder that a run adds has nothing to show.
    for (const scope of waves.scopes) if (scope.signals.length || scope.scopes.length) add(scope, 0)
    return out
  }, [waves, filter, closed])
  // The list can get shorter than where it was scrolled to.
  const scroll = Math.min(scrolled, Math.max(0, rows.length * height - size.height + ruler))
  const first = Math.floor(scroll / height)
  const shown = rows.slice(first, first + Math.ceil(size.height / height) + 1)
  const current = rows.find((row) => row.signal && row.signal.path === selected)?.signal

  const radixOf = (signal: Signal) => radix[signal.path] ?? 'Hex'
  const show = (signal: Signal, change: number) =>
    format(bits(waves, signal, change), signal.kind, radixOf(signal))

  useEffect(() => {
    const watch = new ResizeObserver(() => {
      const { clientWidth, clientHeight } = canvas.current!
      setSize({ width: clientWidth, height: clientHeight })
    })
    watch.observe(canvas.current!)
    return () => watch.disconnect()
  }, [])
  // A new run keeps the view when it still fits.
  useEffect(() => {
    setMarker((time) => trigger ?? (time !== undefined && time > end ? undefined : time))
    setRange((old) => (old && old[1] <= end ? old : undefined))
  }, [waves])

  // Turn the page when the cursor plays or steps out of view.
  useEffect(() => {
    if (cursor < from || cursor > to) look(cursor - (to - from) / 10, to - from)
  }, [cursor])

  function look(start: number, span: number) {
    span = Math.max(10, span)
    if (span >= end) return setRange(undefined)
    start = Math.max(0, Math.min(start, end - span))
    setRange([start, start + span])
  }
  function zoom(
    factor: number,
    around = cursor >= from && cursor <= to ? cursor : (from + to) / 2,
  ) {
    const span = (to - from) * factor
    look(around - (around - from) * factor, span)
  }
  function moveTo(time: number) {
    setCursor(time)
  }
  function edge(direction: 1 | -1) {
    if (!current) return
    const at = changeAt(current, cursor)
    if (direction > 0) {
      if (at + 1 < current.times.length) moveTo(current.times[at + 1])
    } else {
      const before = current.times[at] === cursor ? at - 1 : at
      if (before >= 0) moveTo(current.times[before])
    }
  }
  function select(direction: 1 | -1) {
    const signals = rows.flatMap((row, index) => (row.signal ? [{ ...row, index }] : []))
    if (!signals.length) return
    const at = signals.findIndex((row) => row.signal!.path === selected)
    const next = signals[Math.max(0, Math.min(signals.length - 1, at + direction))]
    setSelected(next.signal!.path)
    const top = next.index * height
    const view = pane.current!
    if (top < view.scrollTop) view.scrollTop = top
    else if (top + height > view.scrollTop + size.height - ruler)
      view.scrollTop = top + height - size.height + ruler
  }
  const timeAt = (e: { clientX: number }) => {
    const x = e.clientX - canvas.current!.getBoundingClientRect().left
    return Math.round(Math.max(0, Math.min(end, from + x / scale)))
  }

  // React listens to wheel events passively, which cannot stop the page's own zoom.
  const wheel = useRef<(e: WheelEvent) => void>(() => {})
  wheel.current = (e) => {
    if (e.ctrlKey || e.metaKey) {
      e.preventDefault()
      zoom(Math.exp(Math.max(-50, Math.min(50, e.deltaY)) / 100), timeAt(e))
    } else {
      const x = e.shiftKey && !e.deltaX ? e.deltaY : e.deltaX
      e.preventDefault()
      if (Math.abs(x) >= Math.abs(e.deltaY)) look(from + x / scale, to - from)
      else pane.current!.scrollTop += e.deltaY
    }
  }
  useEffect(() => {
    const node = canvas.current!
    const listen = (e: WheelEvent) => wheel.current(e)
    node.addEventListener('wheel', listen, { passive: false })
    return () => node.removeEventListener('wheel', listen)
  }, [])

  useEffect(() => {
    const draw = prepare(canvas.current!, size.width, size.height)
    if (!draw) return
    const color = colors()
    const { line, muted, warn, danger, selection } = color
    const x = (time: number) => (time - from) * scale

    const step = tick(90 / scale)
    for (let time = Math.ceil(from / step) * step; time <= to; time += step) {
      draw.fillStyle = line
      draw.fillRect(Math.round(x(time)), 0, 1, size.height)
      draw.fillStyle = muted
      draw.fillText(formatTime(time, waves.unit, step), x(time) + 4, ruler / 2)
    }
    draw.fillStyle = line
    draw.fillRect(0, ruler - 1, size.width, 1)

    draw.save()
    draw.beginPath()
    draw.rect(0, ruler, size.width, size.height - ruler)
    draw.clip()
    shown.forEach((row, i) => {
      const signal = row.signal
      if (!signal) return
      const top = ruler + (first + i) * height - scroll + 5
      const bottom = top + height - 10
      if (signal.path === selected) {
        draw.fillStyle = selection
        draw.globalAlpha = 0.45
        draw.fillRect(0, top - 5, size.width, height)
        draw.globalAlpha = 1
      }
      drawSignal(draw, waves, signal, {
        from,
        scale,
        width: size.width,
        top,
        bottom,
        radix: radixOf(signal),
        color,
      })
    })
    draw.restore()

    for (const [time, paint] of [
      [marker, warn],
      [cursor, danger],
    ] as const) {
      if (time === undefined || time < from || time > to) continue
      const at = Math.min(Math.round(x(time)), size.width - 1)
      draw.fillStyle = paint
      draw.fillRect(at, 0, 1, size.height)
      const label = formatTime(time, waves.unit)
      const width = draw.measureText(label).width + 8
      const left = Math.min(at, size.width - width)
      draw.fillRect(left, 3, width, ruler - 7)
      draw.fillStyle = color.surface
      draw.fillText(label, left + 4, ruler / 2)
    }
  })

  const span = marker === undefined ? 0 : Math.abs(cursor - marker)
  return (
    <div
      className="waves"
      onKeyDown={(e) => {
        if (e.ctrlKey || e.metaKey || e.altKey) return
        if (e.target instanceof HTMLInputElement || e.target instanceof HTMLSelectElement) return
        if (e.key === 'ArrowRight') edge(1)
        else if (e.key === 'ArrowLeft') edge(-1)
        else if (e.key === 'ArrowDown') select(1)
        else if (e.key === 'ArrowUp') select(-1)
        else if (e.key === '+' || e.key === '=') zoom(0.5)
        else if (e.key === '-') zoom(2)
        else if (e.key === '0') setRange(undefined)
        else return
        e.preventDefault()
      }}
    >
      <div className="waves-tools">
        <input
          type="search"
          aria-label="Filter signals"
          placeholder="Filter signals"
          value={filter}
          onChange={(e) => setFilter(e.target.value)}
        />
        <button title="Zoom in (+)" onClick={() => zoom(0.5)}>
          <ZoomIn size={15} />
        </button>
        <button title="Zoom out (-)" disabled={!range} onClick={() => zoom(2)}>
          <ZoomOut size={15} />
        </button>
        <button title="Show everything (0)" disabled={!range} onClick={() => setRange(undefined)}>
          <Maximize2 size={14} />
        </button>
        <button title="Previous change (←)" disabled={!current} onClick={() => edge(-1)}>
          <ChevronsLeft size={16} />
        </button>
        <button title="Next change (→)" disabled={!current} onClick={() => edge(1)}>
          <ChevronsRight size={16} />
        </button>
        <select
          aria-label="Number format"
          disabled={!current || current.width < 2 || current.kind === 'real'}
          value={current ? radixOf(current) : 'Hex'}
          onChange={(e) =>
            moment.set({ radix: { ...radix, [current!.path]: e.target.value as Radix } })
          }
        >
          {radixes.map((name) => (
            <option key={name}>{name}</option>
          ))}
        </select>
        <span role="status">
          {formatTime(cursor, waves.unit)}
          {span > 0 &&
            ` · Δ ${formatTime(span, waves.unit)} · ${(1e9 / (span * waves.unit)).toLocaleString('en-US', { maximumSignificantDigits: 4 })} MHz`}
        </span>
        {stale && <span className="stale">{stale}</span>}
        <button className="ml-auto" title="Download the waves as VCD" onClick={save}>
          <Download size={15} />
        </button>
      </div>
      <div className="waves-body">
        <div
          ref={pane}
          className="waves-names"
          role="listbox"
          aria-label="Signals"
          tabIndex={0}
          onScroll={(e) => setScroll(e.currentTarget.scrollTop)}
        >
          <div style={{ height: rows.length * height, paddingTop: first * height }}>
            {shown.map(({ depth, scope, signal }) =>
              scope ? (
                <button
                  key={scope.path}
                  className="scope"
                  aria-expanded={!!filter || !closed.includes(scope.path)}
                  style={{ paddingLeft: 6 + depth * 12 }}
                  onClick={() =>
                    setClosed(
                      closed.includes(scope.path)
                        ? closed.filter((path) => path !== scope.path)
                        : [...closed, scope.path],
                    )
                  }
                >
                  {!filter && closed.includes(scope.path) ? (
                    <ChevronRight size={13} />
                  ) : (
                    <ChevronDown size={13} />
                  )}
                  {scope.name}
                </button>
              ) : (
                <div
                  key={signal!.path}
                  role="option"
                  aria-selected={signal!.path === selected}
                  title={signal!.path}
                  style={{ paddingLeft: 10 + depth * 12 }}
                  onClick={() => setSelected(signal!.path)}
                >
                  <span className="truncate">{signal!.name}</span>
                  <code className="truncate">{show(signal!, changeAt(signal!, cursor))}</code>
                </div>
              ),
            )}
          </div>
        </div>
        <canvas
          ref={canvas}
          aria-label="Waves"
          onPointerDown={(e) => {
            if (e.button) return
            e.currentTarget.setPointerCapture(e.pointerId)
            pane.current?.focus({ preventScroll: true })
            const y = e.clientY - e.currentTarget.getBoundingClientRect().top - ruler
            const row = y < 0 ? undefined : rows[Math.floor((y + scroll) / height)]
            if (row?.signal) setSelected(row.signal.path)
            if (e.shiftKey) setMarker(timeAt(e))
            else setCursor(timeAt(e))
          }}
          onPointerMove={(e) => {
            if (!e.currentTarget.hasPointerCapture(e.pointerId)) return
            if (e.shiftKey) setMarker(timeAt(e))
            else setCursor(timeAt(e))
          }}
        />
      </div>
    </div>
  )
}
