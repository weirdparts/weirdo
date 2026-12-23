import { request, SignInRequired } from './api'
import { useState, useRef, useEffect } from 'react'
import { type Workspace, type Files, importedProject } from './workspace'
type Staged = Record<string, string | null>
type Remote = { login: string; repo: string; branch: string; head: string }
export type Checkout = Remote & {
  base: Files
  staged: Staged
  conflicts: string[]
  uncertain?: boolean
}
type CreationAccess = {
  login: string
  status: 'install' | 'approve' | 'suspended' | 'ready' | 'unknown'
  installationId?: number
}
type CreatedRepo = Pick<Remote, 'repo' | 'branch'>
const installUrl = 'https://github.com/apps/weirdware-ide/installations/new'
type Snapshot = { files: Files; head: string }

const remote = ({ login, repo, branch, head }: Remote) => ({ login, repo, branch, head })
const patch = (files: Files, delta: Staged) => {
  const result = { ...files }
  for (const [k, v] of Object.entries(delta))
    if (v === null) delete result[k]
    else result[k] = v
  return result
}
function changes(base: Files, files: Files) {
  return [...new Set([...Object.keys(base), ...Object.keys(files)])]
    .filter((path) => base[path] !== files[path])
    .sort()
}
export default function Git({
  ws,
  current,
  save,
  go,
  ready,
}: {
  ws: Workspace
  current: () => Workspace
  save: (git: Checkout, files?: Files) => void
  go: (ws: Workspace) => Promise<void>
  ready: () => Promise<void>
}) {
  const g = ws.git
  const [disconnecting, setDisconnecting] = useState(false)
  function clearUser() {
    setUser('')
    setRepos([])
    setBranches([])
    setDisconnecting(false)
    setAccess(undefined)
    setCreated(undefined)
  }
  const [user, setUser] = useState('')
  const [repos, setRepos] = useState<{ full_name: string; default_branch: string }[]>([])
  const [repo, setRepo] = useState('')
  const [branch, setBranch] = useState('main')
  const [branches, setBranches] = useState<string[]>([])
  const [message, setMessage] = useState('')
  const [error, setError] = useState('')
  const [pending, setPending] = useState(false)
  const [newBranch, setNewBranch] = useState('')
  const [access, setAccess] = useState<CreationAccess>()
  const [created, setCreated] = useState<CreatedRepo>()
  const [show, setShow] = useState<string>()
  const [privateRepo, setPrivateRepo] = useState('')
  const alive = useRef(true)
  useEffect(() => {
    alive.current = true
    return () => {
      alive.current = false
    }
  }, [])
  async function run(fn: () => Promise<void>) {
    setPending(true)
    setError('')
    try {
      await fn()
    } catch (e) {
      if (e instanceof SignInRequired) clearUser()
      setError((e as Error).message)
    } finally {
      setPending(false)
    }
  }
  useEffect(() => {
    void run(async () => {
      try {
        const data = await request<{ login: string }>('/api/v1/me')
        setUser(data.login)
      } catch (e) {
        if (!(e instanceof SignInRequired)) throw e
        if (new URLSearchParams(location.search).has('error'))
          setError('GitHub sign-in did not finish. Your draft is still here.')
      }
    })
  }, [])
  const destination = { login: user, repo, branch }
  async function open() {
    const { files, head } = await request<Snapshot>('/api/v1/github/checkout', destination)
    if (!alive.current) return
    const prior = await importedProject(repo.split('/')[1], files, {
      ...destination,
      head,
      base: files,
      staged: {},
      conflicts: [],
    })
    if (alive.current) await go(prior)
  }
  async function checkAccess() {
    setAccess(undefined)
    const result = await request<CreationAccess>('/api/v1/github/creation')
    if (result.login !== user) throw Error('GitHub account changed. Reload this draft.')
    setAccess(result)
  }
  async function publish() {
    const target =
      created ??
      (await request<CreatedRepo>('/api/v1/github/repos', {
        name: privateRepo.trim(),
        login: user,
      }))
    // A successful creation followed by a failed checkout must only retry the read.
    setCreated(target)
    const { files, head } = await request<Snapshot>('/api/v1/github/checkout', {
      ...target,
      login: user,
    })
    if (!alive.current || current().git !== g) return
    save({ ...target, head, login: user, base: files, staged: {}, conflicts: [] })
    setCreated(undefined)
  }
  async function pull() {
    if (!g) return
    const { files, head } = await request<Snapshot>('/api/v1/github/checkout', remote(g))
    if (!alive.current) return
    const local = current()
    if (local.git !== g) throw Error('The project changed. Pull again.')
    const next = { ...local.files }
    const conflicts: string[] = []
    const staged = { ...g.staged }
    for (const key of changes(g.base, files)) {
      if (key in staged && (staged[key] ?? undefined) === files[key]) {
        // A lost response can leave the same change both upstream and staged.
        // Keep any later working-copy edits intact.
        delete staged[key]
        continue
      }
      if (local.files[key] === g.base[key] && !(key in staged)) {
        if (files[key] === undefined) delete next[key]
        else next[key] = files[key]
      } else if (local.files[key] !== files[key]) conflicts.push(key)
      if (key in staged && !conflicts.includes(key)) conflicts.push(key)
    }
    save(
      {
        ...g,
        base: files,
        head,
        staged,
        conflicts: [...new Set([...g.conflicts, ...conflicts])],
        uncertain: false,
      },
      next,
    )
  }
  async function commit() {
    if (!g) return
    if (!Object.keys(g.staged).length || g.conflicts.length || g.uncertain) return
    // Make ambiguous results durable before the request. Never retry on reconnect.
    const reviewing = { ...g, uncertain: true }
    save(reviewing)
    await ready()
    if (!alive.current || current().git !== reviewing)
      throw Error('Review the current staged changes.')
    const { head } = await request<{ head: string }>('/api/v1/github/commits', {
      ...remote(g),
      message,
      files: g.staged,
    })
    if (!alive.current || current().git !== reviewing) throw Error('Pull to reconcile your commit.')
    save({ ...g, head, base: patch(g.base, g.staged), staged: {}, uncertain: false })
    setMessage('')
  }
  const index = g ? patch(g.base, g.staged) : {}
  const dirty = g ? changes(index, ws.files) : []
  const staged = g ? Object.keys(g.staged) : []
  const online = !!user && user === g?.login
  return (
    <section className="source-control">
      <h3>Source control</h3>
      <a href={installUrl} target="_blank" rel="noreferrer">
        {user ? 'Manage GitHub access' : 'Install Weirdware IDE on GitHub'}
      </a>
      {!user && <p>Choose the repositories to share, then sign in here.</p>}
      <fieldset disabled={pending}>
        {!user ? (
          <button
            className="tool"
            onClick={() =>
              void run(async () => {
                await ready()
                const { url } = await request<{ url: string }>('/api/auth/sign-in/social', {
                  provider: 'github',
                  callbackURL: location.pathname + '#github',
                })
                if (new URL(url).origin !== 'https://github.com')
                  throw Error('Invalid authorization address.')
                location.assign(url)
              })
            }
          >
            Sign in to GitHub
          </button>
        ) : (
          <div>
            {user}{' '}
            <button
              onClick={() =>
                void run(async () => {
                  await request('/api/auth/sign-out', {})
                  clearUser()
                })
              }
            >
              Sign out
            </button>
            <button onClick={() => setDisconnecting(!disconnecting)}>
              {disconnecting ? 'Cancel' : 'Disconnect GitHub…'}
            </button>
            {disconnecting && (
              <>
                <p>
                  Revoke GitHub access and sign out on every device. Local drafts stay in this
                  browser.
                </p>
                <button
                  className="failure"
                  onClick={() =>
                    void run(async () => {
                      const { revoked } = await request<{ revoked: boolean }>(
                        '/api/v1/github/disconnect',
                        {},
                      )
                      clearUser()
                      if (!revoked)
                        throw Error(
                          'Signed out everywhere. GitHub could not confirm revocation. Check your authorized GitHub Apps.',
                        )
                    })
                  }
                >
                  Disconnect everywhere
                </button>
              </>
            )}
          </div>
        )}
        {g && (
          <>
            <p>
              {g.repo} · {g.branch} · {g.head.slice(0, 7)}
            </p>
            {!online && <p>Connect as {g.login} to publish. Staging stays local.</p>}
            <button disabled={!online} onClick={() => void run(pull)}>
              Pull changes
            </button>
            {g.uncertain && <p>Pull to verify the branch before committing again.</p>}
            {g.conflicts.map((path) => (
              <details key={path} open>
                <summary>Resolve {path}</summary>
                <pre>
                  GitHub{'\n'}
                  {g.base[path] ?? '(deleted)'}
                </pre>
                <pre>
                  Draft{'\n'}
                  {ws.files[path] ?? '(deleted)'}
                </pre>
                {['Keep draft', 'Use GitHub'].map((label, i) => (
                  <button
                    key={label}
                    onClick={() =>
                      void run(async () => {
                        const staged = { ...g.staged }
                        delete staged[path]
                        save(
                          { ...g, staged, conflicts: g.conflicts.filter((p) => p !== path) },
                          i === 0 ? undefined : patch(ws.files, { [path]: g.base[path] ?? null }),
                        )
                      })
                    }
                  >
                    {label}
                  </button>
                ))}
              </details>
            ))}
            {(
              [
                ['Staged', staged],
                ['Changes', dirty],
              ] as const
            ).map(([label, paths]) => (
              <div key={label}>
                <h3>
                  {label} ({paths.length})
                </h3>
                {paths.map((path) => {
                  const id = label + path,
                    staged = label === 'Staged',
                    before = (staged ? g.base : index)[path],
                    after = (staged ? index : ws.files)[path]
                  return (
                    <div key={id}>
                      <div className="flex">
                        <button
                          className="truncate"
                          onClick={() => setShow(show === id ? undefined : id)}
                        >
                          {before === undefined ? 'A' : after === undefined ? 'D' : 'M'} {path}
                        </button>
                        <button
                          className="ml-auto"
                          aria-label={(staged ? 'Unstage ' : 'Stage ') + path}
                          disabled={g.uncertain || g.conflicts.includes(path)}
                          onClick={() => {
                            const next = { ...g.staged }
                            if (staged || after === g.base[path]) delete next[path]
                            else next[path] = after ?? null
                            save({ ...g, staged: next })
                          }}
                        >
                          {staged ? '−' : '+'}
                        </button>
                      </div>
                      {show === id && (
                        <>
                          <pre className="before">{before ?? '(new file)'}</pre>
                          <pre className="after">{after ?? '(removed)'}</pre>
                        </>
                      )}
                    </div>
                  )
                })}
              </div>
            ))}
            <input
              value={message}
              maxLength={200}
              placeholder="Commit message"
              onChange={(e) => setMessage(e.target.value)}
            />
            <button
              className="tool primary"
              disabled={
                !online || !message.trim() || !staged.length || g.uncertain || !!g.conflicts.length
              }
              onClick={() => void run(commit)}
            >
              Commit &amp; push staged
            </button>
            <details>
              <summary>New branch from {g.head.slice(0, 7)}</summary>
              <input
                placeholder="New branch"
                value={newBranch}
                onChange={(e) => setNewBranch(e.target.value)}
              />
              <button
                disabled={!online || !newBranch || g.uncertain}
                onClick={() =>
                  void run(async () => {
                    const created = await request<{ branch: string }>('/api/v1/github/branches', {
                      ...remote(g),
                      branch: newBranch,
                    })
                    if (!alive.current || current().git !== g) return
                    save({ ...g, branch: created.branch })
                    setNewBranch('')
                  })
                }
              >
                Create and switch
              </button>
            </details>
          </>
        )}
        {user && (
          <details open={!g}>
            <summary>Open from GitHub</summary>
            <button
              onClick={() =>
                void run(async () => {
                  setRepos((await request<{ repos: typeof repos }>('/api/v1/github/repos')).repos)
                })
              }
            >
              List repositories
            </button>
            <input
              list="repositories"
              value={repo}
              placeholder="owner/repository"
              onChange={(e) => {
                const name = e.target.value
                setRepo(name)
                setBranch(repos.find((r) => r.full_name === name)?.default_branch ?? 'main')
                setBranches([])
              }}
            />
            <datalist id="repositories">
              {repos.map((r) => (
                <option key={r.full_name} value={r.full_name} />
              ))}
            </datalist>
            <button
              onClick={() =>
                void run(async () => {
                  const { branches } = await request<{ branches: string[] }>(
                    '/api/v1/github/branches/list',
                    destination,
                  )
                  setBranches(branches)
                })
              }
            >
              List branches
            </button>
            <input
              value={branch}
              list="refs"
              placeholder="Branch"
              onChange={(e) => setBranch(e.target.value)}
            />
            <datalist id="refs">
              {branches.map((b) => (
                <option key={b}>{b}</option>
              ))}
            </datalist>
            <button disabled={!repo || !branch} onClick={() => void run(open)}>
              Open working copy
            </button>
          </details>
        )}
        {user && !g && (
          <details
            onToggle={(e) => {
              if (e.currentTarget.open && !created && !pending) void run(checkAccess)
            }}
          >
            <summary>Create private repository</summary>
            {created ? (
              <>
                <p role="status">
                  GitHub created {created.repo}. Connect it to this draft to stage files.
                </p>
                <button onClick={() => void run(publish)}>Retry connection</button>
              </>
            ) : (
              <>
                <label>
                  Repository name under <strong>@{user}</strong>
                  <input
                    value={privateRepo}
                    placeholder="Repository name"
                    onChange={(e) => setPrivateRepo(e.target.value)}
                  />
                </label>
                {access?.status === 'ready' || access?.status === 'unknown' ? (
                  <>
                    <p>Starts with a README. Review and stage files before publishing.</p>
                    <button disabled={!privateRepo.trim()} onClick={() => void run(publish)}>
                      Create private repository
                    </button>
                  </>
                ) : (
                  access && (
                    <div role="status">
                      {access.status === 'install' ? (
                        <p>
                          Choose your personal account, @{user}, on GitHub. An organization
                          installation only covers that organization.
                        </p>
                      ) : access.status === 'suspended' ? (
                        <p>Resume the suspended Weirdware IDE installation on @{user}.</p>
                      ) : (
                        <p>
                          Review the permission update for @{user} and approve{' '}
                          <strong>Repository creation</strong> if you want to create repositories
                          here.
                        </p>
                      )}
                      <a
                        href={
                          access.installationId
                            ? 'https://github.com/settings/installations/' + access.installationId
                            : installUrl
                        }
                        target="_blank"
                        rel="noreferrer"
                      >
                        {access.status === 'install'
                          ? 'Install on @' + user
                          : 'Review installation'}
                      </a>
                    </div>
                  )
                )}
                {!pending && access?.status !== 'ready' && (
                  <button onClick={() => void run(checkAccess)}>Check access again</button>
                )}
              </>
            )}
          </details>
        )}
      </fieldset>
      {pending && <p>Contacting GitHub…</p>}
      {error && (
        <p role="alert" className="failure">
          {error}
        </p>
      )}
    </section>
  )
}
