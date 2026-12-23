import { useEffect, useState } from 'react'
import { useNavigate, Link } from '@tanstack/react-router'
import { useQuery } from '@tanstack/react-query'
import { ArrowRight, ArrowUpRight, BookOpen, FolderOpen, GitBranch } from 'lucide-react'
import { boards, available, runtimes, type Target, type Runtime } from './boards'
import { desktop } from './desktop/bridge'
import { changed, create, createStarter, recent, desktopProject } from './workspace'
import { ColorModeSelect } from './ColorMode'

function starterDescription(target: Target, runtime: Runtime) {
  const chiare = target === 'chiare'
  switch (runtime) {
    case 'arduino':
      return chiare ? 'Blink D1 in C++' : 'Blink D2 in C++'
    case 'rust':
      return chiare ? 'Echo USB messages' : 'Initialize the board'
    case 'embassy':
      return chiare ? 'Async Rust USB echo' : 'Blink and echo in async Rust'
    case 'micropython':
      return 'Blink D2 three times in Python'
  }
}

export default function Welcome() {
  const [expanded, setExpanded] = useState(false)
  useEffect(() => {
    document.title = 'Weirdware IDE'
  }, [])
  const navigate = useNavigate()
  const projects = useQuery({ queryKey: ['projects'], queryFn: recent })
  const [clone, setClone] = useState(false),
    [url, setUrl] = useState('')
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)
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
        previous ?? (dir ? await create(dir.name, dir) : await createStarter(target, runtime))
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
  const list = projects.data ?? []
  return (
    <main className="welcome">
      <div className="welcome-bar">
        <div>
          <strong>weird</strong> IDE
        </div>
        <a
          aria-label="Documentation"
          className="ml-auto"
          href="https://docs.weirdware.net/"
          target="_blank"
          rel="noreferrer"
        >
          <BookOpen size={17} /> <span>Documentation</span> <ArrowUpRight size={14} />
        </a>
        <ColorModeSelect />
      </div>
      {projects.isError && (
        <p role="alert">Couldn’t load recent projects. Check that browser storage is enabled.</p>
      )}
      <fieldset disabled={busy} aria-busy={busy}>
        <div className="welcome-intro">
          <h1>{list.length ? 'Recent projects' : 'Start a project'}</h1>
          <div className="flex gap-2 flex-wrap">
            {(desktop || typeof window.showDirectoryPicker === 'function') && (
              <button onClick={() => void start('chiare', 'arduino', 'folder')}>
                <FolderOpen size={17} /> Open folder
              </button>
            )}
            {desktop && (
              <button onClick={() => void start('chiare', 'arduino', 'zip')}>
                Import project ZIP
              </button>
            )}
            <button
              onClick={() => (desktop ? setClone(!clone) : void start('chiare', 'arduino', 'git'))}
              disabled={projects.isPending}
            >
              <GitBranch size={17} /> Open from GitHub
            </button>
          </div>
        </div>
        {clone && (
          <form
            className="flex gap-2"
            onSubmit={(e) => {
              e.preventDefault()
              void start('chiare', 'arduino', 'git')
            }}
          >
            <input
              aria-label="GitHub repository"
              placeholder="owner/repository"
              value={url}
              onChange={(e) => setUrl(e.target.value)}
            />
            <button disabled={!url.trim()}>Clone into folder…</button>
          </form>
        )}
        {!!list.length && (
          <section className="recent">
            {list.slice(0, expanded ? list.length : 3).map((ws) => (
              <Link key={ws.id} to="/w/$id" params={{ id: ws.id }}>
                <b>{ws.name}</b>
                <span>
                  {boards[ws.profile.target].name} · {runtimes[ws.profile.runtime].label}
                </span>
                <span>
                  {changed(ws)
                    ? 'Folder save pending'
                    : ws.folder || ws.native
                      ? 'Folder'
                      : ws.git
                        ? 'GitHub'
                        : 'Browser'}
                </span>
                <time dateTime={new Date(ws.saved).toISOString()}>
                  {new Date(ws.saved).toLocaleString(undefined, {
                    month: 'short',
                    day: 'numeric',
                    hour: 'numeric',
                    minute: '2-digit',
                  })}
                </time>
              </Link>
            ))}
            {list.length > 3 && (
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
        <div className="starters">
          {Object.values(boards).map((board) => (
            <section key={board.id}>
              <div className={'board-hero ' + board.id}>
                <div>
                  <h2>{board.name}</h2>
                  <a
                    href={'https://docs.weirdware.net/boards/' + board.id + '/'}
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
      </fieldset>
      <div className="welcome-hints">
        <p>
          {desktop
            ? 'New projects save in Documents / Weirdware. Open a folder to work in place.'
            : 'Edits save in this browser. Export a copy before clearing your browser data.'}
        </p>
        <a href="https://docs.weirdware.net/boards/aria/" target="_blank" rel="noreferrer">
          Using Aria? <ArrowUpRight size={14} />
        </a>
      </div>
      <div className="mt-8 flex gap-5 text-sm flex-wrap">
        <a href="/licenses.txt">Tool licenses and source</a>
        <a href="/client-licenses.txt">IDE licenses</a>
      </div>
    </main>
  )
}
