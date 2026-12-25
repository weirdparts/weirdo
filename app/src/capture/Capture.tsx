import { useEffect, useState } from 'react'
import { X } from 'lucide-react'
import type { Report } from '../circuit/report'
import { formatTime } from '../simulation/vcd'
import { choosable, sampleBits, type CaptureSettings, type Phase, type Recorder } from './record'
import { choices, lowest, widthOf } from './signals'

export type CaptureProps = {
  /** Where the settings are kept. */
  project: string
  /** The signals in `weird.toml`. */
  signals: string[]
  setSignals: (signals: string[]) => void
  /** Missing while `weird.toml` has a problem. */
  recorder?: Recorder | null
  problem?: string
  phase?: Phase
  error?: string
  start: (settings: CaptureSettings) => void
  stop: () => void
}
type Saved = {
  signal: string
  value: string
  every: number
  before: number
  /** The signals to record, if there are more than fit. */
  chosen?: string[]
}

/** As many as the recorder in the circuit takes. */
const most = 32
const size = 512
const phases: Record<Phase, string> = {
  waiting: 'Waiting for the trigger…',
  recording: 'Recording…',
  reading: 'Reading the samples…',
}

/** Choose signals, and record them on the board. */
export default function Capture({
  report,
  project,
  signals,
  setSignals,
  recorder,
  problem,
  phase,
  error,
  start,
  stop,
}: CaptureProps & { report: Report }) {
  const key = 'weirdo:capture:' + project
  const [saved, setSaved] = useState<Saved>(() => {
    const fresh = { signal: '', value: '1', every: 1, before: 256 }
    try {
      return { ...fresh, ...JSON.parse(localStorage.getItem(key) ?? '{}') }
    } catch {
      return fresh
    }
  })
  useEffect(() => localStorage.setItem(key, JSON.stringify(saved)), [key, saved])
  const change = (next: Partial<Saved>) => setSaved({ ...saved, ...next })

  /** The first of these signals that fit in a sample together. */
  const fitting = (names: string[]) => {
    let left = sampleBits
    return names.filter((name) => widthOf(name) <= left && ((left -= widthOf(name)), true))
  }
  const choosing = choosable(signals.map((name) => ({ width: widthOf(name) })))
  const chosen = choosing
    ? fitting(signals.filter((name) => saved.chosen?.includes(name) ?? true))
    : signals
  const left = sampleBits - chosen.reduce((sum, name) => sum + widthOf(name), 0)
  const groups = choices(report)
  const trigger = chosen.includes(saved.signal) ? saved.signal : ''
  const width = widthOf(trigger)
  const value = saved.value.trim() ? Number(saved.value) : NaN
  const valid = !trigger || (Number.isInteger(value) && value >= 0 && value < 2 ** width)
  const every = Math.min(65536, Math.max(1, Math.round(saved.every) || 1))

  function setRange(index: number, range: string) {
    const name = signals[index].replace(/\[.*/, '') + range
    if (name === signals[index] || !/^\[\d+(:\d+)?\]$/.test(range)) return
    const renamed = (old: string) => (old === signals[index] ? name : old)
    change({ signal: renamed(saved.signal), chosen: saved.chosen?.map(renamed) })
    setSignals(signals.with(index, name))
  }
  return (
    <section aria-label="Capture" className="capture">
      <h3>Capture</h3>
      {!signals.length && <p>Record signals on the board and see them as waves.</p>}
      <ol>
        {signals.map((name, i) => {
          const range = name.match(/\[.*/)?.[0]
          return (
            <li key={name}>
              <div>
                {choosing ? (
                  <label
                    title={
                      chosen.includes(name) || widthOf(name) <= left
                        ? undefined
                        : `A capture has ${sampleBits} bits. Uncheck another signal first.`
                    }
                  >
                    <input
                      type="checkbox"
                      checked={chosen.includes(name)}
                      disabled={!!phase || (!chosen.includes(name) && widthOf(name) > left)}
                      onChange={(e) =>
                        change({
                          chosen: e.target.checked
                            ? [...chosen, name]
                            : chosen.filter((other) => other !== name),
                        })
                      }
                    />
                    {name.replace(/\[.*/, '')}
                  </label>
                ) : (
                  <span>{name.replace(/\[.*/, '')}</span>
                )}
                {range && (
                  <input
                    key={range}
                    aria-label={'Bits of ' + name}
                    defaultValue={range}
                    disabled={!!phase}
                    onBlur={(e) => {
                      setRange(i, e.target.value.trim())
                      e.target.value = range
                    }}
                    onKeyDown={(e) => e.key === 'Enter' && e.currentTarget.blur()}
                  />
                )}
                <button
                  title={'Remove ' + name}
                  disabled={!!phase}
                  onClick={() => setSignals(signals.filter((_, n) => n !== i))}
                >
                  <X size={13} />
                </button>
              </div>
            </li>
          )
        })}
      </ol>
      <select
        aria-label="Add a signal"
        value=""
        disabled={signals.length >= most || !!phase}
        onChange={(e) => {
          const [group, signal] = e.target.value.split(' ').map(Number)
          const name = lowest(groups[group].signals[signal], sampleBits)
          if (saved.chosen) change({ chosen: [...saved.chosen, name] })
          setSignals([...signals, name])
        }}
      >
        <option value="">Add a signal…</option>
        {groups.map((group, g) => (
          <optgroup key={group.name} label={group.name}>
            {group.signals.map(({ name, range }, s) =>
              signals.some((other) => other.replace(/\[.*/, '') === name) ? null : (
                <option key={name} value={g + ' ' + s}>
                  {name.slice(group.name.length + 1) + range}
                </option>
              ),
            )}
          </optgroup>
        ))}
      </select>
      {signals.length > 0 && (
        <>
          <div className="capture-row">
            <label htmlFor="capture-start">Start</label>
            <select
              id="capture-start"
              value={trigger}
              disabled={!!phase}
              onChange={(e) => change({ signal: e.target.value, value: '1' })}
            >
              <option value="">right away</option>
              {chosen.map((name) => (
                <option key={name} value={name}>
                  when {name.slice(name.lastIndexOf('.') + 1)}
                </option>
              ))}
            </select>
          </div>
          {trigger && (
            <>
              <div className="capture-row">
                <label htmlFor="capture-value">Value</label>
                {width === 1 ? (
                  <select
                    id="capture-value"
                    value={saved.value}
                    disabled={!!phase}
                    onChange={(e) => change({ value: e.target.value })}
                  >
                    <option value="1">goes to 1</option>
                    <option value="0">goes to 0</option>
                  </select>
                ) : (
                  <input
                    id="capture-value"
                    value={saved.value}
                    disabled={!!phase}
                    aria-invalid={!valid}
                    title="A number such as 42, 0x2a or 0b101010"
                    onChange={(e) => change({ value: e.target.value })}
                  />
                )}
              </div>
              <div className="capture-row">
                <label htmlFor="capture-before">Keep</label>
                <select
                  id="capture-before"
                  value={saved.before}
                  disabled={!!phase}
                  onChange={(e) => change({ before: +e.target.value })}
                >
                  <option value={32}>mostly what follows</option>
                  <option value={256}>before and after</option>
                  <option value={480}>mostly what led to it</option>
                </select>
              </div>
            </>
          )}
          <div className="capture-row">
            <label htmlFor="capture-every">Clocks per sample</label>
            <input
              id="capture-every"
              type="number"
              min={1}
              max={65536}
              value={saved.every || ''}
              disabled={!!phase}
              onChange={(e) => change({ every: +e.target.value })}
            />
          </div>
          <div className="capture-row">
            {phase ? (
              <button className="tool" onClick={stop} disabled={phase === 'reading'}>
                Stop
              </button>
            ) : (
              <button
                className="primary tool"
                disabled={!recorder || !valid || !chosen.length}
                onClick={() =>
                  start({
                    signals: chosen,
                    trigger: trigger ? { signal: trigger, value } : undefined,
                    every,
                    before: saved.before,
                  })
                }
              >
                Capture
              </button>
            )}
            <small role="status">
              {phase
                ? phases[phase]
                : recorder &&
                  `${size} samples, ${formatTime((size * every * 1e9) / recorder.hz, 1e6)}`}
            </small>
          </div>
          {(problem || error) && !phase ? (
            <p className="bad">{problem || error}</p>
          ) : !valid ? (
            <p className="bad">Use a number from 0 to {2 ** width - 1}.</p>
          ) : (
            <p>
              {choosing
                ? `A capture has ${sampleBits} bits. Check other signals whenever you like. Build and upload only after you add or remove some.`
                : 'Build and upload the project after you change its signals.'}
            </p>
          )}
        </>
      )}
    </section>
  )
}
