import type { Comparison } from './Diff'
import { FileIcon, nameOf } from './Explorer'
import { isSource, validFile, type Files, type Workspace } from './workspace'

const relative = new Intl.RelativeTimeFormat(undefined, { numeric: 'auto' })
export function ago(time: number) {
  const seconds = (time - Date.now()) / 1000
  for (const [unit, size] of [
    ['day', 86400],
    ['hour', 3600],
    ['minute', 60],
  ] as const)
    if (Math.abs(seconds) >= size) return relative.format(Math.round(seconds / size), unit)
  return 'just now'
}

export default function History({
  ws,
  main,
  compare,
  restore,
}: {
  ws: Workspace
  main: string
  compare: (value: Comparison) => void
  restore: (edits: Files, remove: string[]) => void
}) {
  return (
    <div className="view">
      <p>
        Weirdo keeps up to 30 earlier versions of your source. Select a file to compare it with the
        current draft.
      </p>
      {!ws.history?.length && <p>Earlier versions appear here after your first edit.</p>}
      {ws.history?.map((snapshot) => {
        const edits = Object.fromEntries(
          Object.entries(snapshot.files).filter(([k, v]) => v !== ws.files[k]),
        )
        const remove = Object.keys(ws.files).filter((k) => !(k in snapshot.files))
        const paths = [...Object.keys(edits), ...remove]
        const when = new Date(snapshot.saved)
        return (
          <details key={snapshot.revision} className="history-entry">
            <summary title={when.toLocaleString()}>
              <span>{ago(snapshot.saved)}</span>
              <small>
                {paths.length ? paths.length + (paths.length === 1 ? ' file' : ' files') : 'Same'}
              </small>
            </summary>
            <time dateTime={when.toISOString()}>{when.toLocaleString()}</time>
            {paths.map((path) => (
              <button
                key={path}
                className="change"
                title={'Compare ' + path}
                onClick={() =>
                  compare({
                    title: nameOf(path) + ' (' + ago(snapshot.saved) + ')',
                    path,
                    before: snapshot.files[path] ?? '',
                    after: ws.files[path] ?? '',
                  })
                }
              >
                <FileIcon path={path} />
                <span className="truncate">{path}</span>
              </button>
            ))}
            <button
              className="tool"
              disabled={
                !paths.length ||
                remove.some((k) => !isSource(k) || k === main) ||
                Object.keys(edits).some((k) => !validFile(ws.profile.runtime, k))
              }
              onClick={() => restore(edits, remove)}
            >
              Restore draft
            </button>
          </details>
        )
      })}
    </div>
  )
}
