import { useEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react'
import { AudioWaveform, Pause, Play, StepBack, StepForward, Undo2 } from 'lucide-react'
import { useColorMode } from '../ColorMode'
import type { Report } from '../circuit/report'
import { CoverageList } from '../coverage/CoverageList'
import { percent, type Coverage } from '../coverage/store'
import type { Location } from '../QuickOpen'
import { colors, drawSignal, prepare } from '../simulation/draw'
import { bits, changeAt, formatTime } from '../simulation/vcd'
import { explain, type Cause } from './explain'
import { tickAt } from './scopes'
import { signalAt, useMoment, valueOf, type Moment } from './store'

const rates = [2, 10, 50, 250, 1000]
/** Causes to name. The others are behind the line of code. */
const most = 6

export type Live = {
  on: boolean
  toggle: () => void
  /** How the last run went, or that one is under way. */
  status: 'running' | 'passed' | 'failed' | 'broken' | 'slow'
  ms?: number
  open: () => void
}

/** Plays the circuit, and says why the selected signal has its value. */
export default function MomentBar({
  moment,
  report,
  reading,
  problem,
  exact,
  trigger,
  live,
  coverage,
  read,
  waves: showWaves,
  go,
}: {
  moment: Moment
  report?: Report
  /** What happens while the circuit is read. */
  reading?: string
  /** Why there is no report. */
  problem?: string
  /** Every clock was recorded, so each value follows from the one before. */
  exact: boolean
  trigger?: number
  live?: Live
  coverage: Coverage
  /** Read the circuit to explain its signals, on boards that have one. */
  read?: () => void
  /** Open the waves, unless they are in view. */
  waves?: () => void
  go: (location: Location) => void
}) {
  const { run, time, signal: path, playing, rate, radix, names, base } = useMoment(moment)
  const canvas = useRef<HTMLCanvasElement>(null)
  const [size, setSize] = useState({ width: 0, height: 0 })
  const [trail, setTrail] = useState<{ path?: string; time: number }[]>([])
  const mode = useColorMode()
  const signal = signalAt(run, path)
  useSyncExternalStore(coverage.subscribe, coverage.read)
  const covered = coverage.report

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
  useEffect(() => {
    if (!playing || !run) return
    let last = performance.now()
    let owed = 0
    let frame = requestAnimationFrame(function next(now) {
      owed += ((now - last) / 1000) * rate
      last = now
      const steps = Math.floor(owed)
      if (steps) {
        owed -= steps
        moment.step(steps)
        const { ticks } = run
        if (moment.state.time >= ticks[ticks.length - 1]) return moment.set({ playing: false })
      }
      frame = requestAnimationFrame(next)
    })
    return () => cancelAnimationFrame(frame)
  }, [playing, rate, run])

  const end = Math.max(run?.waves.end ?? 1, 1)
  useEffect(() => {
    const draw = prepare(canvas.current!, size.width, size.height)
    if (!draw || !run) return
    const color = colors()
    const scale = size.width / end
    const [top, bottom] = [6, size.height - 6]
    if (signal)
      drawSignal(draw, run.waves, signal, {
        from: 0,
        scale,
        width: size.width,
        top,
        bottom,
        text: (value) => valueOf({ radix, names, base }, signal, value),
        color,
      })
    else {
      draw.fillStyle = color.line
      draw.fillRect(0, size.height / 2, size.width, 1)
    }
    if (trigger !== undefined) {
      draw.fillStyle = color.warn
      draw.fillRect(trigger * scale, 0, 1, size.height)
    }
  }, [run, signal, radix, names, base, size, trigger, mode])

  const explanation = useMemo(
    () =>
      run && report && path && signal && !playing
        ? explain(run.waves, run.instances, report, path, time)
        : undefined,
    [run, report, path, signal, time, playing],
  )
  if (!run) return null
  const { ticks, waves } = run
  const tick = tickAt(ticks, time)
  const last = ticks.length - 1
  const seek = (e: { clientX: number }) => {
    const box = canvas.current!.getBoundingClientRect()
    const at = Math.max(0, Math.min(1, (e.clientX - box.left) / box.width)) * end
    moment.set({ time: ticks[Math.max(0, tickAt(ticks, at))] ?? 0, playing: false })
  }
  function follow(cause: Cause) {
    const next = signalAt(run, cause.path)
    if (!next) return
    setTrail([...trail.slice(-49), { path, time }])
    const change = changeAt(next, cause.time)
    moment.set({ signal: cause.path, time: change < 0 ? 0 : next.times[change] })
  }
  const shown = (cause: string, value: string) => {
    const of = signalAt(run, cause)
    return of ? valueOf({ radix, names, base }, of, value) : value
  }
  // Another program's waves can have signals that the project doesn't.
  const known = read && run.instances.has(path?.slice(0, path.lastIndexOf('.')) ?? '')
  const label = signal && path!.slice(path!.lastIndexOf('.') + 1)
  const clocked = explanation?.causes.some((cause) => cause.time < explanation.time)
  return (
    <div className="moment" role="group" aria-label="Moment">
      {covered && coverage.open && <CoverageList coverage={coverage} report={covered} go={go} />}
      <div className="moment-bar">
        <button title="One clock back (F9)" disabled={tick < 1} onClick={() => moment.step(-1)}>
          <StepBack size={15} />
        </button>
        <button
          className="moment-play"
          title={playing ? 'Pause' : 'Play the circuit'}
          disabled={last < 1}
          onClick={() =>
            moment.set({ playing: !playing, ...(!playing && tick >= last && { time: ticks[0] }) })
          }
        >
          {playing ? (
            <Pause size={14} fill="currentColor" />
          ) : (
            <Play size={14} fill="currentColor" />
          )}
        </button>
        <button
          title="One clock forward (F10)"
          disabled={tick >= last}
          onClick={() => moment.step(1)}
        >
          <StepForward size={15} />
        </button>
        <select
          aria-label="Speed"
          value={rate}
          onChange={(e) => moment.set({ rate: +e.target.value })}
        >
          {rates.map((rate) => (
            <option key={rate} value={rate}>
              {rate.toLocaleString('en-US')} clocks/s
            </option>
          ))}
        </select>
        <div
          className="moment-track"
          role="slider"
          tabIndex={0}
          aria-label="Time"
          aria-valuemin={0}
          aria-valuemax={last}
          aria-valuenow={Math.max(0, tick)}
          aria-valuetext={formatTime(time, waves.unit)}
          onPointerDown={(e) => {
            e.currentTarget.setPointerCapture(e.pointerId)
            seek(e)
          }}
          onPointerMove={(e) => e.currentTarget.hasPointerCapture(e.pointerId) && seek(e)}
          onKeyDown={(e) => {
            const by = { ArrowLeft: -1, ArrowRight: 1, PageDown: -10, PageUp: 10 }[e.key]
            if (by) moment.step(by)
            else if (e.key === 'Home') moment.step(-Infinity)
            else if (e.key === 'End') moment.step(Infinity)
            else if (e.key === ' ') moment.set({ playing: !playing })
            else return
            e.preventDefault()
          }}
        >
          <canvas ref={canvas} />
          <div className="moment-head" style={{ left: (100 * time) / end + '%' }} />
        </div>
        <span className="moment-time">{formatTime(time, waves.unit)}</span>
        {live && (
          <button
            className={'moment-live ' + (live.on ? live.status : 'off')}
            aria-pressed={live.on}
            title={
              live.on
                ? 'Simulates again as you type. Select to stop.'
                : 'Simulate again as you type'
            }
            onClick={live.toggle}
          >
            <i />
            Live
          </button>
        )}
        {live?.on && live.status !== 'running' && (
          <button className={'moment-result ' + live.status} onClick={live.open}>
            {live.status === 'broken'
              ? 'Check the code'
              : live.status === 'slow'
                ? 'Took too long'
                : (live.status === 'failed' ? 'Failed' : 'Passed') +
                  (live.ms === undefined ? '' : ` in ${live.ms} ms`)}
          </button>
        )}
        {covered && covered.branches[1] > 0 && (
          <button
            className="moment-cover"
            aria-pressed={coverage.open}
            title="Branches of the code that the testbench runs. Select to see the others."
            onClick={coverage.toggle}
          >
            Covered {percent(covered.branches)}%
          </button>
        )}
        {showWaves && (
          <button title="Show the waves" onClick={showWaves}>
            <AudioWaveform size={15} />
          </button>
        )}
      </div>
      <div className="moment-why" aria-live={playing ? 'off' : 'polite'}>
        {trail.length > 0 && (
          <button
            title="Back to the signal before"
            onClick={() => {
              const before = trail.at(-1)!
              setTrail(trail.slice(0, -1))
              moment.set({ signal: before.path, time: before.time })
            }}
          >
            <Undo2 size={14} />
          </button>
        )}
        {!signal || !label ? (
          <span>
            Select a signal in the code, the waves or the schematic to see why it changed.
          </span>
        ) : (
          <>
            <strong title={path}>{label}</strong>
            <code>
              {valueOf({ radix, names, base }, signal, bits(waves, signal, changeAt(signal, time)))}
            </code>
            {!known ? null : !report ? (
              reading ? (
                <span>{reading}</span>
              ) : problem ? (
                <button className="moment-problem" title="Open the circuit" onClick={read}>
                  {problem.split('\n')[0]}
                </button>
              ) : (
                <button className="moment-ask" onClick={read}>
                  Why?
                </button>
              )
            ) : playing ? null : !explanation ? (
              <span>has no value yet.</span>
            ) : clocked && !exact ? (
              <span>Capture every clock to see why it changed.</span>
            ) : (
              <>
                {explanation.time > 0 && (
                  <span>since {formatTime(explanation.time, waves.unit)}</span>
                )}
                <span>
                  {explanation.note ??
                    (explanation.causes.length ? 'because' : 'It never depends on another signal.')}
                </span>
                {explanation.causes.slice(0, most).map((cause) => (
                  <button
                    key={cause.path}
                    className="moment-cause"
                    disabled={!signalAt(run, cause.path)}
                    title={'Go to when ' + cause.name + ' got this value'}
                    onClick={() => follow(cause)}
                  >
                    {cause.name}
                    <code>{shown(cause.path, cause.value) || '?'}</code>
                  </button>
                ))}
                {explanation.causes.length > most && (
                  <span>and {explanation.causes.length - most} more</span>
                )}
                {explanation.at && (
                  <button
                    className="moment-line"
                    title="Go to the line that did it"
                    onClick={() => go({ ...explanation.at!, length: 0 })}
                  >
                    {explanation.at.path.split('/').at(-1)}:{explanation.at.line}
                  </button>
                )}
              </>
            )}
          </>
        )}
      </div>
    </div>
  )
}
