import { useEffect, useRef, useState } from 'react'
import { X } from 'lucide-react'
import type { Report } from '../circuit/report'
import type { Ask } from '../link'
import { control, type Level, type Recorder } from './record'
import { lowest, settable, widthOf } from './signals'

export type ControlsProps = {
  /** The controls in `weird.toml`. */
  controls: string[]
  setControls: (controls: string[]) => void
  /** Missing while `weird.toml` has a problem. */
  recorder?: Recorder | null
  problem?: string
  talk: (use: (ask: Ask) => Promise<void>) => Promise<void>
}

/** As many as the circuit takes, and the bits of one. */
const most = 32
const short = (name: string) => name.replace(/\[.*/, '')

/** Set signals on the board while the circuit runs. */
export default function Controls({
  report,
  controls,
  setControls,
  recorder,
  problem,
  talk,
}: ControlsProps & { report: Report }) {
  const [live, setLive] = useState<{
    stop: AbortController
    changes: Map<number, number | undefined>
    levels?: Level[]
  }>()
  const [error, setError] = useState('')
  const stop = live?.stop
  useEffect(() => () => stop?.abort(), [stop])
  const names = controls.join()
  useEffect(() => {
    setLive(undefined)
    setError('')
  }, [names])

  async function connect() {
    const session = { stop: new AbortController(), changes: new Map() }
    const mine = (next: typeof live) => setLive((old) => (old?.stop === session.stop ? next : old))
    setError('')
    setLive(session)
    try {
      await talk((ask) =>
        control(ask, recorder!, session.changes, session.stop.signal, (levels) =>
          mine({ ...session, levels }),
        ),
      )
    } catch (e) {
      if (!session.stop.signal.aborted) setError((e as Error).message)
    }
    mine(undefined)
  }
  const groups = settable(report)
  return (
    <section aria-label="Controls" className="capture controls">
      <h3>Controls</h3>
      {!controls.length && <p>Change a signal on the board while the circuit runs.</p>}
      <ol>
        {controls.map((name, i) => (
          <Control
            key={name}
            name={name}
            level={live?.levels?.[i]}
            set={(value) => live?.changes.set(i, value)}
            rename={(range) => setControls(controls.with(i, short(name) + range))}
            remove={() => setControls(controls.filter((_, n) => n !== i))}
          />
        ))}
      </ol>
      <select
        aria-label="Add a control"
        value=""
        disabled={controls.length >= most}
        onChange={(e) => {
          const [group, signal] = e.target.value.split(' ').map(Number)
          setControls([...controls, lowest(groups[group].signals[signal], most)])
        }}
      >
        <option value="">Add a control…</option>
        {groups.map((group, g) => (
          <optgroup key={group.name} label={group.name}>
            {group.signals.map(({ name, range }, s) =>
              controls.some((other) => short(other) === name) ? null : (
                <option key={name} value={g + ' ' + s}>
                  {name.slice(group.name.length + 1) + range}
                </option>
              ),
            )}
          </optgroup>
        ))}
      </select>
      {controls.length > 0 && (
        <>
          <div className="capture-row">
            {live ? (
              <button className="tool" onClick={() => setLive(undefined)}>
                Disconnect
              </button>
            ) : (
              <button className="primary tool" disabled={!recorder} onClick={() => void connect()}>
                Connect
              </button>
            )}
            <small role="status">{live && (live.levels ? 'Live' : 'Connecting…')}</small>
          </div>
          {problem || error ? (
            <p className="bad">{problem || error}</p>
          ) : (
            <p>
              {live
                ? 'A signal keeps the value you set until you release it.'
                : 'Build and upload the project after you add or remove a control. Then connect.'}
            </p>
          )}
        </>
      )}
    </section>
  )
}

function Control({
  name,
  level,
  set,
  rename,
  remove,
}: {
  name: string
  /** Missing without a connection. */
  level?: Level
  set: (value: number | undefined) => void
  rename: (range: string) => void
  remove: () => void
}) {
  const range = name.match(/\[.*/)?.[0]
  const width = widthOf(name)
  /** What is in the field while it is edited. */
  const [text, setText] = useState<string>()
  /** Where the slider is while it moves ahead of the board. */
  const [ahead, setAhead] = useState<number>()
  const timer = useRef(0)
  const value = text?.trim() ? Number(text) : NaN
  const valid = text === undefined || (Number.isInteger(value) && value >= 0 && value < 2 ** width)
  return (
    <li>
      <div className={level?.held ? 'held' : ''}>
        <span>{short(name)}</span>
        {range && (
          <input
            key={range}
            aria-label={'Bits of ' + name}
            defaultValue={range}
            onBlur={(e) => {
              const next = e.target.value.trim()
              if (next !== range && /^\[\d+(:\d+)?\]$/.test(next)) rename(next)
              e.target.value = range
            }}
            onKeyDown={(e) => e.key === 'Enter' && e.currentTarget.blur()}
          />
        )}
        <button title={'Remove ' + name} onClick={remove}>
          <X size={13} />
        </button>
      </div>
      {level && (
        <div className="control-value">
          {width === 1 ? (
            <div className="chip-modes" role="group" aria-label={'Set ' + name}>
              {[0, 1].map((bit) => (
                <button key={bit} aria-pressed={level.value === bit} onClick={() => set(bit)}>
                  {bit}
                </button>
              ))}
            </div>
          ) : (
            <>
              {width <= 16 && (
                <input
                  type="range"
                  aria-label={'Slide ' + name}
                  min={0}
                  max={2 ** width - 1}
                  value={ahead ?? level.value}
                  onChange={(e) => {
                    setAhead(+e.target.value)
                    set(+e.target.value)
                    clearTimeout(timer.current)
                    timer.current = window.setTimeout(() => setAhead(undefined), 600)
                  }}
                />
              )}
              <input
                aria-label={'Set ' + name}
                aria-invalid={!valid}
                title={`0 to ${2 ** width - 1}, such as 42, 0x2a or 0b101010. Press Enter to set it.`}
                value={text ?? ahead ?? level.value}
                onFocus={(e) => {
                  setText(String(level.value))
                  e.target.select()
                }}
                onBlur={() => setText(undefined)}
                onChange={(e) => setText(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === 'Escape') e.currentTarget.blur()
                  if (e.key !== 'Enter' || !valid) return
                  set(value)
                  e.currentTarget.blur()
                }}
              />
            </>
          )}
          {level.held && (
            <button
              className="release"
              title={'Let the circuit drive ' + name + ' again'}
              onClick={() => set(undefined)}
            >
              Release
            </button>
          )}
        </div>
      )}
    </li>
  )
}
