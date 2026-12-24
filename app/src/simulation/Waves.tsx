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
  waves,
  bench,
  trigger,
  stale,
  save,
}: {
  waves: Waves
  bench: string
  /** The time to start at, with a marker. */
  trigger?: number
  /** Why the waves are out of date. */
  stale?: string
  save: () => void
}) {
  const key = 'weirdo:waves:' + bench
  const [{ radix, closed }, setSaved] = useState<Saved>(() => {
    try {
      return { radix: {}, closed: [], ...JSON.parse(localStorage.getItem(key) ?? '{}') }
    } catch {
      return { radix: {}, closed: [] }
    }
  })
  useEffect(() => {
    localStorage.setItem(key, JSON.stringify({ radix, closed }))
  }, [key, radix, closed])
  const [filter, setFilter] = useState('')
  const [selected, setSelected] = useState(waves.scopes[0]?.signals[0]?.path)
  const [cursor, setCursor] = useState(trigger ?? 0)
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
    setCursor((time) => trigger ?? Math.min(time, end))
    setMarker((time) => trigger ?? (time !== undefined && time > end ? undefined : time))
    setRange((old) => (old && old[1] <= end ? old : undefined))
  }, [waves])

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
    const span = to - from
    if (time < from || time > to) look(time - span / 2, span)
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
    const node = canvas.current!
    const ratio = devicePixelRatio
    node.width = size.width * ratio
    node.height = size.height * ratio
    const draw = node.getContext('2d')
    if (!draw || !size.width) return
    draw.scale(ratio, ratio)
    const style = getComputedStyle(document.body)
    const color = (name: string) => style.getPropertyValue('--' + name).trim()
    const [ink, line, muted, green, danger, warn, selection] = [
      'ink',
      'line',
      'muted',
      'green',
      'danger',
      'warn',
      'selection',
    ].map(color)
    draw.font = '11px "Sometype Mono", monospace'
    draw.textBaseline = 'middle'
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
      const middle = (top + bottom) / 2
      if (signal.path === selected) {
        draw.fillStyle = selection
        draw.globalAlpha = 0.45
        draw.fillRect(0, top - 5, size.width, height)
        draw.globalAlpha = 1
      }
      const wide = signal.width > 1 || signal.kind === 'real'
      let change = changeAt(signal, from)
      let level: number | undefined
      let left = 0
      while (left < size.width) {
        const next = signal.times[change + 1]
        const right = next === undefined ? x(end) : x(next)
        if (right - left < 2 && next !== undefined) {
          // Too many changes to tell apart. Skip to the first one after this pixel.
          const after = changeAt(signal, from + (left + 2) / scale)
          draw.fillStyle = green
          draw.globalAlpha = 0.55
          draw.fillRect(left, top, 2, bottom - top)
          draw.globalAlpha = 1
          change = Math.max(after, change + 1)
          left += 2
          level = undefined
          continue
        }
        const value = bits(waves, signal, change)
        const unknown = signal.kind !== 'real' && value.includes('x')
        const open = !unknown && signal.kind !== 'real' && value.includes('z')
        draw.strokeStyle = draw.fillStyle = unknown ? danger : open ? warn : green
        draw.lineWidth = 1.25
        draw.beginPath()
        if (!wide) {
          const y = unknown || open ? middle : value === '1' ? top : bottom
          if (level !== undefined && level !== y) {
            draw.moveTo(left, level)
            draw.lineTo(left, y)
          } else draw.moveTo(left, y)
          draw.lineTo(right, y)
          draw.stroke()
          if (unknown || value === '1') {
            draw.globalAlpha = 0.13
            draw.fillRect(left, top, right - left, bottom - top)
            draw.globalAlpha = 1
          }
          level = y
        } else {
          const slope = Math.min(3, (right - left) / 2)
          draw.moveTo(left, middle)
          draw.lineTo(left + slope, top)
          draw.lineTo(right - slope, top)
          draw.lineTo(right, middle)
          draw.lineTo(right - slope, bottom)
          draw.lineTo(left + slope, bottom)
          draw.closePath()
          draw.stroke()
          if (unknown) {
            draw.globalAlpha = 0.13
            draw.fill()
            draw.globalAlpha = 1
          }
          const room = Math.min(right, size.width) - left - 10
          if (room > 7) {
            const label = format(value, signal.kind, radixOf(signal))
            const fits = Math.floor(room / 6.7)
            draw.fillStyle = unknown ? danger : ink
            if (fits > 0)
              draw.fillText(
                label.length > fits ? label.slice(0, fits - 1) + '…' : label,
                left + 6,
                middle + 0.5,
              )
          }
        }
        if (next === undefined) break
        left = right
        change++
      }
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
      draw.fillStyle = color('surface')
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
            setSaved({ closed, radix: { ...radix, [current!.path]: e.target.value as Radix } })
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
                    setSaved({
                      radix,
                      closed: closed.includes(scope.path)
                        ? closed.filter((path) => path !== scope.path)
                        : [...closed, scope.path],
                    })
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
