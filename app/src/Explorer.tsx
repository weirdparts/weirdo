import { useEffect, useRef, useState, type KeyboardEvent, type MouseEvent } from 'react'
import {
  BookText,
  ChevronRight,
  ChevronDown,
  ChevronsDownUp,
  CircuitBoard,
  FileCode2,
  FilePlus2,
  Folder,
  FolderOpen,
  Settings2,
} from 'lucide-react'
import { isSource, type Workspace } from './workspace'
import type { Diagnostic } from './build'
import ContextMenu, { type MenuAt } from './ContextMenu'
import { mac, shortcut } from './keys'
import type { Location } from './QuickOpen'
import { isHdl } from './verilog/files'
import Outline from './verilog/Outline'

export function FileIcon({ path }: { path: string }) {
  if (/\.(toml|lock|properties)$/.test(path)) return <Settings2 size={15} className="icon-config" />
  if (/\.(s?vh?|vhdl?|hex|mem)$/.test(path))
    return <CircuitBoard size={15} className="icon-circuit" />
  if (path.endsWith('.md')) return <BookText size={15} className="icon-config" />
  return (
    <FileCode2
      size={15}
      className={
        path.endsWith('.rs') ? 'icon-rust' : path.endsWith('.py') ? 'icon-python' : 'icon-code'
      }
    />
  )
}
export const nameOf = (path: string) => path.split('/').at(-1)!
export function dirty(ws: Workspace, path: string) {
  return !!ws.folder && ws.files[path] !== ws.baseline?.[path]
}
export type Editing = { dir: string; vhdl?: boolean } | { rename: string }

