import { boards } from '../../docs/src/components/pinouts'
import type { Pack } from './boards'
import type { Files } from './workspace'
import type { Location } from './QuickOpen'
import { useState } from 'react'

export default function Pinout({
  board,
  files,
  go,
}: {
  board: Pack
  files: Files
  go: (l: Location) => void
}) {
  const [pin, setPin] = useState('')
  const { signals, bottom, revision } = boards[board.id]
  const rows = [['3V3', 'VBUS'], ['GND', 'GND'], ...signals]
  rows.splice(8, 0, ['GND', 'GND'])
  const hits = pin
    ? Object.entries(files).flatMap(([path, source]) =>
        source.split('\n').flatMap((text, i) => {
          const pos = text.search(new RegExp('\\b' + pin + '\\b'))
          return pos < 0 ? [] : [{ path, line: i + 1, column: pos + 1, length: pin.length }]
        }),
      )
    : []
  function contact(signal: string, key: number) {
    return (
      <button
        key={key}
        disabled={signal === '—'}
        aria-pressed={pin === signal}
        onClick={() => setPin(signal)}
      >
        {signal}
      </button>
    )
  }
  return (
    <section className="pin-map p-3 overflow-auto">
      <h3>{revision} · USB at top</h3>
      <div className="flex mt-3 items-stretch justify-center gap-1">
        <div className="flex flex-col justify-between">
          {rows.map((pair, i) => contact(pair[0], i))}
        </div>
        <img className="w-1/2 object-contain" src={board.picture} alt={revision} />
        <div className="flex flex-col justify-between">
          {rows.map((pair, i) => contact(pair[1], i))}
        </div>
      </div>
      <div className="grid grid-cols-4 gap-1 mt-2">{bottom.map(contact)}</div>
      <p className="my-3">
        {pin
          ? pin + ' · ' + hits.length + ' text matches'
          : 'Choose a pin to find it in the project.'}
      </p>
      {hits.map((h) => (
        <button className="block truncate" key={h.path + ':' + h.line} onClick={() => go(h)}>
          {h.path} · {h.line}
        </button>
      ))}
    </section>
  )
}
