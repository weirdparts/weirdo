import { useEffect, useRef, useState } from 'react'
import * as monaco from 'monaco-editor/editor'
import { command, type Scan } from './bridge'
import type { Workspace, Files } from '../workspace'

function Compare({ original, modified }: { original: string; modified: string }) {
  const node = useRef<HTMLDivElement>(null)
  useEffect(() => {
    const disk = monaco.editor.createModel(original)
    const draft = monaco.editor.createModel(modified)
    const viewer = monaco.editor.createDiffEditor(node.current!, {
      automaticLayout: true,
      readOnly: true,
      renderSideBySide: true,
      minimap: { enabled: false },
    })
    viewer.setModel({ original: disk, modified: draft })
    return () => {
      viewer.dispose()
      disk.dispose()
      draft.dispose()
    }
  }, [original, modified])
  return <div ref={node} className="min-h-0 flex-1" />
}
export default function Conflict({
  ws,
  finish,
}: {
  ws: Workspace
  finish: (result: Scan) => void
}) {
  const [scan, setScan] = useState<Scan>()
  const [error, setError] = useState('')
  const [index, select] = useState(0)
  const [choices, pick] = useState<Record<string, boolean>>({})
  const [busy, setBusy] = useState(false)
  async function load() {
    setError('')
    select(0)
    pick({})
    try {
      setScan(
        await command<Scan>('disk_files', {
          id: ws.id,
          loaded: [...new Set([...Object.keys(ws.files), ...Object.keys(ws.baseline ?? {})])],
        }),
      )
    } catch (e) {
      setError(String(e))
    }
  }
  useEffect(() => {
    void load()
  }, [ws.id, ws.revision])
  const disk = scan?.files ?? {}
  const base = ws.baseline ?? {}
  const paths = [
    ...new Set([...Object.keys(ws.files), ...Object.keys(base), ...Object.keys(disk)]),
  ].filter((p) => ws.files[p] !== disk[p])
  const path = paths[index]
  const keep = (p: string) => choices[p] ?? base[p] === disk[p]
  async function apply() {
    setBusy(true)
    try {
      const files: Files = { ...disk }
      for (const p of paths)
        if (keep(p)) {
          if (Object.hasOwn(ws.files, p)) files[p] = ws.files[p]
          else delete files[p]
        }
      await command('save_project', { id: ws.id, base: disk, files })
      finish(await command<Scan>('disk_files', { id: ws.id, loaded: Object.keys(files) }))
    } catch (e) {
      setError(String(e))
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="disk-review" aria-label="Review file conflicts">
      <div className="flex gap-3 items-center flex-wrap p-2">
        <strong>Review disk changes</strong>
        {path && (
          <>
            <select
              aria-label="Changed file"
              value={index}
              onChange={(e) => select(Number(e.target.value))}
            >
              {paths.map((p, i) => (
                <option value={i} key={p}>
                  {p} · {keep(p) ? 'Editor' : 'Disk'}
                </option>
              ))}
            </select>
            <button aria-pressed={!keep(path)} onClick={() => pick({ ...choices, [path]: false })}>
              Use disk
            </button>
            <button aria-pressed={keep(path)} onClick={() => pick({ ...choices, [path]: true })}>
              Keep editor
            </button>
          </>
        )}
        <button disabled={busy} onClick={() => void load()}>
          Reload changes
        </button>
        <button
          className="primary"
          disabled={busy || !scan || !!error}
          onClick={() => void apply()}
        >
          Apply choices
        </button>
      </div>
      {error && <p role="alert">{error}</p>}
      {path && (
        <>
          <div className="grid grid-cols-2 px-3">
            <span>Disk {disk[path] === undefined ? '(deleted)' : ''}</span>
            <span>Editor {ws.files[path] === undefined ? '(deleted)' : ''}</span>
          </div>
          <Compare original={disk[path] ?? ''} modified={ws.files[path] ?? ''} />
        </>
      )}
      <p className="px-3">
        When both copies changed, the disk copy is selected by default. Your draft stays in Local
        History.
      </p>
    </div>
  )
}
