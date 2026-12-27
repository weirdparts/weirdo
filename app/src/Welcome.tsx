import { DesktopDownloads } from './DesktopLink'
import ContextMenu, { type MenuAt } from './ContextMenu'
import { Confirm, RenameProject } from './Dialog'
import { ago } from './History'
import { nameOf } from './Explorer'
import { notify, notifyError } from './toasts'
import Updates from './desktop/Updates'
import { useEffect, useRef, useState } from 'react'
import { useNavigate, Link } from '@tanstack/react-router'
import { useQuery } from '@tanstack/react-query'
import {
  ArrowRight,
  ArrowUpRight,
  BookOpen,
  Ellipsis,
  FileArchive,
  FolderOpen,
  GitBranch,
  HardDrive,
  Monitor,
} from 'lucide-react'
import { boards, starterBoards, available, runtimes, type Target, type Runtime } from './boards'
import { desktop, command, openDocs, menuActions } from './desktop/bridge'
import {
  changed,
  create,
  createStarter,
  recent,
  desktopProject,
  exportZip,
  importZip,
  OldSdk,
  removeProject,
  renameProject,
  type Workspace,
} from './workspace'
import { ColorModeSelect } from './ColorMode'
import { isWaves } from './simulation/open'

function starterDescription(target: Target, runtime: Runtime) {
  const logica = target === 'logica'
  switch (runtime) {
    case 'arduino':
      return logica ? 'Blink D1 in C++' : 'Blink D2 in C++'
    case 'rust':
      return logica ? 'Echo USB messages' : 'Initialize the board'
    case 'embassy':
      return logica ? 'Async Rust USB echo' : 'Blink and echo in async Rust'
    case 'micropython':
      return 'Blink D2 three times in Python'
  }
}

