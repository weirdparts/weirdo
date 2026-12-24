import { lazy, Suspense, useState, type ReactNode } from 'react'
import { RefreshCw } from 'lucide-react'
import type { Location } from '../QuickOpen'
import Capture, { type CaptureProps } from '../capture/Capture'
import type { Module, Place, Report } from './report'

const Schematic = lazy(() => import('./Schematic'))

const number = (value: number) => value.toLocaleString('en-US', { maximumFractionDigits: 1 })

/** The way to the module to show first: one of the open file, else one of the project's own. */
function first(modules: Module[], file?: string) {
  const ways = modules.filter((m) => m.id === 'top').map((m) => [m])
  for (const way of ways)
    for (const cell of way.at(-1)!.cells) {
      const inside = modules.find((m) => m.id === cell.type)
      if (inside && !ways.some((other) => other.at(-1) === inside)) ways.push([...way, inside])
    }
  const own = ways.filter((way) => way.at(-1)!.at)
  const way = own.find((w) => w.at(-1)!.at!.path === file) ?? own[0] ?? ways[0] ?? []
  return way.map((m) => m.id)
}

/** What the circuit uses, how fast it is, and how its parts connect. */
export default function Circuit({
  report,
  file,
  stale,
  loading,
  error,
  progress,
  capture,
  refresh,
  go,
}: {
  report?: Report
  file?: string
  stale: boolean
  loading: boolean
  error: string
  /** What is happening while there is nothing to show. */
  progress: string
  capture: CaptureProps
  refresh: () => void
  go: (location: Location) => void
}) {
  const [shown, setShown] = useState<string[]>()
  const jump = (at: Place) => go({ ...at, length: 0 })
  const link = (at: Place | null, content: ReactNode) =>
    at ? (
      <button title={at.path + ':' + at.line} onClick={() => jump(at)}>
        {content}
      </button>
    ) : (
      <div>{content}</div>
    )
  if (!report)
    return (
      <div className="circuit-empty" role="status">
        {error ? <pre>{error}</pre> : <p>{progress || 'Reading the circuit…'}</p>}
        {error && (
          <button className="tool" onClick={refresh}>
            Try again
          </button>
        )}
      </div>
    )
  const { pins, space, clocks, path, modules, packaged } = report
  // Edits can take away the module in view.
  const view = shown?.every((id) => modules.some((m) => m.id === id)) ? shown : first(modules, file)
  return (
    <div className="circuit">
      <div className="circuit-facts">
        {(stale || error) && (
          <div className="circuit-stale" role="status">
            <span>{error || 'The circuit changed.'}</span>
            <button disabled={loading} onClick={refresh}>
              <RefreshCw size={13} />
              {loading ? 'Reading…' : 'Refresh'}
            </button>
          </div>
        )}
        <Capture {...capture} report={report} />
        <section aria-label="Speed">
          <h3>Speed</h3>
          {clocks.map((clock) => (
            <div className="circuit-row" key={clock.name}>
              <span>{clock.name}</span>
              <span className={clock.mhz < clock.target ? 'bad' : ''}>
                up to {number(clock.mhz)} MHz
              </span>
            </div>
          ))}
          {clocks.length > 0 && (
            <p>
              Runs at {[...new Set(clocks.map((clock) => number(clock.target)))].join(' and ')} MHz.
            </p>
          )}
          {!clocks.length && (
            <p>
              {packaged
                ? 'This is the starter’s circuit, which comes ready to use. Change it to measure its speed.'
                : 'Select Build to measure it.'}
            </p>
          )}
          {path && (
            <>
              <h4>
                Slowest path <small>{number(path.ns)} ns</small>
              </h4>
              <ol>
                {path.steps.map((step, i) => (
                  <li key={i}>
                    {link(
                      step.at,
                      <>
                        <span>
                          {step.signal ?? step.at?.path.split('/').at(-1) + ':' + step.at?.line}
                        </span>
                        <small>
                          {step.levels > 0 &&
                            step.levels + (step.levels > 1 ? ' LUTs, ' : ' LUT, ')}
                          {number(step.ns)} ns
                        </small>
                      </>,
                    )}
                  </li>
                ))}
                {path.to && <li>{link(path.to_at, <span>{path.to}</span>)}</li>}
              </ol>
              <p>
                {number(path.logic)} ns in logic and {number(path.routing)} ns in wires.
              </p>
            </>
          )}
        </section>
        <section aria-label="Space">
          <h3>Space</h3>
          {space.map(({ name, used, total }) => (
            <div key={name}>
              <div className="circuit-row">
                <span>{name}</span>
                <span>
                  {number(used)} of {number(total)}
                </span>
              </div>
              <div className="meter">
                <div style={{ width: Math.min(100, (100 * used) / total) + '%' }} />
              </div>
            </div>
          ))}
        </section>
        <section aria-label="Pins">
          <h3>Pins</h3>
          {pins.map((pin) => (
            <div className="circuit-pin" key={pin.pin + pin.signal}>
              {link(
                pin.at,
                <>
                  <code>{pin.pin}</code>
                  <span className="truncate">{pin.signal}</span>
                  <small>{pin.direction}</small>
                </>,
              )}
            </div>
          ))}
          {!pins.length && <p>The circuit uses no pins.</p>}
        </section>
      </div>
      {view.length > 0 && (
        <Suspense fallback={<p className="schematic-wait">Drawing…</p>}>
          <Schematic modules={modules} path={view} open={setShown} go={go} />
        </Suspense>
      )}
    </div>
  )
}
