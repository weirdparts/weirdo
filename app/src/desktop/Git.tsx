import { useEffect, useState } from 'react'
import { command } from './bridge'
import type { Workspace } from '../workspace'
export default function Git({ ws, ready }: { ws: Workspace; ready: () => Promise<void> }) {
  const [branch, setBranch] = useState('')
  const [rows, setRows] = useState<string[]>([]),
    [message, set] = useState(''),
    [info, show] = useState(''),
    [busy, wait] = useState(false)
  async function act(operation = 'status', value = '') {
    wait(true)
    try {
      await ready()
      const call = (op: string, arg = '') =>
        command<string>('git_action', { id: ws.id, operation: op, value: arg })
      if (operation !== 'status') {
        show(await call(operation, value))
        if (operation === 'commit') set('')
        if (operation === 'branch') setBranch('')
      }
      setRows((await call('status')).split('\0').filter((s) => s.length > 2))
    } catch (e) {
      show(String(e))
    } finally {
      wait(false)
    }
  }
  useEffect(() => {
    void act()
  }, [ws.id, ws.native?.trusted])
  return (
    <section className="source-control">
      <h3>Source control</h3>
      <fieldset disabled={busy}>
        <div className="flex gap-2 flex-wrap">
          {['init', 'status', 'fetch', 'pull', 'push'].map((op) => (
            <button key={op} onClick={() => act(op)}>
              {op === 'status'
                ? 'Refresh'
                : op === 'init'
                  ? 'Initialize'
                  : op[0].toUpperCase() + op.slice(1)}
            </button>
          ))}
        </div>
        {rows.map((r) => {
          const path = r.slice(3),
            staged = ![' ', '?'].includes(r[0])
          return (
            <div key={path} className="flex items-center gap-1">
              <button
                className="truncate grow"
                title={path}
                onClick={() => act(staged ? 'staged' : 'diff', path)}
              >
                {r}
              </button>
              {staged && <button onClick={() => act('unstage', path)}>Unstage</button>}
              {r[1] !== ' ' && <button onClick={() => act('stage', path)}>Stage</button>}
            </div>
          )
        })}
        <form
          className="flex gap-1"
          onSubmit={(event) => {
            event.preventDefault()
            void act('branch', branch)
          }}
        >
          <input
            value={branch}
            placeholder="New branch name"
            aria-label="New branch name"
            onChange={(e) => setBranch(e.target.value)}
          />
          <button disabled={!branch.trim()}>Create branch</button>
        </form>
        <input value={message} placeholder="Commit message" onChange={(e) => set(e.target.value)} />
        <button disabled={!message.trim()} onClick={() => act('commit', message)}>
          Commit staged
        </button>
      </fieldset>
      <pre className="whitespace-pre-wrap break-all">{info}</pre>
    </section>
  )
}
