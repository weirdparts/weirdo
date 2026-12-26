import { useEffect, useMemo, useRef, useState } from 'react'
import {
  ChevronDown,
  ChevronRight,
  ChevronsLeft,
  ChevronsRight,
  Download,
  GitCompareArrows,
  Maximize2,
  ScanText,
  ZoomIn,
  ZoomOut,
} from 'lucide-react'
import { useColorMode } from '../ColorMode'
import { radixOf, useMoment, valueOf, type Moment } from '../moment/store'
import {
  decode,
  itemAt,
  itemText,
  kinds,
  linesOf,
  suggest,
  type Decoder,
  type Settings,
  type Lane,
} from './decode'
import { DecodePanel } from './DecodePanel'
import { colors, drawItems, drawSignal, prepare } from './draw'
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
/** What one decoder read on one of its signals. `id` is in place of a signal's path. */
type Read = { id: string; decoder: Decoder; index: number; lane: Lane }
type Row = { depth: number; scope?: Scope; signal?: Signal; read?: Read }
type Saved = {
  radix: Record<string, Radix>
  closed: string[]
  decoders: Decoder[]
  /** The program's own decoders that someone removed or changed. */
  hidden: string[]
}

/** What a comparison says about the waves. */
export type Verdict = {
  outcome: string
  text: string
  signals: { name: string }[]
  /** Inputs that a capture doesn't have. */
  unknown?: string[]
}

