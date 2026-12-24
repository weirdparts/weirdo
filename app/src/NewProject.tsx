import { desktop } from './desktop/bridge'
import { useState } from 'react'
import { Check, FolderPlus, LoaderCircle } from 'lucide-react'
import { available, starterBoards, runtimes, type Runtime, type Target } from './boards'

export type Starter = { target: Target; runtime: Runtime }

function defaultName(target: Target, runtime: Runtime) {
  return target + '-' + (runtime === 'arduino' ? 'blink' : runtime)
}

export default function NewProject({
  initial,
  create,
  cancel,
  busy,
}: {
  initial: Starter
  create: (
    name: string,
    target: Target,
    runtime: Runtime,
    persistent?: boolean,
    chooseParent?: boolean,
  ) => Promise<void>
  cancel: () => void
  busy: boolean
}) {
  const [target, setTarget] = useState(initial.target)
  const [runtime, setRuntime] = useState(initial.runtime)
  const [persistent, setPersistent] = useState(false)
  const bare = target === 'diretta' && runtime === 'rust'
  const [chooseParent, pick] = useState(false)
  const [name, setName] = useState<string>()
  const [error, setError] = useState('')
  const [pending, setPending] = useState(false)
  const project = name ?? defaultName(target, runtime)
  return (
    <form
      className="new-project"
      aria-label="New project"
      onSubmit={async (e) => {
        e.preventDefault()
        if (pending || busy) return
        if (!project.trim() || /[/\\]/.test(project))
          return setError('Enter a project name without slashes.')
        setError('')
        setPending(true)
        try {
          await create(project.trim(), target, runtime, bare && persistent, chooseParent)
        } catch (err) {
          setError((err as Error).message)
        } finally {
          setPending(false)
        }
      }}
    >
      <fieldset disabled={pending || busy}>
        <h2>New project</h2>
        {desktop && (
          <label>
            Location
            <select
              value={chooseParent ? 'pick' : 'default'}
              onChange={(e) => pick(e.target.value === 'pick')}
            >
              <option value="default">Default projects folder</option>
              <option value="pick">Choose a folder when creating…</option>
            </select>
          </label>
        )}
        <label>
          Project name
          <input
            autoFocus
            spellCheck={false}
            onFocus={(e) => e.target.select()}
            value={project}
            onChange={(e) => setName(e.target.value)}
          />
        </label>
        <fieldset className="board-options">
          <legend>Board</legend>
          {starterBoards.map((b) => (
            <label key={b.id}>
              <input
                type="radio"
                className="sr-only"
                name="board"
                value={b.id}
                checked={b.id === target}
                aria-label={b.name}
                onChange={() => {
                  setTarget(b.id)
                  const choices = available(b.id)
                  if (!choices.includes(runtime)) setRuntime(choices[0])
                }}
              />
              <img src={b.picture} alt="" />
              <span>
                <b>{b.name}</b>
                {b.chip}
              </span>
              {b.id === target && <Check size={16} />}
            </label>
          ))}
        </fieldset>
        <fieldset className="runtime-options">
          <legend>Runtime</legend>
          {available(target).map((key) => {
            const option = runtimes[key]
            return (
              <label key={key}>
                <input
                  type="radio"
                  name="runtime"
                  value={key}
                  aria-label={option.label}
                  checked={runtime === key}
                  onChange={() => setRuntime(key)}
                />
                <span>
                  <b>{option.label}</b>
                  {option.description}
                </span>
                {!desktop && option.cargo && <small>Experimental in the browser</small>}
              </label>
            )
          })}
        </fieldset>
        {bare && (
          <label className="check">
            <input
              type="checkbox"
              checked={persistent}
              onChange={(e) => setPersistent(e.target.checked)}
            />
            Build for flash · keep the program after reset
          </label>
        )}
        <p aria-live="polite">
          {desktop
            ? 'Weirdo creates a folder with the starter source, ready to build.'
            : runtimes[runtime].cargo
              ? 'Build the starter in your browser. Export for additional HAL APIs or crates.'
              : 'Build and upload from this browser.'}{' '}
          Your current project stays in Recent projects.
        </p>
        {error && (
          <p className="failure" role="alert">
            {error}
          </p>
        )}
        <div className="flex gap-3">
          <button className="tool primary">
            {pending ? (
              <LoaderCircle size={15} className="animate-spin" />
            ) : (
              <FolderPlus size={15} />
            )}
            Create
          </button>
          <button type="button" className="tool" onClick={cancel}>
            Cancel
          </button>
        </div>
      </fieldset>
    </form>
  )
}
