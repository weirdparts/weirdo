import { useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { Section } from '../debug/DebugView'
import type { Location } from '../QuickOpen'
import { usePreference } from '../usePreference'
import Assembly from './Assembly'
import type { Ask } from '../link'
import {
  encode,
  Live,
  readKnown,
  valueOf,
  writeKnown,
  type Command,
  type LiveState,
  type Programs,
  type ProjectProgram,
  type Shared,
} from './live'

/** How often to look at the board. */
const every = 120
/** How often to look for a program that has not started yet. */
const retry = 1000
const tries = 5

/** Follow the PIOC on a board that lets the IDE change its program. */
export function useLive(project: string, programs: Programs, ask: Ask | undefined) {
  const [session, setSession] = useState<Live>()
  const [error, setError] = useState<string>()
  const [auto, setAuto] = usePreference<boolean>('live-changes', true)
  const latest = useRef(programs)
  latest.current = programs

  useEffect(() => {
    setError(undefined)
    if (!ask) return setSession(undefined)
    const live = new Live(ask, readKnown(project), (known) => writeKnown(project, known))
    let done = false
    void (async () => {
      try {
        live.update(latest.current)
        let next = 0
        let left = tries
        while (!done) {
          const appeared = await live.watch()
          if (appeared) left = tries
          const { used, program } = live.read()
          if (used && !program && left && performance.now() > next) {
            await live.identify()
            next = performance.now() + retry
            left--
          }
          if (done) return
          setSession(live)
          await new Promise((wait) => setTimeout(wait, document.hidden ? 1000 : every))
        }
      } catch (e) {
        if (!done) setError((e as Error).message)
      }
    })()
    return () => {
      done = true
      setSession(undefined)
    }
  }, [ask, project])

  const load = (live: Live) =>
    live.load().then(
      () => setError(undefined),
      (e: Error) => setError(e.message),
    )
  useEffect(() => {
    if (!session) return
    session.update(programs)
    if (auto) void load(session)
  }, [session, programs, auto])
  return { session, error, auto, setAuto, load }
}

const empty = () => () => {}
const nothing = () => undefined
const useLiveState = (session?: Live): LiveState | undefined =>
  useSyncExternalStore(session?.subscribe ?? empty, session?.read ?? nothing)

function Variable({ variable, live }: { variable: Shared; live: Live }) {
  const [draft, setDraft] = useState<string>()
  const { registers } = useLiveState(live)!
  const { name, kind } = variable
  const value = valueOf(variable, registers)
  const [before, setBefore] = useState(value)
  const changed = value !== before
  useEffect(() => {
    const timer = setTimeout(() => setBefore(value), 400)
    return () => clearTimeout(timer)
  }, [value])
  const bytes = draft === undefined ? undefined : encode(variable, draft)
  const send = (text: string) => {
    const bytes = encode(variable, text)
    if (!bytes) return false
    void live.write(variable, bytes).catch(() => {})
    return true
  }
  return (
    <label className={'live-value' + (changed && draft === undefined ? ' changed' : '')}>
      <span title={kind}>{name}</span>
      <input
        aria-label={name}
        value={draft ?? value}
        aria-invalid={draft !== undefined && !bytes ? true : undefined}
        spellCheck={false}
        onFocus={(e) => {
          setDraft(value)
          e.target.select()
        }}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={() => setDraft(undefined)}
        onKeyDown={(e) => {
          if (e.key === 'Escape') e.currentTarget.blur()
          if (e.key === 'Enter' && send(e.currentTarget.value)) e.currentTarget.blur()
          const step = { ArrowUp: 1, ArrowDown: -1 }[e.key]
          if (!step || kind === 'bool' || kind.startsWith('[')) return
          e.preventDefault()
          const next = String(Number(e.currentTarget.value) + step * (e.shiftKey ? 10 : 1))
          if (send(next)) setDraft(next)
        }}
      />
    </label>
  )
}

/** How full a queue is. */
function Fill({ queue, live }: { queue: Shared; live: Live }) {
  const { registers } = useLiveState(live)!
  const used = (registers[queue.index] - registers[queue.index + 1]) & 255
  return (
    <div className="live-value">
      <span title={queue.kind}>{queue.name}</span>
      <code>
        {used} of {queue.bytes - 2} bytes
      </code>
    </div>
  )
}

function Call({ command, live }: { command: Command; live: Live }) {
  const [words, setWords] = useState<string[]>([])
  const [busy, setBusy] = useState(false)
  const { name, arguments: list, returns } = command
  const own = list.map((_, n) => words[n] ?? '')
  const good = list.map((argument, n) => !!encode(argument, own[n]))
  return (
    <form
      className="live-call"
      onSubmit={(e) => {
        e.preventDefault()
        if (busy || good.includes(false)) return
        setBusy(true)
        void live
          .call(command, own)
          ?.catch(() => {})
          .finally(() => setBusy(false))
      }}
    >
      <div className="live-value">
        <code title={returns === '()' ? undefined : 'Returns ' + returns}>{name}</code>
        <button
          className="tool"
          aria-label={'Call ' + name}
          disabled={busy || good.includes(false)}
        >
          Call
        </button>
      </div>
      {list.map((argument, n) => (
        <label key={argument.name} className="live-value">
          <span title={argument.kind}>{argument.name}</span>
          <input
            aria-label={name + ' ' + argument.name}
            value={own[n]}
            aria-invalid={own[n] && !good[n] ? true : undefined}
            spellCheck={false}
            onChange={(e) => setWords(own.map((word, i) => (i === n ? e.target.value : word)))}
          />
        </label>
      ))}
    </form>
  )
}

function Commands({ live }: { live: Live }) {
  const [text, setText] = useState('')
  const { log, program } = useLiveState(live)!
  const byte = encode({ kind: 'u8', bytes: 1 }, text)
  const commands = program?.commands ?? []
  const replies = log.map(({ sent, reply }, n) => (
    <p key={log.length - n} className="live-reply">
      <code>{sent}</code> {reply === undefined ? 'no reply' : <code>{reply}</code>}
    </p>
  ))
  if (commands.length)
    return (
      <Section title="Commands">
        {commands.map((command) => (
          <Call key={program!.path + command.name} command={command} live={live} />
        ))}
        {replies}
      </Section>
    )
  return (
    <Section title="Commands">
      <form
        className="live-command"
        onSubmit={(e) => {
          e.preventDefault()
          if (byte) void live.send(byte[0]).catch(() => {})
        }}
      >
        <input
          aria-label="Command"
          placeholder="0 to 255"
          value={text}
          onChange={(e) => setText(e.target.value)}
        />
        <button className="tool" disabled={!byte}>
          Send
        </button>
      </form>
      {replies}
      {!log.length && <p>Send a byte to the program, as a sketch does with transact.</p>}
    </Section>
  )
}

const about: Record<LiveState['code'], string> = {
  same: 'Your latest changes run on the board.',
  changed: 'You changed the program. The board runs the one before.',
  broken: '',
  missing: 'The PIOC runs a program that is not in this project. Build and upload it first.',
}

/** The programs of the project, and the one on the board. */
export default function PiocPanel({
  programs,
  path,
  line,
  ...live
}: LiveProps & {
  programs: ProjectProgram[]
  /** The open file, and the line at the cursor. */
  path?: string
  line: number
}) {
  const [name, setName] = useState('')
  const here = programs.filter((program) => program.path === path)
  const program =
    here.find(({ lines }) => line >= lines[0] && line <= lines[1]) ??
    here[0] ??
    programs.find((program) => program.name === name) ??
    programs[0]
  // Stay with a program while other files are open.
  useEffect(() => setName(program?.name ?? ''), [program?.name])
  return (
    <div className="pioc-panel">
      <LivePanel {...live} />
      {program && (
        <div className="debug-view">
          <Assembly
            program={program}
            line={program.path === path ? line : undefined}
            go={live.go}
          />
        </div>
      )}
    </div>
  )
}

type LiveProps = {
  on: boolean
  setOn: (on: boolean) => void
  /** Whether the serial port is open. */
  serial: boolean
  connect: () => void
  live: ReturnType<typeof useLive>
  go: (location: Location) => void
}
/** Change the PIOC program on the board while the sketch runs. */
function LivePanel({
  on,
  setOn,
  serial,
  connect,
  live: { session, error, auto, setAuto, load },
  go,
}: LiveProps) {
  const state = useLiveState(session)
  if (!on)
    return (
      <div className="capture pin-capture">
        <p>Change the PIOC program on the board while your sketch runs, and watch its variables.</p>
        <p>This takes 2 KB of flash. Build and upload once after you add it.</p>
        <button className="primary tool" onClick={() => setOn(true)}>
          Add live changes
        </button>
      </div>
    )
  const remove = (
    <p>
      <button className="remove" onClick={() => setOn(false)}>
        Remove live changes
      </button>
    </p>
  )
  if (!serial || error)
    return (
      <div className="capture pin-capture">
        {error && serial ? (
          <p className="bad">{error}</p>
        ) : (
          <p>Connect the board after you upload this project.</p>
        )}
        {!serial && (
          <button className="primary tool" onClick={connect}>
            Connect
          </button>
        )}
        {remove}
      </div>
    )
  if (!session || !state)
    return (
      <div className="capture pin-capture">
        <p role="status">Asking the board…</p>
      </div>
    )
  const { program, code, problem } = state
  return (
    <div className="debug-view live">
      {!state.used ? (
        <p role="status">The sketch has not started the PIOC yet.</p>
      ) : (
        <>
          {program && (
            <button
              className="live-program"
              title={'Open ' + program.path}
              onClick={() => go({ path: program.path, line: program.lines[0], column: 1 })}
            >
              <i className={state.running ? 'on' : ''} />
              <strong>{program.name}</strong>
              <small>{state.running ? program.code.length + ' words' : 'stopped'}</small>
            </button>
          )}
          <p role="status">{problem ? undefined : about[code]}</p>
          {code === 'broken' && (
            <p>
              The board runs the last version that worked.{' '}
              <button
                className="link"
                onClick={() => {
                  const at = problem?.match(/:(\d+):(\d+)?/)
                  go({ path: program!.path, line: +(at?.[1] ?? 1), column: +(at?.[2] ?? 1) })
                }}
              >
                Show the mistake
              </button>
            </p>
          )}
          {code === 'changed' && problem && (
            <p className="crash">{problem} Build and upload to use this version.</p>
          )}
          {program && (
            <div className="live-load">
              <label>
                <input type="checkbox" checked={auto} onChange={(e) => setAuto(e.target.checked)} />
                Load changes as I type
              </label>
              {!auto && (
                <button
                  className="tool"
                  disabled={code !== 'changed' || !!problem}
                  onClick={() => void load(session)}
                >
                  Load
                </button>
              )}
            </div>
          )}
          {!!program?.shared.length && (
            <Section title="Shared variables">
              {program.shared.map((variable) => (
                <Variable key={program.path + variable.name} variable={variable} live={session} />
              ))}
            </Section>
          )}
          {!!program?.queues.length && (
            <Section title="Queues">
              {program.queues.map((queue) => (
                <Fill key={program.path + queue.name} queue={queue} live={session} />
              ))}
            </Section>
          )}
          <Section title="Pins">
            {state.levels.map((level, n) => (
              <div key={n} className="live-value">
                <span>IO{n}</span>
                <code>{level ? 'high' : 'low'}</code>
              </div>
            ))}
          </Section>
          <Commands live={session} />
        </>
      )}
      <p>The board goes back to the uploaded program when it restarts.</p>
      {remove}
    </div>
  )
}
