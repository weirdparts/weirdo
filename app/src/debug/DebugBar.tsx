import { ArrowDownToDot, ArrowUpFromDot, Pause, Play, RedoDot, Square, Unplug } from 'lucide-react'
import { useSyncExternalStore } from 'react'
import { shortcut } from '../keys'
import type { Location } from '../QuickOpen'
import type { Debugger, State, Why } from './debugger'

/** What a stop means, in a few words. */
export function reason(why: Why) {
  switch (why.kind) {
    case 'start':
      return 'Ready to start'
    case 'breakpoint':
      return 'Stopped at a breakpoint'
    case 'changed':
      return why.name + ' changed'
    case 'pause':
      return 'Paused'
    case 'step':
      return 'Stopped'
    case 'crash':
      return why.message
  }
}

export const useDebugger = (session: Debugger): State =>
  useSyncExternalStore(session.subscribe, session.read)

/** Runs and steps the program on the board. */
export default function DebugBar({
  session,
  stale,
  stop,
  go,
}: {
  session: Debugger
  /** The source changed after the program was built. */
  stale: boolean
  stop: () => void
  go: (location: Location) => void
}) {
  const state = useDebugger(session)
  if (state.status === 'ended') return null
  const stopped = state.status === 'stopped'
  const crashed = stopped && state.why.kind === 'crash'
  const call = stopped ? state.stack[state.index] : undefined
  return (
    <div className="moment debug" role="group" aria-label="Debugger">
      <div className="moment-bar">
        {stopped ? (
          <button
            className="moment-play"
            title="Continue (F5)"
            disabled={crashed}
            onClick={() => void session.resume()}
          >
            <Play size={14} fill="currentColor" />
          </button>
        ) : (
          <button
            className="moment-play"
            title="Pause (F5)"
            disabled={state.status === 'connecting'}
            onClick={() => void session.pause()}
          >
            <Pause size={14} fill="currentColor" />
          </button>
        )}
        <button
          title="Step over: run this line (F10)"
          disabled={!stopped || crashed}
          onClick={() => void session.over()}
        >
          <RedoDot size={16} />
        </button>
        <button
          title="Step into the function on this line (F11)"
          disabled={!stopped || crashed}
          onClick={() => void session.into()}
        >
          <ArrowDownToDot size={16} />
        </button>
        <button
          title={'Step out of this function (' + shortcut('Shift+F11') + ')'}
          disabled={!stopped || crashed}
          onClick={() => void session.out()}
        >
          <ArrowUpFromDot size={16} />
        </button>
        <div className={'debug-status ' + (crashed ? 'crash' : state.status)} aria-live="polite">
          <i />
          <span>
            {state.status === 'stopped'
              ? reason(state.why)
              : state.status === 'connecting'
                ? 'Connecting to the program…'
                : 'Running'}
          </span>
          {call?.path && call.line && (
            <button
              className="moment-line"
              title="Go to this line"
              onClick={() => go({ path: call.path!, line: call.line!, column: 1 })}
            >
              {call.name} · {call.path.split('/').at(-1)}:{call.line}
            </button>
          )}
        </div>
        {stale && <span className="stale">Source changed. Debug again to run the edit.</span>}
        <button
          title={'Stop debugging and let the program run (' + shortcut('Shift+F5') + ')'}
          onClick={stop}
        >
          {state.status === 'connecting' ? <Unplug size={15} /> : <Square size={14} />}
          Stop
        </button>
      </div>
    </div>
  )
}
