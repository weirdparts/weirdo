import { useEffect, useMemo, useRef } from 'react'
import { Copy, Trash2, X } from 'lucide-react'
import { itemAt, itemText, kinds, valueText, type Decoded, type Decoder, type Kind } from './decode'
import type { Radix, Signal } from './vcd'

/** Bytes on each side of the cursor. More would only slow it down. */
const around = 150

function rateText(kind: Kind, rate: number) {
  if (kind !== 'uart') {
    const scale = rate >= 999500 ? 1e6 : 1e3
    const unit = scale === 1e6 ? ' MHz' : ' kHz'
    return (rate / scale).toLocaleString('en-US', { maximumSignificantDigits: 3 }) + unit
  }
  const usual = [9600, 19200, 38400, 57600, 115200, 230400, 460800, 921600]
  const near = usual.find((baud) => Math.abs(rate / baud - 1) < 0.025)
  return (near ?? Math.round(rate)).toLocaleString('en-US') + ' baud'
}

/** The settings of a decoder and what it read. */
export function DecodePanel({
  decoder,
  decoded,
  lane,
  lines,
  cursor,
  radix,
  change,
  swap,
  remove,
  close,
  go,
}: {
  decoder: Decoder
  decoded: Decoded
  lane: number
  /** The signals to choose from. */
  lines: Signal[]
  cursor: number
  radix: Radix
  change: (next: Partial<Decoder>) => void
  /** Decode another protocol. */
  swap: (kind: Kind) => void
  remove: () => void
  close: () => void
  go: (time: number) => void
}) {
  const items = decoded.lanes[lane]?.items ?? []
  const at = itemAt(items, cursor)
  const current = useRef<HTMLButtonElement>(null)
  useEffect(() => void current.current?.scrollIntoView({ block: 'nearest' }), [at, items])
  const start = Math.max(0, at - around)
  const shown = items.slice(start, Math.max(0, at) + around)
  const [count, bad] = useMemo(
    () => [
      items.filter((item) => item.value !== undefined).length,
      items.filter((item) => item.bad).length,
    ],
    [items],
  )

  // Without the testbench's name, which all of them start with.
  const top = lines[0]?.path.split('.')[0] + '.'
  const all = lines.every((line) => line.path.startsWith(top)) ? top.length : 0
  const signal = (label: string, key: string, optional = false) => {
    const path = (decoder as unknown as Record<string, string>)[key]
    return (
      <label>
        {label}
        <select value={path} title={path} onChange={(e) => change({ [key]: e.target.value })}>
          {(optional || !path) && <option value="">{optional ? 'None' : 'Choose…'}</option>}
          {path && !lines.some((line) => line.path === path) && <option>{path}</option>}
          {lines.map((line) => (
            <option key={line.path} value={line.path}>
              {line.path.slice(all)}
            </option>
          ))}
        </select>
      </label>
    )
  }
  const choice = (label: string, key: string, options: [string | number, string][]) => {
    const value = (decoder as unknown as Record<string, string | number>)[key]
    return (
      <label>
        {label}
        <select
          value={value}
          onChange={(e) =>
            change({ [key]: typeof value === 'number' ? +e.target.value : e.target.value })
          }
        >
          {options.map(([value, name]) => (
            <option key={value} value={value}>
              {name}
            </option>
          ))}
        </select>
      </label>
    )
  }
  const sizes = [5, 6, 7, 8, 9, 10, 12, 16, 24, 32]
  const bits = (most: number) =>
    choice(
      'Bits',
      'bits',
      sizes.filter((n) => n <= most).map((n) => [n, String(n)]),
    )
  const copy = () => {
    const values = items.flatMap(({ value, bits }) =>
      value === undefined
        ? []
        : radix === 'ASCII'
          ? String.fromCharCode(value)
          : valueText(value, bits, radix),
    )
    void navigator.clipboard.writeText(values.join(radix === 'ASCII' ? '' : ' '))
  }
  return (
    <section className="decode" aria-label="Decoded bus">
      <div className="decode-settings">
        <div className="chip-modes" role="group" aria-label="Protocol">
          {(Object.keys(kinds) as Kind[]).map((kind) => (
            <button
              key={kind}
              aria-pressed={decoder.kind === kind}
              onClick={() => decoder.kind !== kind && swap(kind)}
            >
              {kinds[kind]}
            </button>
          ))}
        </div>
        {decoder.kind === 'uart' && (
          <>
            {signal('Signal', 'data')}
            <label>
              Baud
              <input
                key={decoder.baud}
                inputMode="numeric"
                placeholder="Measure"
                defaultValue={decoder.baud || ''}
                onBlur={(e) => change({ baud: Math.max(0, parseInt(e.target.value) || 0) })}
                onKeyDown={(e) => e.key === 'Enter' && e.currentTarget.blur()}
              />
            </label>
            {bits(9)}
            {choice('Parity', 'parity', [
              ['none', 'None'],
              ['even', 'Even'],
              ['odd', 'Odd'],
            ])}
          </>
        )}
        {decoder.kind === 'spi' && (
          <>
            {signal('Clock', 'clock')}
            {signal('MOSI', 'mosi', true)}
            {signal('MISO', 'miso', true)}
            {signal('Select', 'select', true)}
            {choice(
              'Mode',
              'mode',
              [0, 1, 2, 3].map((n) => [n, String(n)]),
            )}
            {bits(32)}
            {choice('First', 'order', [
              ['msb', 'Highest bit'],
              ['lsb', 'Lowest bit'],
            ])}
          </>
        )}
        {'data' in decoder && decoder.kind !== 'uart' && decoder.kind !== 'i2c' && (
          <>{signal('Signal', 'data')}</>
        )}
        {decoder.kind === 'i2c' && (
          <>
            {signal('Clock', 'clock')}
            {signal('Data', 'data')}
          </>
        )}
      </div>
      <div className="decode-actions">
        <button title="Copy what it read" disabled={!count} onClick={copy}>
          <Copy size={14} />
        </button>
        <button title="Remove this decoder" onClick={remove}>
          <Trash2 size={14} />
        </button>
        <button title="Close" onClick={close}>
          <X size={15} />
        </button>
      </div>
      <div className="decode-items">
        {start > 0 && <span>…</span>}
        {shown.map((item, i) => (
          <button
            key={start + i}
            ref={start + i === at ? current : undefined}
            className={
              item.bad ? 'bad' : item.color ? 'led' : item.value === undefined ? 'mark' : undefined
            }
            title={item.color}
            style={item.color && !item.bad ? { background: item.color } : undefined}
            aria-current={start + i === at || undefined}
            onClick={() => go(item.from)}
          >
            {(!item.color || item.bad) && itemText(item, radix)}
          </button>
        ))}
        {start + shown.length < items.length && <span>…</span>}
        {!items.length && <span>Nothing to read on this signal yet.</span>}
      </div>
      <small role="status">
        {items.length > 0 &&
          [
            `${count.toLocaleString('en-US')} ${decoder.kind === 'leds' ? 'color' : 'word'}${count === 1 ? '' : 's'}`,
            bad && `${bad.toLocaleString('en-US')} ${bad === 1 ? 'error' : 'errors'}`,
            decoded.rate && rateText(decoder.kind, decoded.rate),
          ]
            .filter(Boolean)
            .join(' · ')}
      </small>
    </section>
  )
}
