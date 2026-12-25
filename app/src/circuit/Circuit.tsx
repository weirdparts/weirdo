import { lazy, Suspense, useMemo, useState, type ReactNode } from 'react'
import { RefreshCw } from 'lucide-react'
import type { Location } from '../QuickOpen'
import Capture, { type CaptureProps } from '../capture/Capture'
import Controls, { type ControlsProps } from '../capture/Controls'
import type { Moment } from '../moment/store'
import type { Files } from '../workspace'
import { usePreference } from '../usePreference'
import type { Module, Place, Report } from './report'
import type { Way } from './Schematic'
import { allMachines } from './machines'
import { MoreClocks, Rules, type RulesProps } from './Rules'
import { spareText, type Spare } from './spare'

const Schematic = lazy(() => import('./Schematic'))
const ChipView = lazy(() => import('./ChipView'))
const States = lazy(() => import('./States'))

const number = (value: number) => value.toLocaleString('en-US', { maximumFractionDigits: 1 })

/** The way to the module to show first: one of the open file, else one of the project's own. */
function first(modules: Module[], file?: string): Way {
  const ways = modules.filter((m) => m.id === 'top').map((module) => [{ module, instance: 'top' }])
  for (const way of ways)
    for (const cell of way.at(-1)!.module.cells) {
      const inside = modules.find((m) => m.id === cell.type)
      if (inside && !ways.some((other) => other.at(-1)!.module === inside))
        ways.push([...way, { module: inside, instance: cell.name }])
    }
  const own = ways.filter((way) => way.at(-1)!.module.at)
  const way = own.find((w) => w.at(-1)!.module.at!.path === file) ?? own[0] ?? ways[0] ?? []
  return way.map(({ module, instance }) => ({ id: module.id, instance }))
}

/** What the circuit uses, how fast it is, and how its parts connect. */
export default function Circuit({
  report,
  files,
  file,
  stale,
  loading,
  measuring,
  error,
  progress,
  capture,
  controls,
  rules,
  moment,
  simulate,
  matches,
  exact,
  spare,
  refresh,
  go,
}: {
  report?: Report
  /** The project that the report is about. */
  files: Files
  file?: string
  /** What is out of date. */
  stale: string
  loading: boolean
  /** Its speed and space are not known yet. */
  measuring: boolean
  error: string
  /** What is happening while there is nothing to show. */
  progress: string
  capture: CaptureProps
  controls: ControlsProps
  rules: RulesProps
  moment: Moment
  /** Run the project's testbench. */
  simulate: () => void
  /** The waves are from the circuit in the report. */
  matches: boolean
  /** The waves have every clock. */
  exact: boolean
  spare: Spare
  refresh: () => void
  go: (location: Location) => void
}) {
  const [shown, setShown] = useState<Way>()
  const [drawing, setDrawing] = usePreference<'schematic' | 'states' | 'chip'>(
    'circuit',
    'schematic',
  )
  const [chosen, setChosen] = useState<string>()
  const machines = useMemo(
    () => (report ? allMachines(report, files) : []),
    [report?.modules, files],
  )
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
  const { pins, space, clocks, path, warnings, modules, chip, packaged } = report
  // Edits can take away the module in view.
  const view = shown?.every(({ id }) => modules.some((m) => m.id === id))
    ? shown
    : first(modules, file)
  // A circuit without state machines has nothing to show there.
  const shows = drawing === 'states' && !machines.length ? 'schematic' : drawing
  const tabs = (
    <div className="chip-modes" role="tablist" aria-label="Drawing">
      {(['schematic', 'states', 'chip'] as const)
        .filter((id) => id !== 'states' || machines.length)
        .map((id) => (
          <button key={id} role="tab" aria-selected={shows === id} onClick={() => setDrawing(id)}>
            {{ schematic: 'Schematic', states: 'States', chip: 'Chip' }[id]}
          </button>
        ))}
    </div>
  )
  return (
    <div className="circuit">
      <div className="circuit-facts">
        {(stale || error) && (
          <div className="circuit-stale" role="status">
            <span>{error || stale}</span>
            <button disabled={loading} onClick={refresh}>
              <RefreshCw size={13} />
              {loading ? 'Reading…' : 'Refresh'}
            </button>
          </div>
        )}
        {warnings.length > 0 && (
          <section aria-label="Check these signals">
            <h3>Check these signals</h3>
            <ol>
              {warnings.map(({ at, name, message }) => (
                <li key={at.path + at.line + name}>
                  <button title={message + '.'} onClick={() => jump(at)}>
                    <span>{name}</span>
                    <small className="tight">
                      {at.path.split('/').at(-1)}:{at.line}
                    </small>
                  </button>
                </li>
              ))}
            </ol>
            <p>
              {warnings.length > 1
                ? 'A register can catch them while they change. Select one to go to its line. The warning there names the block that fixes it.'
                : 'A register can catch it while it changes. Select it to go to its line. The warning there names the block that fixes it.'}
            </p>
          </section>
        )}
        <Capture {...capture} report={report} />
        <Controls {...controls} report={report} />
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
              {measuring
                ? 'Measuring…'
                : packaged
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
              <MoreClocks {...rules} path={path} />
            </>
          )}
        </section>
        <Rules {...rules} report={report} />
        {!!chip?.signals.length && (
          <section aria-label="Time to spare">
            <h3>Time to spare</h3>
            <ol>
              {chip.signals.slice(0, 5).map(({ signal, at, slack }) => (
                <li key={signal}>
                  {link(
                    at,
                    <>
                      <span>{signal}</span>
                      <small className={spare.level(slack)}>
                        {slack < 0 ? spareText(slack) : number(slack) + ' ns'}
                      </small>
                    </>,
                  )}
                </li>
              ))}
            </ol>
          </section>
        )}
        <section aria-label="Space">
          <h3>Space</h3>
          {measuring && <p>{progress || 'Measuring…'}</p>}
          {(measuring ? [] : space).map(({ name, used, total }) => (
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
      <Suspense fallback={<p className="schematic-wait">Drawing…</p>}>
        {shows === 'states' ? (
          <States
            machines={machines}
            chosen={chosen}
            choose={setChosen}
            go={go}
            moment={moment}
            simulate={simulate}
            matches={matches}
            exact={exact}
            tabs={tabs}
          />
        ) : shows === 'schematic' && view.length > 0 ? (
          <Schematic
            report={report}
            path={view}
            open={setShown}
            go={go}
            moment={moment}
            simulate={simulate}
            matches={matches}
            tabs={tabs}
          />
        ) : chip ? (
          <ChipView
            report={report}
            chip={chip}
            go={go}
            moment={moment}
            simulate={simulate}
            matches={matches && !stale}
            spare={spare}
            tabs={tabs}
          />
        ) : (
          <div className="schematic">
            <nav aria-label="Chip">{tabs}</nav>
            <p className="chip-empty">
              {packaged
                ? 'This is the starter’s circuit, which comes ready to use. Change it to see where it sits on the FPGA.'
                : 'Select Build to see where the circuit sits on the FPGA.'}
            </p>
          </div>
        )}
      </Suspense>
    </div>
  )
}