const nothing: Saved = { radix: {}, closed: [], decoders: [], hidden: [] }
const none: Settings[] = []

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
  check,
  wires = none,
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
  /** Compare a capture with a simulation, or a simulation with the built circuit. */
  check?: {
    label: string
    title: string
    compare: () => void
    cancel: () => void
    progress?: string
    result?: Verdict
    /** Open the moment where they differ. */
    show: () => void
    error?: string
  }
  /** What the simulation says about its signals. */
  wires?: Settings[]
  save: () => void
}) {
  const key = 'weirdo:waves:' + bench
  const [saved] = useState<Saved>(() => {
    try {
      return { ...nothing, ...JSON.parse(localStorage.getItem(key) ?? '{}') }
    } catch {
      return nothing
    }
  })
  const [closed, setClosed] = useState(saved.closed)
  const { time: cursor, signal: selected, radix, names, base } = useMoment(moment)
  const setCursor = (time: number) => moment.set({ time, playing: false })
  const [added, setDecoders] = useState(saved.decoders)
  const [hidden, setHidden] = useState(saved.hidden)
  const wireKey = (wire: Settings) => wire.kind + ' ' + ('data' in wire ? wire.data : wire.clock)
  const decoders = useMemo(() => {
    const own = wires.map((wire, n): Decoder => ({ ...wire, id: -1 - n }))
    return [...own.filter((wire) => !hidden.includes(wireKey(wire))), ...added]
  }, [wires, hidden, added])
  const [reading, setReading] = useState<string>()
  const setSelected = (signal: string) => {
    setReading(undefined)
    moment.set({ signal })
  }
  useEffect(() => moment.set({ radix: saved.radix }), [])
  useEffect(() => {
    localStorage.setItem(key, JSON.stringify({ radix, closed, decoders: added, hidden }))
  }, [key, radix, closed, added, hidden])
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

  const lines = useMemo(() => linesOf(waves.scopes), [waves])
  const reads = useMemo(() => {
    const signals = new Map(lines.map((signal) => [signal.path, signal]))
    return decoders.map((decoder) => ({ decoder, decoded: decode(waves, signals, decoder) }))
  }, [waves, lines, decoders])

  const rows = useMemo(() => {
    const out: Row[] = []
    const match = filter.trim().toLowerCase()
    for (const { decoder, decoded } of reads)
      decoded.lanes.forEach((lane, index) => {
        if (match && !(lane.name + ' ' + kinds[decoder.kind]).toLowerCase().includes(match)) return
        out.push({ depth: 0, read: { id: `${decoder.id}/${index}`, decoder, index, lane } })
      })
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
  }, [waves, filter, closed, reads])
  // The list can get shorter than where it was scrolled to.
  const scroll = Math.min(scrolled, Math.max(0, rows.length * height - size.height + ruler))
  const first = Math.floor(scroll / height)
  const shown = rows.slice(first, first + Math.ceil(size.height / height) + 1)
  const read = rows.find((row) => row.read && row.read.id === reading)?.read
  const current = read ? undefined : rows.find((row) => row.signal?.path === selected)?.signal

  const readRadix = ({ id, decoder }: Read) =>
    radix[id] ?? (decoder.kind === 'uart' ? 'ASCII' : 'Hex')
  const nextId = () => Math.max(0, ...added.map((decoder) => decoder.id)) + 1
  function addDecoder() {
    const id = nextId()
    setDecoders([...added, { id, ...suggest(waves, lines, selected, decoders) }])
    setReading(id + '/0')
    pane.current!.scrollTop = 0
  }
  function changeDecoder(id: number, next: Partial<Decoder>) {
    const own = id < 0 && decoders.find((decoder) => decoder.id === id)
    if (own) {
      const id = nextId()
      setHidden([...hidden, wireKey(own)])
      setDecoders([...added, { ...own, ...next, id } as Decoder])
      return setReading(id + '/0')
    }
    setDecoders(added.map((d) => (d.id === id ? ({ ...d, ...next } as Decoder) : d)))
  }
  const readAt = (own: Read) => {
    const item = own.lane.items[itemAt(own.lane.items, cursor)]
    return item && item.to > cursor ? itemText(item, readRadix(own)) : ''
  }
  const show = (signal: Signal, change: number) =>
    valueOf({ radix, names, base }, signal, bits(waves, signal, change))

  useEffect(() => {
    // The canvas can close before this stops watching it.
    const own = canvas.current!
    const watch = new ResizeObserver(() => {
      const { clientWidth, clientHeight } = own
      setSize({ width: clientWidth, height: clientHeight })
    })
    watch.observe(own)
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
    if (read) {
      const { items } = read.lane
      const at = itemAt(items, cursor)
      const before = items[at]?.from === cursor ? at - 1 : at
      const next = items[direction > 0 ? at + 1 : before]
      if (next) moveTo(next.from)
      return
    }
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
    const signals = rows.flatMap((row, index) => (row.scope ? [] : [{ ...row, index }]))
    if (!signals.length) return
    const at = signals.findIndex((row) =>
      read ? row.read?.id === read.id : row.signal?.path === selected,
    )
    const next = signals[Math.max(0, Math.min(signals.length - 1, at + direction))]
    if (next.read) setReading(next.read.id)
    else setSelected(next.signal!.path)
    reach(next.index)
  }
  function reach(row: number) {
    const top = row * height
    const view = pane.current!
    if (top < view.scrollTop) view.scrollTop = top
    else if (top + height > view.scrollTop + size.height - ruler)
      view.scrollTop = top + height - size.height + ruler
  }
  // The code, the schematic and a comparison also select signals.
  useEffect(() => {
    const row = rows.findIndex((row) => row.signal?.path === selected)
    if (size.height && row >= 0) reach(row)
  }, [selected, !size.height])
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
      if (row.scope) return
      const top = ruler + (first + i) * height - scroll + 5
      const bottom = top + height - 10
      if (row.read ? row.read.id === read?.id : signal === current) {
        draw.fillStyle = selection
        draw.globalAlpha = 0.45
        draw.fillRect(0, top - 5, size.width, height)
        draw.globalAlpha = 1
      }
      const area = { from, scale, width: size.width, top, bottom, color }
      if (row.read) drawItems(draw, row.read.lane.items, { ...area, radix: readRadix(row.read) })
      else
        drawSignal(draw, waves, signal!, {
          ...area,
          text: (value) => valueOf({ radix, names, base }, signal!, value),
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
        <button title="Previous change (←)" disabled={!current && !read} onClick={() => edge(-1)}>
          <ChevronsLeft size={16} />
        </button>
        <button title="Next change (→)" disabled={!current && !read} onClick={() => edge(1)}>
          <ChevronsRight size={16} />
        </button>
        <select
          aria-label="Number format"
          disabled={!read && (!current || current.width < 2 || current.kind === 'real')}
          value={
            read ? readRadix(read) : current ? radixOf({ radix, names, base }, current.path) : 'Hex'
          }
          onChange={(e) => {
            const id = read?.id ?? current!.path
            moment.set({ radix: { ...radix, [id]: e.target.value as Radix } })
          }}
        >
          {[...(current && names?.has(current.path) ? ['Name'] : []), ...radixes].map((name) => (
            <option key={name}>{name}</option>
          ))}
        </select>
        <button
          className="waves-decode"
          disabled={!lines.length}
          title="Read UART, SPI, I2C, 1-Wire, LEDs or a remote control in the waves"
          onClick={addDecoder}
        >
          <ScanText size={15} /> Decode
        </button>
        <span role="status">
          {formatTime(cursor, waves.unit)}
          {span > 0 &&
            ` · Δ ${formatTime(span, waves.unit)} · ${(1e9 / (span * waves.unit)).toLocaleString('en-US', { maximumSignificantDigits: 4 })} MHz`}
        </span>
        {stale && <span className="stale">{stale}</span>}
        {check && !check.result && !check.progress && !stale && (
          <button className="waves-decode" title={check.title} onClick={check.compare}>
            <GitCompareArrows size={15} /> {check.label}
          </button>
        )}
        <button className="ml-auto" title="Download the waves as VCD" onClick={save}>
          <Download size={15} />
        </button>
      </div>
      {check && (check.progress || check.result || check.error) && (
        <div className="waves-check" role="status" aria-label="Comparison">
          {check.progress ? (
            <>
              <span>{check.progress}…</span>
              <button onClick={check.cancel}>Cancel</button>
            </>
          ) : check.result ? (
            <>
              {check.result.signals.length ? (
                <button
                  className={check.result.outcome}
                  title="Go to the difference"
                  onClick={check.show}
                >
                  {check.result.text}
                </button>
              ) : (
                <span className={check.result.outcome}>{check.result.text}</span>
              )}
              {!!check.result.unknown?.length && (
                <small title="Weirdo looked for values that fit. Capture them too for a stricter check.">
                  Not captured: {check.result.unknown.join(', ')}
                </small>
              )}
            </>
          ) : (
            <span className="bad">{check.error}</span>
          )}
        </div>
      )}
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
            {shown.map(({ depth, scope, signal, read: own }) =>
              own ? (
                <div
                  key={own.id}
                  role="option"
                  aria-selected={own === read}
                  title={`${kinds[own.decoder.kind]} on ${own.lane.name}`}
                  style={{ paddingLeft: 8 }}
                  onClick={() => setReading(own.id)}
                >
                  <ScanText size={13} />
                  <span className="truncate">{own.lane.name || 'No signal'}</span>
                  <small>{kinds[own.decoder.kind]}</small>
                  <code className="truncate">{readAt(own)}</code>
                </div>
              ) : scope ? (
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
                  aria-selected={signal === current}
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
          // The list keeps the focus for the keyboard.
          onMouseDown={(e) => e.preventDefault()}
          onPointerDown={(e) => {
            if (e.button) return
            e.currentTarget.setPointerCapture(e.pointerId)
            pane.current?.focus({ preventScroll: true })
            const y = e.clientY - e.currentTarget.getBoundingClientRect().top - ruler
            const row = y < 0 ? undefined : rows[Math.floor((y + scroll) / height)]
            if (row?.signal) setSelected(row.signal.path)
            else if (row?.read) setReading(row.read.id)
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
      {read && (
        <DecodePanel
          key={read.decoder.id}
          decoder={read.decoder}
          decoded={reads.find(({ decoder }) => decoder === read.decoder)!.decoded}
          lane={read.index}
          lines={lines}
          cursor={cursor}
          radix={readRadix(read)}
          change={(next) => changeDecoder(read.decoder.id, next)}
          swap={(kind) => {
            const others = decoders.filter((d) => d !== read.decoder)
            changeDecoder(read.decoder.id, suggest(waves, lines, selected, others, kind))
            setReading(read.decoder.id + '/0')
          }}
          remove={() => {
            const { decoder } = read
            if (decoder.id < 0) setHidden([...hidden, wireKey(decoder)])
            else setDecoders(added.filter((d) => d !== decoder))
            setReading(undefined)
          }}
          close={() => setReading(undefined)}
          go={moveTo}
        />
      )}
    </div>
  )
}
