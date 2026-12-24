import { useEffect, useState } from 'react'
import { ArrowDownToLine, ArrowUpFromLine, GitBranch, Minus, Plus, RefreshCw } from 'lucide-react'
import { command } from './bridge'
import { parseStatus, type Change, type Status } from './gitStatus'
import type { Workspace } from '../workspace'
import type { Comparison } from '../Diff'
import { ChangeRow } from '../ChangeRow'
import { nameOf } from '../Explorer'

const letter = (code: string) => (code === 'D' ? 'D' : code === 'A' || code === '?' ? 'A' : 'M')

export default function Git({
  ws,
  ready,
  compare,
}: {
  ws: Workspace
  ready: () => Promise<void>
  compare: (value: Comparison) => void
}) {
  const [status, setStatus] = useState<Status>()
  const [missing, setMissing] = useState(false)
  const [branch, setBranch] = useState('')
  const [message, setMessage] = useState('')
  const [info, setInfo] = useState('')
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const call = (operation: string, value = '') =>
    command<string>('git_action', { id: ws.id, operation, value })
  async function run(fn: () => Promise<string | void>) {
    setBusy(true)
    setError('')
    setInfo('')
    try {
      await ready()
      setInfo((await fn())?.trim() ?? '')
      setStatus(parseStatus(await call('status')))
      setMissing(false)
    } catch (e) {
      const text = (e as Error).message
      if (/not a git repository/i.test(text)) {
        setMissing(true)
        setStatus(undefined)
      } else setError(text)
    } finally {
      setBusy(false)
    }
  }
  const trusted = ws.native?.trusted
  useEffect(() => {
    if (trusted) void run(async () => {})
  }, [ws.id, trusted])
  async function diff({ path, index, tree }: Change, staged: boolean) {
    setError('')
    try {
      const created = staged ? index === 'A' : index === '?'
      const removed = (staged ? index : tree) === 'D'
      const before = created ? '' : await call(staged ? 'head' : 'index', path)
      const after = removed
        ? ''
        : staged
          ? await call('index', path)
          : (ws.files[path] ?? (await command<string>('source_file', { id: ws.id, name: path })))
      compare({ title: nameOf(path) + (staged ? ' (staged)' : ' (changes)'), path, before, after })
    } catch (e) {
      setError((e as Error).message)
    }
  }
  if (!trusted)
    return (
      <section className="source-control">
        <h3>Source control</h3>
        <p>Select Trust project above to use Git in this folder.</p>
      </section>
    )
  const staged = status?.changes.filter((c) => ![' ', '?'].includes(c.index)) ?? []
  const edited = status?.changes.filter((c) => c.tree !== ' ') ?? []
  return (
    <section className="source-control">
      <div className="group">
        <h3>Source control</h3>
        <button title="Refresh" disabled={busy} onClick={() => void run(async () => {})}>
          <RefreshCw size={14} className={busy ? 'animate-spin' : ''} />
        </button>
      </div>
      {missing && (
        <>
          <p>This folder has no Git history yet.</p>
          <button
            className="tool primary"
            disabled={busy}
            onClick={() => void run(() => call('init'))}
          >
            Initialize repository
          </button>
        </>
      )}
      {status && (
        <fieldset disabled={busy}>
          <p className="branch">
            <GitBranch size={14} />
            <span>
              {status.branch}
              {status.tracking && ' · ' + status.tracking}
            </span>
          </p>
          <div className="flex gap-2 flex-wrap">
            <button className="tool" onClick={() => void run(() => call('fetch'))}>
              Fetch
            </button>
            <button className="tool" onClick={() => void run(() => call('pull'))}>
              <ArrowDownToLine size={14} /> Pull
            </button>
            <button className="tool" onClick={() => void run(() => call('push'))}>
              <ArrowUpFromLine size={14} /> Push
            </button>
          </div>
          <form
            onSubmit={(event) => {
              event.preventDefault()
              void run(async () => {
                const result = await call('commit', message)
                setMessage('')
                return result.split('\n')[0]
              })
            }}
          >
            <input
              value={message}
              placeholder="Commit message"
              aria-label="Commit message"
              onChange={(e) => setMessage(e.target.value)}
            />
            <button className="tool primary" disabled={!message.trim() || !staged.length}>
              Commit staged
            </button>
          </form>
          {(
            [
              ['Staged', staged, 'unstage'],
              ['Changes', edited, 'stage'],
            ] as const
          ).map(([label, items, operation]) => (
            <div key={label}>
              <div className="group">
                <h3>
                  {label} ({items.length})
                </h3>
                {items.length > 1 && (
                  <button
                    title={operation === 'stage' ? 'Stage all changes' : 'Unstage all'}
                    onClick={() => void run(() => call(operation, '.'))}
                  >
                    {operation === 'stage' ? <Plus size={15} /> : <Minus size={15} />}
                  </button>
                )}
              </div>
              {!items.length && (
                <p>{label === 'Staged' ? 'Stage a file to include it.' : 'No changes.'}</p>
              )}
              {items.map((change) => (
                <ChangeRow
                  key={change.path}
                  path={change.path}
                  status={letter(label === 'Staged' ? change.index : change.tree)}
                  staged={label === 'Staged'}
                  open={() => void diff(change, label === 'Staged')}
                  toggle={() => void run(() => call(operation, change.path))}
                />
              ))}
            </div>
          ))}
          <details>
            <summary>New branch</summary>
            <form
              onSubmit={(event) => {
                event.preventDefault()
                void run(async () => {
                  await call('branch', branch)
                  setBranch('')
                })
              }}
            >
              <input
                value={branch}
                placeholder="Branch name"
                aria-label="New branch name"
                onChange={(e) => setBranch(e.target.value)}
              />
              <button className="tool" disabled={!branch.trim()}>
                Create and switch
              </button>
            </form>
          </details>
        </fieldset>
      )}
      {info && <pre role="status">{info}</pre>}
      {error && (
        <p role="alert" className="failure">
          {error}
        </p>
      )}
    </section>
  )
}