export default function Welcome() {
  const [custom, setCustom] = useState('logica')
  const [customName, nameCustom] = useState('custom-board')
  const [location, pick] = useState(false)
  const [notice, note] = useState('')
  const [expanded, setExpanded] = useState(false)
  useEffect(() => {
    document.title = 'Weirdo'
    if (desktop) void command('window_title', { title: 'Weirdo' })
  }, [])
  const navigate = useNavigate()
  const projects = useQuery({ queryKey: ['projects'], queryFn: recent })
  const [clone, setClone] = useState(false),
    [url, setUrl] = useState('')
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
  const [updating, setUpdating] = useState(false)
  const [menu, setMenu] = useState<MenuAt>()
  const [renaming, setRenaming] = useState<Workspace>()
  const [removing, setRemoving] = useState<Workspace>()
  const [filter, setFilter] = useState('')
  const [dropping, setDropping] = useState(false)
  const picker = useRef<HTMLInputElement>(null)
  async function manage(fn: () => Promise<void>) {
    try {
      await fn()
      await projects.refetch()
    } catch (e) {
      notifyError(e)
    }
  }
  async function load(file: File, updateSdk = false) {
    if (isWaves(file.name)) return setError('Open a project first, then drop the waves there.')
    setError('')
    setBusy(true)
    try {
      const { ws, skipped } = await importZip(file, updateSdk)
      await navigate({ to: '/w/$id', params: { id: ws.id } })
      if (skipped.length)
        notify('Skipped files the browser cannot edit: ' + skipped.slice(0, 5).join(', '))
    } catch (e) {
      if (e instanceof OldSdk)
        notify(e.message, { label: 'Update SDK', run: () => void load(file, true) }, true)
      else setError((e as Error).message)
    } finally {
      setBusy(false)
    }
  }
  function projectMenu(event: React.MouseEvent, ws: Workspace) {
    const box = event.currentTarget.getBoundingClientRect()
    setMenu({
      x: box.right - 180,
      y: box.bottom + 4,
      items: [
        { label: 'Open', run: () => void navigate({ to: '/w/$id', params: { id: ws.id } }) },
        ...(desktop
          ? []
          : [
              { label: 'Rename…', run: () => setRenaming(ws) },
              { label: 'Export ZIP', run: () => void manage(() => exportZip(ws)) },
            ]),
        'separator',
        {
          label: desktop ? 'Remove from list' : 'Delete…',
          danger: true,
          run: () => (desktop ? void manage(() => removeProject(ws.id)) : setRemoving(ws)),
        },
      ],
    })
  }
  async function start(target: Target, runtime: Runtime, from?: 'folder' | 'git' | 'zip') {
    setError('')
    setBusy(true)
    try {
      if (desktop && from) {
        const ws = await desktopProject(
          from === 'folder' ? {} : from === 'zip' ? { importZip: true } : { cloneUrl: url },
        )
        await navigate({ to: '/w/$id', params: { id: ws.id } })
        return
      }
      const dir = from === 'folder' ? await window.showDirectoryPicker() : undefined
      const previous = from === 'git' ? projects.data?.[0] : undefined
      const project =
        previous ??
        (desktop && location
          ? await desktopProject({
              starter: [
                target + '-' + (runtime === 'arduino' ? 'blink' : runtime),
                target,
                runtime,
              ],
              chooseParent: true,
            })
          : dir
            ? await create(dir.name, dir)
            : await createStarter(target, runtime))
      await navigate({
        to: '/w/$id',
        params: { id: project.id },
        hash: from === 'git' ? 'github' : '',
      })
    } catch (e) {
      if ((e as Error).name !== 'AbortError') setError((e as Error).message)
    } finally {
      setBusy(false)
    }
  }
  async function utility(action: string) {
    setBusy(true)
    setError('')
    note(action === 'identify_aria' ? 'Hold BOOT while connecting Aria. Checking for CH572…' : '')
    try {
      note(await command<string>(action))
    } catch (e) {
      setError(String(e))
    } finally {
      setBusy(false)
    }
  }
  useEffect(() => {
    if (desktop)
      return menuActions((name) => {
        if (busy || updating || name === 'updates' || name === 'welcome') return
        if (name === 'open') void start('logica', 'arduino', 'folder')
        else if (name === 'install') void utility('install_cli')
        else if (name === 'new')
          document.querySelector<HTMLElement>('[aria-label="Logica Rust"]')?.focus()
        else note('Open a project first.')
      })
  })
  const list = projects.data ?? []
  const found = list.filter((ws) => ws.name.toLowerCase().includes(filter.trim().toLowerCase()))
  const limit = 5
  const canOpenFolder = desktop || typeof window.showDirectoryPicker === 'function'
  return (
    <main
      className={'welcome ' + (dropping ? 'dropping' : '')}
      onDragOver={(e) => {
        if (!e.dataTransfer.types.includes('Files')) return
        e.preventDefault()
        if (!busy && !desktop) setDropping(true)
      }}
      onDragLeave={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget as Node)) setDropping(false)
      }}
      onDrop={(e) => {
        if (!e.dataTransfer.files.length) return
        e.preventDefault()
        setDropping(false)
        if (!busy && !desktop) void load(e.dataTransfer.files[0])
      }}
    >
      <div className="welcome-bar">
        <div>
          <strong>Weirdo</strong>
        </div>
        <a
          aria-label="Documentation"
          className="ml-auto"
          href="https://docs.weirdware.net/"
          onClick={openDocs(setError)}
          target="_blank"
          rel="noreferrer"
        >
          <BookOpen size={17} /> <span>Documentation</span> <ArrowUpRight size={14} />
        </a>
        {desktop && <Updates disabled={busy} installing={setUpdating} />}
        <ColorModeSelect />
        <DesktopDownloads />
      </div>
      {projects.isError && (
        <p role="alert">Couldn’t load recent projects. Check that browser storage is enabled.</p>
      )}
      <fieldset disabled={busy || updating} inert={updating} aria-busy={busy || updating}>
        <div className="welcome-intro">
          <h1>{list.length ? 'Recent projects' : 'Start a project'}</h1>
          <div className="flex gap-2 flex-wrap">
            {canOpenFolder && (
              <button onClick={() => void start('logica', 'arduino', 'folder')}>
                <FolderOpen size={17} /> Open folder
              </button>
            )}
            <button
              onClick={() =>
                desktop ? void start('logica', 'arduino', 'zip') : picker.current?.click()
              }
            >
              <FileArchive size={17} /> Import project ZIP
            </button>
            {!desktop && (
              <input
                ref={picker}
                type="file"
                accept=".zip,application/zip"
                aria-label="Project ZIP"
                hidden
                onChange={(e) => {
                  const file = e.target.files?.[0]
                  e.target.value = ''
                  if (file) void load(file)
                }}
              />
            )}
            <button
              onClick={() => (desktop ? setClone(!clone) : void start('logica', 'arduino', 'git'))}
              disabled={projects.isPending}
            >
              <GitBranch size={17} /> Open from GitHub
            </button>
          </div>
        </div>
        {notice && <p role="status">{notice}</p>}
        {clone && (
          <form
            className="flex gap-2"
            onSubmit={(e) => {
              e.preventDefault()
              void start('logica', 'arduino', 'git')
            }}
          >
            <input
              aria-label="GitHub repository"
              placeholder="owner/repository"
              value={url}
              onChange={(e) => setUrl(e.target.value)}
            />
            <button className="tool primary" disabled={!url.trim()}>
              Clone into folder…
            </button>
          </form>
        )}
        {!!list.length && (
          <section className="recent">
            {list.length > limit && (
              <input
                type="search"
                aria-label="Filter projects"
                placeholder="Filter projects"
                value={filter}
                onChange={(e) => setFilter(e.target.value)}
              />
            )}
            {found.slice(0, expanded || filter ? found.length : limit).map((ws) => (
              <div key={ws.id} className="recent-row">
                <Link to="/w/$id" params={{ id: ws.id }}>
                  <b>{ws.name}</b>
                  <span>
                    {ws.native?.board && ws.native.board.board !== ws.profile.target
                      ? ws.native.board.board
                      : boards[ws.profile.target].name}{' '}
                    · {runtimes[ws.profile.runtime].label}
                  </span>
                  <span className="place" title={ws.native?.root}>
                    {ws.folder || ws.native ? (
                      <HardDrive size={14} />
                    ) : ws.git ? (
                      <GitBranch size={14} />
                    ) : (
                      <Monitor size={14} />
                    )}
                    {changed(ws)
                      ? 'Folder save pending'
                      : ws.native
                        ? nameOf(ws.native.root.replaceAll('\\', '/').replace(/\/[^/]*$/, ''))
                        : ws.folder
                          ? 'Folder'
                          : ws.git
                            ? 'GitHub'
                            : 'This browser'}
                  </span>
                  <time
                    dateTime={new Date(ws.saved).toISOString()}
                    title={new Date(ws.saved).toLocaleString()}
                  >
                    {ago(ws.saved)}
                  </time>
                </Link>
                <button
                  aria-label={'More actions for ' + ws.name}
                  title="More actions"
                  onClick={(e) => projectMenu(e, ws)}
                >
                  <Ellipsis size={16} />
                </button>
              </div>
            ))}
            {!found.length && <p>No project matches "{filter}".</p>}
            {found.length > limit && !filter && (
              <button aria-expanded={expanded} onClick={() => setExpanded(!expanded)}>
                {expanded ? 'Show fewer' : 'Show all ' + list.length + ' projects'}
              </button>
            )}
          </section>
        )}
        {!!list.length && <h2>Start a project</h2>}
        <p>Pick a starter to edit and build without a board. New to programming? Try Arduino.</p>
        {busy && <p role="status">Opening project…</p>}
        {error && <p role="alert">{error}</p>}
        {desktop && (
          <div className="my-2">
            <label>
              New projects{' '}
              <select
                value={location ? 'pick' : 'default'}
                onChange={(e) => pick(e.target.value === 'pick')}
              >
                <option value="default">Default folder</option>
                <option value="pick">Choose a folder…</option>
              </select>
            </label>
          </div>
        )}
        <div className="starters">
          {starterBoards.map((board) => (
            <section key={board.id}>
              <div className={'board-hero ' + board.id}>
                <div>
                  <h2>{board.name}</h2>
                  <a
                    href={'https://docs.weirdware.net/boards/' + board.id + '/'}
                    onClick={openDocs(setError)}
                    target="_blank"
                    rel="noreferrer"
                  >
                    {board.name} guide <ArrowUpRight size={15} />
                  </a>
                </div>
                <img src={board.picture} alt="" />
              </div>
              {available(board.id).map((runtime) => (
                <button
                  key={runtime}
                  aria-label={board.name + ' ' + runtimes[runtime].label}
                  aria-describedby={board.id + '-' + runtime}
                  onClick={() => void start(board.id, runtime)}
                >
                  <b>{runtimes[runtime].label}</b>
                  <span id={board.id + '-' + runtime}>{starterDescription(board.id, runtime)}</span>
                  <ArrowRight size={17} />
                </button>
              ))}
            </section>
          ))}
        </div>
        {desktop && (
          <details className="more-starts">
            <summary>Custom boards and Aria</summary>
            <h3>Start from a custom board</h3>
            <p>
              Creates a Rust project with an editable boards/custom.toml. Check it against your
              schematic before uploading.
            </p>
            <form
              className="flex items-center gap-3 py-2 flex-wrap"
              onSubmit={async (e) => {
                e.preventDefault()
                setBusy(true)
                setError('')
                try {
                  const ws = await desktopProject({
                    starter: [customName, custom === 'logica' ? 'logica' : 'diretta', 'rust'],
                    custom,
                    chooseParent: location,
                  })
                  await navigate({ to: '/w/$id', params: { id: ws.id } })
                } catch (e) {
                  setError(String(e))
                } finally {
                  setBusy(false)
                }
              }}
            >
              <input
                aria-label="Custom project name"
                value={customName}
                onChange={(e) => nameCustom(e.target.value)}
              />
              <select
                aria-label="Base board or chip"
                value={custom}
                onChange={(e) => setCustom(e.target.value)}
              >
                <option value="logica">Based on Logica</option>
                <option value="diretta">Based on Diretta</option>
                <option value="d121bav">D121BAV</option>
                <option value="d121bbv">D121BBV</option>
              </select>
              <button className="tool" disabled={!customName.trim()}>
                Create Rust project
              </button>
            </form>
            <h3>Identify a connected Aria</h3>
            <p>
              Reads the chip ID over USB. Nothing on the board changes. Aria uploads use the{' '}
              <code>weirdo</code> command line.
            </p>
            <button className="tool" onClick={() => void utility('identify_aria')}>
              Identify Aria
            </button>
          </details>
        )}
      </fieldset>
      <div className="welcome-hints">
        <p>
          {desktop
            ? 'New projects save in Documents / Weirdo. Open a folder to work in place.'
            : 'Edits save in this browser. Export a copy before clearing your browser data. Drop a project ZIP here to import it.'}
        </p>
        <a
          href="https://docs.weirdware.net/boards/aria/"
          onClick={openDocs(setError)}
          target="_blank"
          rel="noreferrer"
        >
          Using Aria? <ArrowUpRight size={14} />
        </a>
      </div>
      <div className="mt-8 flex gap-5 text-sm flex-wrap">
        <a href="/licenses.txt">Tool licenses and source</a>
        <a href="/client-licenses.txt">IDE licenses</a>
      </div>
      {menu && <ContextMenu {...menu} close={() => setMenu(undefined)} />}
      {renaming && (
        <RenameProject
          name={renaming.name}
          save={(name) => void manage(() => renameProject(renaming.id, name))}
          close={() => setRenaming(undefined)}
        />
      )}
      {removing && (
        <Confirm
          title={'Delete ' + removing.name + '?'}
          action="Delete project"
          run={() =>
            void manage(async () => {
              await removeProject(removing.id)
              notify('Deleted ' + removing.name)
            })
          }
          close={() => setRemoving(undefined)}
        >
          {removing.folder
            ? 'This removes the draft and its local history from this browser. Files in the folder ' +
              removing.folder.name +
              ' stay on your computer.'
            : 'This removes the source and its local history from this browser. You cannot undo it. Export a ZIP first to keep a copy.'}
        </Confirm>
      )}
    </main>
  )
}