export default function Explorer({
  ws,
  path,
  problems,
  open,
  openSide,
  editing,
  edit,
  submit,
  example,
  editable,
  move,
  remove,
  duplicate,
  reveal,
  copied,
  go,
}: {
  ws: Workspace
  path?: string
  problems: Diagnostic[]
  open: (path: string, preview?: boolean) => void
  openSide: (path: string) => void
  editing?: Editing
  edit: (state?: Editing) => void
  submit: (name: string) => void
  example: string
  editable: (path: string) => boolean
  move: (file: string, to: string) => void
  remove: (path: string) => void
  duplicate: (path: string) => void
  reveal?: () => void
  copied: (path: string) => void
  go: (location: Location) => void
}) {
  const [closed, setClosed] = useState(['boards', '.cargo', 'libraries'])
  const [error, setError] = useState('')
  const [menu, setMenu] = useState<MenuAt>()
  const [target, setTarget] = useState<string>()
  const tree = useRef<HTMLDivElement>(null)
  const all = new Set([...Object.keys(ws.files), ...Object.keys(ws.native?.deferred ?? {})])
  const paths = [...all].sort()
  const editDir =
    editing && ('dir' in editing ? editing.dir : editing.rename.split('/').slice(0, -1).join('/'))
  const field = editing && ('dir' in editing ? 'new ' + editing.dir : 'rename ' + editing.rename)
  useEffect(() => {
    if (!path) return
    setClosed((old) => old.filter((d) => !path.startsWith(d + '/')))
  }, [path])
  useEffect(() => {
    if (!field) return
    setError('')
    setClosed((old) => old.filter((d) => d !== editDir && !editDir!.startsWith(d + '/')))
  }, [field])
  useEffect(() => {
    tree.current?.querySelector(field ? 'input' : '.chosen')?.scrollIntoView({ block: 'nearest' })
  }, [closed, path, field])

  function showMenu(event: MouseEvent, item?: string) {
    event.preventDefault()
    event.stopPropagation()
    const box = event.currentTarget.getBoundingClientRect()
    // Shift+F10 and the menu key report no pointer position.
    const x = event.clientX || box.left + 40
    const y = event.clientY || box.bottom
    setTarget(item)
    const isFile = item !== undefined && all.has(item)
    if (!isFile) {
      const dir = item && isSource(item + '/') ? item : 'src'
      return setMenu({
        x,
        y,
        items: [
          { label: 'New file…', run: () => edit({ dir }) },
          { label: 'Collapse all folders', run: collapse },
          ...(reveal ? [{ label: 'Reveal project folder', run: reveal }] : []),
        ],
      })
    }
    const locked = !editable(item)
    setMenu({
      x,
      y,
      items: [
        { label: 'Open', run: () => open(item) },
        { label: 'Open to the side', run: () => openSide(item) },
        'separator',
        {
          label: 'Rename…',
          keys: 'F2',
          disabled: locked,
          run: () => edit({ rename: item }),
        },
        {
          label: 'Duplicate',
          disabled: !isSource(item),
          run: () => duplicate(item),
        },
        {
          label: 'Copy path',
          run: () => void navigator.clipboard.writeText(item).then(() => copied(item)),
        },
        ...(reveal ? [{ label: 'Reveal project folder', run: reveal }] : []),
        'separator',
        {
          label: 'Delete',
          keys: mac ? '⌘⌫' : 'Delete',
          disabled: locked,
          danger: true,
          run: () => remove(item),
        },
      ],
    })
  }
  function collapse() {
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
  function keys(event: KeyboardEvent<HTMLDivElement>) {
    if (!(event.target instanceof HTMLButtonElement)) return
    const row = event.target
    const buttons = Array.from(event.currentTarget.querySelectorAll('button'))
    const index = buttons.indexOf(row)
    const item = row.dataset.path
    const parent = item?.split('/').slice(0, -1).join('/')
    const file = item && editable(item) ? item : undefined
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
      case 'F2':
        if (file) edit({ rename: file })
        break
      case 'Delete':
        if (file) remove(file)
        break
      case 'Backspace':
        if (!event.metaKey) return
        if (file) remove(file)
        break
      default:
        return
    }
    event.preventDefault()
  }
  function input(value: string) {
    return (
      <div className="inline-file" key={field}>
        <input
          aria-label="Filename"
          autoFocus
          defaultValue={value}
          onFocus={(e) => {
            const dot = value.lastIndexOf('.')
            e.target.setSelectionRange(0, dot > 0 && editing && 'rename' in editing ? dot : -1)
          }}
          aria-invalid={!!error}
          onChange={() => setError('')}
          onBlur={() => edit()}
          onKeyDown={(e) => {
            if (e.nativeEvent.isComposing) return
            if (e.key === 'Escape') {
              e.stopPropagation()
              edit()
            }
            if (e.key === 'Enter') {
              e.preventDefault()
              try {
                submit(e.currentTarget.value.trim())
              } catch (err) {
                setError((err as Error).message)
              }
            }
          }}
        />
        {error && <p role="alert">{error}</p>}
      </div>
    )
  }
  function entries(prefix: string): React.ReactNode {
    const children = new Set(
      paths
        .filter((p) => p.startsWith(prefix))
        .map((p) => prefix + p.slice(prefix.length).split('/')[0]),
    )
    if (!prefix && editing && 'dir' in editing) children.add(editing.dir.split('/')[0])
    const dirs = [...children].filter((p) => !all.has(p)).sort()
    const files = [...children].filter((p) => all.has(p))
    return (
      <>
        {dirs.map((dir) => {
          const folded = closed.includes(dir)
          return (
            <div key={dir}>
              <button
                data-path={dir}
                onContextMenu={(e) => showMenu(e, dir)}
                onDragOver={(e) => {
                  if (
                    isSource(dir + '/') &&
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
                className={'dir ' + (menu && target === dir ? 'targeted' : '')}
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
        {editing && 'dir' in editing && prefix === editing.dir + '/' && input(example)}
        {files.map((file) => {
          if (editing && 'rename' in editing && editing.rename === file) return input(nameOf(file))
          const found = problems.filter((p) => p.path === file)
          const errors = found.filter((p) => p.severity !== 'warning').length
          return (
            <button
              key={file}
              data-path={file}
              draggable={editable(file)}
              onDragStart={(e) => e.dataTransfer.setData('application/x-weirdo-file', file)}
              onContextMenu={(e) => showMenu(e, file)}
              title={file}
              aria-current={path === file ? 'page' : undefined}
              className={
                'tree-file ' +
                (path === file ? 'chosen ' : '') +
                (menu && target === file ? 'targeted ' : '') +
                (errors ? 'failure' : found.length ? 'warning' : '')
              }
              onClick={(e) => open(file, e.detail === 1)}
            >
              <FileIcon path={file} />
              <span className="truncate">{nameOf(file)}</span>
              {dirty(ws, file) && <small title="Not saved to the folder">●</small>}
              {!!found.length && <small>{found.length}</small>}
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
        <button
          title="New source file"
          aria-keyshortcuts={shortcut('Mod+Alt+N')}
          onClick={() => edit({ dir: 'src' })}
        >
          <FilePlus2 size={16} />
        </button>
        <button title="Collapse folders" onClick={collapse}>
          <ChevronsDownUp size={16} />
        </button>
      </div>
      <div className="tree" ref={tree} onKeyDown={keys} onContextMenu={(e) => showMenu(e)}>
        {entries('')}
      </div>
      {path && isHdl(path) && Object.hasOwn(ws.files, path) && (
        <Outline path={path} text={ws.files[path]} go={go} />
      )}
      {menu && <ContextMenu {...menu} close={() => setMenu(undefined)} />}
    </>
  )
}
