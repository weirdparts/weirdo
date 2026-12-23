import { useEffect, useRef, useState, type KeyboardEvent } from 'react'
import {
  ChevronRight,
  ChevronDown,
  ChevronsDownUp,
  FileCode2,
  FilePlus2,
  Folder,
  FolderOpen,
  Settings2,
} from 'lucide-react'
import type { Workspace } from './workspace'
import type { Diagnostic } from './build'

export function FileIcon({ path }: { path: string }) {
  return path.endsWith('.toml') || path.endsWith('.lock') ? (
    <Settings2 size={15} color="#907046" />
  ) : (
    <FileCode2 size={15} color={path.endsWith('.rs') ? '#b46135' : '#387b99'} />
  )
}
export const nameOf = (path: string) => path.split('/').at(-1)!
export function dirty(ws: Workspace, path: string) {
  return !!ws.folder && ws.files[path] !== ws.baseline?.[path]
}

export default function Explorer({
  ws,
  path,
  problems,
  open,
  adding,
  add,
  cancel,
  create,
  example,
  move,
}: {
  ws: Workspace
  path?: string
  problems: Diagnostic[]
  open: (path: string, preview?: boolean) => void
  adding: boolean
  add: () => void
  cancel: () => void
  create: (name: string) => void
  example: string
  move: (file: string, to: string) => void
}) {
  const [closed, setClosed] = useState(['boards', '.cargo', 'libraries'])
  const [error, setError] = useState('')
  const tree = useRef<HTMLDivElement>(null)
  const all = new Set([...Object.keys(ws.files), ...Object.keys(ws.native?.deferred ?? {})])
  const paths = [...all].sort()
  useEffect(() => {
    if (!path) return
    setClosed((old) => old.filter((d) => !path.startsWith(d + '/')))
  }, [path])
  useEffect(() => {
    if (!adding) return
    setError('')
    setClosed((old) => old.filter((d) => d !== 'src'))
  }, [adding])
  useEffect(() => {
    tree.current?.querySelector(adding ? 'input' : '.chosen')?.scrollIntoView({ block: 'nearest' })
  }, [closed, path, adding])
  function keys(event: KeyboardEvent<HTMLDivElement>) {
    if (!(event.target instanceof HTMLButtonElement)) return
    const row = event.target
    const buttons = Array.from(event.currentTarget.querySelectorAll('button'))
    const index = buttons.indexOf(row)
    const parent = row.dataset.path?.split('/').slice(0, -1).join('/')
    switch (event.key) {
      case 'ArrowDown':
        buttons[index + 1]?.focus()
        break
      case 'ArrowUp':
        buttons[index - 1]?.focus()
        break
      case 'Home':
        buttons[0]?.focus()
        break
      case 'End':
        buttons.at(-1)?.focus()
        break
      case 'ArrowRight':
        if (row.ariaExpanded === 'false') row.click()
        else if (row.ariaExpanded === 'true') buttons[index + 1]?.focus()
        break
      case 'ArrowLeft':
        if (row.ariaExpanded === 'true') row.click()
        else buttons.find((b) => b.dataset.path === parent)?.focus()
        break
      default:
        return
    }
    event.preventDefault()
  }
  function entries(prefix: string): React.ReactNode {
    const children = new Set(
      paths
        .filter((p) => p.startsWith(prefix))
        .map((p) => prefix + p.slice(prefix.length).split('/')[0]),
    )
    const dirs = [...children].filter((p) => !all.has(p))
    const files = [...children].filter((p) => all.has(p))
    return (
      <>
        {dirs.map((dir) => {
          const folded = closed.includes(dir)
          return (
            <div key={dir}>
              <button
                data-path={dir}
                onDragOver={(e) => {
                  if (
                    dir.startsWith('src') &&
                    e.dataTransfer.types.includes('application/x-weirdo-file')
                  )
                    e.preventDefault()
                }}
                onDrop={(e) => {
                  const file = e.dataTransfer.getData('application/x-weirdo-file')
                  if (file) {
                    e.preventDefault()
                    move(file, dir + '/' + nameOf(file))
                  }
                }}
                className="dir"
                aria-expanded={!folded}
                onClick={() =>
                  setClosed(folded ? closed.filter((d) => d !== dir) : [...closed, dir])
                }
              >
                {folded ? (
                  <>
                    <ChevronRight size={14} />
                    <Folder size={15} />
                  </>
                ) : (
                  <>
                    <ChevronDown size={14} />
                    <FolderOpen size={15} />
                  </>
                )}
                <span className="truncate">{nameOf(dir)}</span>
              </button>
              {!folded && <div className="nested">{entries(dir + '/')}</div>}
            </div>
          )
        })}
        {prefix === 'src/' && adding && (
          <div className="inline-file">
            <input
              aria-label="Filename"
              autoFocus
              defaultValue={example}
              onFocus={(e) => e.target.select()}
              aria-invalid={!!error}
              onChange={() => setError('')}
              onBlur={cancel}
              onKeyDown={(e) => {
                if (e.nativeEvent.isComposing) return
                if (e.key === 'Escape') {
                  e.stopPropagation()
                  cancel()
                }
                if (e.key === 'Enter') {
                  e.preventDefault()
                  try {
                    create(e.currentTarget.value.trim())
                  } catch (err) {
                    setError((err as Error).message)
                  }
                }
              }}
            />
            {error && <p role="alert">{error}</p>}
          </div>
        )}
        {files.map((file) => {
          const errors = problems.filter((p) => p.path === file).length
          return (
            <button
              key={file}
              data-path={file}
              draggable={file.startsWith('src/')}
              onDragStart={(e) => e.dataTransfer.setData('application/x-weirdo-file', file)}
              title={file}
              aria-current={path === file ? 'page' : undefined}
              className={
                'tree-file ' + (path === file ? 'chosen ' : '') + (errors ? 'failure' : '')
              }
              onClick={(e) => open(file, e.detail === 1)}
            >
              <FileIcon path={file} />
              <span className="truncate">{nameOf(file)}</span>
              {dirty(ws, file) && <small title="Unsaved on disk">●</small>}
              {!!errors && <small>{errors}</small>}
            </button>
          )
        })}
      </>
    )
  }
  return (
    <>
      <div className="row">
        <h3>Explorer</h3>
        <button title="New source file" onClick={add}>
          <FilePlus2 size={16} />
        </button>
        <button
          title="Collapse folders"
          onClick={() =>
            setClosed(
              paths.flatMap((p) =>
                p
                  .split('/')
                  .slice(0, -1)
                  .map((_, i) =>
                    p
                      .split('/')
                      .slice(0, i + 1)
                      .join('/'),
                  ),
              ),
            )
          }
        >
          <ChevronsDownUp size={16} />
        </button>
      </div>
      <div className="tree" ref={tree} onKeyDown={keys}>
        {entries('')}
      </div>
    </>
  )
}
