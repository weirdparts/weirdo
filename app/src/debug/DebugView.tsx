import { Bug, ChevronDown, ChevronRight, Eye, Trash2 } from 'lucide-react'
import { useState, type ReactNode } from 'react'
import type { Location } from '../QuickOpen'
import { useBreakpoints, type Breakpoints } from './breakpoints'
import type { Debugger, Limits, Watch } from './debugger'
import { reason, useDebugger } from './DebugBar'
import type { Value } from './program'

export function Section({
  title,
  count,
  children,
}: {
  title: string
  count?: number
  children: ReactNode
}) {
  const [open, setOpen] = useState(true)
  return (
    <section className="debug-section">
      <button aria-expanded={open} onClick={() => setOpen(!open)}>
        {open ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
        {title}
        {!!count && <small>{count}</small>}
      </button>
      {open && children}
    </section>
  )
}

/** The bits for what the user typed, or nothing when it is not such a number. */
export function encode(type: string, text: string) {
  if (/^(bool)$/.test(type) || /^(true|false)$/.test(text))
    return { true: 1, false: 0, 1: 1, 0: 0 }[text]
  const number = Number(text)
  if (!text.trim() || !Number.isFinite(number)) return
  if (/^(float|f32)$/.test(type)) return new Uint32Array(new Float32Array([number]).buffer)[0]
  return Number.isInteger(number) ? number : undefined
}

function Row({
  value,
  path,
  depth,
  session,
  watches,
  watch,
}: {
  value: Value
  path: string
  depth: number
  session: Debugger
  watches: Watch[]
  /** Set for variables that stay where they are. */
  watch?: (watch: Watch) => void
}) {
  const [open, setOpen] = useState(false)
  const [editing, setEditing] = useState(false)
  const { name, children, at } = value
  const number = at && at[1] <= 4 ? at : undefined
  const watched = !!at && watches.some((w) => w.at === (at[0] & ~3))
  return (
    <>
      <div
        className={'debug-value' + (value.changed ? ' changed' : '')}
        style={{ paddingLeft: 12 + 12 * depth }}
      >
        {children ? (
          <button
            aria-label={(open ? 'Close ' : 'Open ') + path}
            aria-expanded={open}
            onClick={() => setOpen(!open)}
          >
            {open ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
          </button>
        ) : (
          <i />
        )}
        <span title={value.type}>{name}</span>
        {editing && number ? (
          <input
            autoFocus
            aria-label={'New value of ' + path}
            defaultValue={value.value ?? ''}
            onFocus={(e) => e.target.select()}
            onBlur={() => setEditing(false)}
            onKeyDown={(e) => {
              e.stopPropagation()
              if (e.key === 'Escape') setEditing(false)
              if (e.key !== 'Enter') return
              const bits = encode(value.type, e.currentTarget.value.trim())
              if (bits === undefined) return e.currentTarget.setAttribute('aria-invalid', 'true')
              setEditing(false)
              void session.write(number, bits)
            }}
          />
        ) : (
          <code
            title={
              value.value === null
                ? 'The compiler kept no copy of this value here'
                : number
                  ? 'Double-click to change it'
                  : value.value
            }
            onDoubleClick={() => number && setEditing(true)}
          >
            {value.value ?? 'not kept'}
          </code>
        )}
        {watch && number && (
          <button
            className={watched ? 'on' : ''}
            title={watched ? 'Do not stop when it changes' : 'Stop when it changes'}
            aria-pressed={watched}
            onClick={() => watch({ name: path, at: at![0] & ~3, size: at![1] })}
          >
            <Eye size={13} />
          </button>
        )}
      </div>
      {open &&
        children?.map((child) => (
          <Row
            key={child.name}
            value={child}
            path={/^\d+$/.test(child.name) ? `${path}[${child.name}]` : path + '.' + child.name}
            depth={depth + 1}
            {...{ session, watches, watch }}
          />
        ))}
    </>
  )
}

function Stopped({
  session,
  watches,
  watch,
  go,
}: {
  session: Debugger
  watches: Watch[]
  watch?: (watch: Watch) => void
  go: (location: Location) => void
}) {
  const state = useDebugger(session)
  if (state.status !== 'stopped')
    return (
      <p>
        {state.status === 'ended'
          ? (state.error ?? 'Debugging ended.')
          : 'The program runs. Pause it to see its variables.'}
      </p>
    )
  const { stack, index, variables, globals, why } = state
  // The runner that calls `setup` and `loop` says nothing about the project.
  const shown = stack.flatMap((call, i) =>
    call.path && !/^(__|browser_main$)/.test(call.name) ? [{ ...call, i }] : [],
  )
  const hidden = stack.length - shown.length
  return (
    <>
      <p className={why.kind === 'crash' ? 'crash' : ''}>{reason(why)}</p>
      <Section title="Variables">
        {variables?.map((value) => (
          <Row
            key={index + value.name}
            value={value}
            path={value.name}
            depth={0}
            {...{ session, watches }}
          />
        ))}
        {variables?.length === 0 && <p>This function has no variables yet.</p>}
      </Section>
      {!!globals?.length && (
        <Section title="Global variables">
          {globals.map((value) => (
            <Row
              key={value.name}
              value={value}
              path={value.name}
              depth={0}
              {...{ session, watches, watch }}
            />
          ))}
        </Section>
      )}
      <Section title="Called from">
        {shown.map(({ name, path, line, i }) => (
          <button
            key={i}
            className={'debug-call' + (i === index ? ' selected' : '')}
            onClick={() => {
              void session.select(i)
              go({ path: path!, line: line ?? 1, column: 1 })
            }}
          >
            <span>{name}</span>
            <small>
              {path!.split('/').at(-1)}:{line}
            </small>
          </button>
        ))}
        {hidden > 0 && (
          <p title={stack.map((call) => call.name).join('\n')}>
            {hidden} more in the runtime and libraries
          </p>
        )}
      </Section>
    </>
  )
}

/** The dot of a breakpoint, outlined when the board can't use it. */
function Placed({ session, path, line }: { session: Debugger; path: string; line: number }) {
  useDebugger(session)
  const problem = session.placed.get(path + ':' + line)?.problem
  return <i className={problem ? 'unplaced' : ''} title={problem} />
}

/** The side bar's view of the program that runs on the board. */
export default function DebugView({
  session,
  limits,
  breakpoints,
  watches,
  watch,
  start,
  go,
}: {
  session?: Debugger
  limits: Limits
  breakpoints: Breakpoints
  watches: Watch[]
  watch: (watch: Watch) => void
  /** Build with the debugger and upload, unless something is under way. */
  start?: () => void
  go: (location: Location) => void
}) {
  const list = useBreakpoints(breakpoints)
  const sorted = [...list].sort((a, b) => a.path.localeCompare(b.path) || a.line - b.line)
  return (
    <div className="debug-view">
      <div className="row">
        <h3>Debug</h3>
      </div>
      {session ? (
        <Stopped key={0} {...{ session, watches, go }} watch={limits.watches ? watch : undefined} />
      ) : (
        <div className="debug-start">
          <p>
            Stop your program on the board, run it line by line and look at its variables. Select
            beside a line number to choose where it stops.
          </p>
          <button className="primary tool" disabled={!start} onClick={start}>
            <Bug size={15} />
            Debug
          </button>
          <a href="https://docs.weirdware.net/ide/debug/" target="_blank" rel="noreferrer">
            Find your first bug
          </a>
        </div>
      )}
      <Section title="Breakpoints" count={sorted.length + watches.length}>
        {sorted.map(({ path, line }) => (
          <div key={path + line} className="debug-breakpoint">
            {session ? <Placed {...{ session, path, line }} /> : <i />}
            <button title={path} onClick={() => go({ path, line, column: 1 })}>
              {path.split('/').at(-1)}:{line}
            </button>
            <button title="Remove" onClick={() => breakpoints.toggle(path, line)}>
              <Trash2 size={13} />
            </button>
          </div>
        ))}
        {watches.map((w) => (
          <div key={w.name} className="debug-breakpoint">
            <Eye size={13} />
            <span>{w.name} changes</span>
            <button title="Remove" onClick={() => watch(w)}>
              <Trash2 size={13} />
            </button>
          </div>
        ))}
        {!sorted.length && !watches.length && (
          <p>
            None yet. {limits.board} can hold {limits.breakpoints} at a time.
          </p>
        )}
      </Section>
    </div>
  )
}
