import { useEffect, useState } from 'react'
import { formatTime } from '../simulation/vcd'
import { fits, timing, type Pins, type PinSettings } from './pins'
import type { Phase } from './record'

const lengths = [1e-4, 1e-3, 5e-3, 0.02, 0.1, 0.5, 2, 10]
const phases: Record<Phase, string> = {
  waiting: 'Waiting for the pin…',
  recording: 'Recording…',
  reading: 'Reading the samples…',
}
const ps = (seconds: number) => formatTime(seconds * 1e12, 1e3)

/** Choose pins, and record them while the program runs. */
export default function PinCapture({
  project,
  recorder: { on, names },
  setOn,
  phase,
  error,
  start,
  stop,
}: {
  /** Where the settings are kept. */
  project: string
  recorder: Pins
  /** Put the recorder in the program or take it out. */
  setOn: (on: boolean) => void
  phase?: Phase
  error?: string
  start: (settings: PinSettings) => void
  stop: () => void
}) {
  const key = 'weirdo:pins:' + project
  const [saved, setSaved] = useState(() => {
    const fresh = { pins: [] as string[], trigger: '', value: 1, length: 0.02 }
    try {
      return { ...fresh, ...JSON.parse(localStorage.getItem(key) ?? '{}') } as typeof fresh
    } catch {
      return fresh
    }
  })
  useEffect(() => localStorage.setItem(key, JSON.stringify(saved)), [key, saved])
  const change = (next: Partial<typeof saved>) => setSaved({ ...saved, ...next })
  const chosen = names.map(([pin]) => pin).filter((pin) => saved.pins.includes(pin))
  const trigger = chosen.includes(saved.trigger) ? saved.trigger : ''
  const { every, hz } = timing(chosen, saved.length)
  const ports = [...new Set(names.map(([pin]) => pin[1]))]

  if (!on)
    return (
      <div className="capture pin-capture">
        <p>Record pins while your program runs, and see them as waves.</p>
        <p>
          The recorder is part of the program. It takes 3.5 KB of flash, timer 2 and up to three DMA
          channels.
        </p>
        <button className="primary tool" onClick={() => setOn(true)}>
          Add the recorder
        </button>
      </div>
    )
  return (
    <div className="capture pin-capture">
      {ports.map((port) => (
        <fieldset key={port} disabled={!!phase}>
          <legend>Port {port}</legend>
          {names
            .filter(([pin]) => pin[1] === port)
            .map(([pin, name]) => {
              const checked = chosen.includes(pin)
              const full = !checked && !fits([...chosen, pin])
              return (
                <label
                  key={pin}
                  title={
                    full
                      ? 'These pins are too far apart for one recording. Uncheck others first.'
                      : (name ?? undefined)
                  }
                >
                  <input
                    type="checkbox"
                    checked={checked}
                    disabled={full}
                    onChange={() =>
                      change({
                        pins: checked ? chosen.filter((other) => other !== pin) : [...chosen, pin],
                      })
                    }
                  />
                  {pin}
                </label>
              )
            })}
        </fieldset>
      ))}
      <div className="capture-row">
        <label htmlFor="pins-start">Start</label>
        <select
          id="pins-start"
          value={trigger && trigger + ' ' + saved.value}
          disabled={!!phase}
          onChange={(e) => {
            const [trigger, value] = e.target.value.split(' ')
            change({ trigger, value: +(value ?? 1) })
          }}
        >
          <option value="">right away</option>
          {chosen.flatMap((pin) =>
            [1, 0].map((value) => (
              <option key={pin + value} value={pin + ' ' + value}>
                {pin} goes to {value}
              </option>
            )),
          )}
        </select>
      </div>
      <div className="capture-row">
        <label htmlFor="pins-length">Record for</label>
        <select
          id="pins-length"
          value={saved.length}
          disabled={!!phase}
          onChange={(e) => change({ length: +e.target.value })}
        >
          {lengths.map((length) => (
            <option key={length} value={length}>
              {ps(length)}
            </option>
          ))}
        </select>
      </div>
      <div className="capture-row">
        {phase ? (
          <button className="tool" onClick={stop} disabled={phase === 'reading'}>
            Stop
          </button>
        ) : (
          <button
            className="primary tool"
            disabled={!chosen.length}
            onClick={() =>
              start({
                pins: chosen,
                trigger: trigger ? { pin: trigger, value: saved.value } : undefined,
                length: saved.length,
              })
            }
          >
            Capture
          </button>
        )}
        <small role="status">
          {phase ? phases[phase] : chosen.length ? `${ps(every / hz)} per sample` : 'Choose pins'}
        </small>
      </div>
      {error && !phase && <p className="bad">{error}</p>}
      <p>
        Changes shorter than the time between two samples can be missing. Record for less time to
        see them.
      </p>
      <p>
        <button className="remove" disabled={!!phase} onClick={() => setOn(false)}>
          Remove the recorder from the program
        </button>
      </p>
    </div>
  )
}
