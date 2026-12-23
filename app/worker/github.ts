import { Hono } from 'hono'
import { z } from 'zod'
import { HTTPException } from 'hono/http-exception'
import { body, json, b64 } from './common'
import { accessToken, type AppEnv } from './auth'
import { describe, input } from './api'

const oid = /^[a-f0-9]{40}$/
const repoName = /^[a-zA-Z0-9_-][a-zA-Z0-9._-]{0,99}$/
const source =
  /^(?:weird\.(?:toml|lock)|boards\/(?:chiare|diretta)\.toml|Cargo\.(?:toml|lock)|build\.rs|\.cargo\/config\.toml|src\/(?:[\w-]+\/){0,8}[\w-]+\.(?:cpp|hpp|h|ino|rs|py|v|asm|inc|txt)|libraries\/[\w-]+\/(?:library\.properties|(?:license|copying|notice)(?:\.(?:txt|md))?|src\/(?:[\w-]+\/)*[\w.-]+\.(?:cpp|h|hpp)))$/i
const safePath = (p: string) =>
  source.test(p) && !p.split('/').some((s) => /^(?:secrets?|credentials?|\.env)(?:\.|$)/i.test(s))
const encode = encodeURIComponent
async function github<T>(token: string, path: string, data?: unknown) {
  const r = await fetch('https://api.github.com' + path, {
    method: data ? 'POST' : 'GET',
    redirect: 'error',
    headers: {
      Authorization: 'Bearer ' + token,
      Accept: 'application/vnd.github+json',
      'User-Agent': 'weirdware-ide',
      'Content-Type': 'application/json',
    },
    body: data ? JSON.stringify(data) : undefined,
  })
  if (r.status === 401)
    throw new HTTPException(401, { message: 'GitHub authorization expired. Sign in again.' })
  if (
    r.status === 429 ||
    (r.status === 403 &&
      (r.headers.get('x-ratelimit-remaining') === '0' || r.headers.has('retry-after')))
  )
    throw new HTTPException(429, {
      message: 'GitHub is limiting requests. Wait a few minutes and try again.',
    })
  if (path === '/user/repos' && data) {
    if (r.status === 403 || r.status === 404)
      throw new HTTPException(403, {
        message:
          'GitHub denied repository creation. Check the Weirdware IDE installation and Repository creation permission on your personal account.',
      })
    if (r.status === 422)
      throw new HTTPException(422, {
        message:
          'GitHub rejected this repository name or request. Check whether the repository already exists before trying another name.',
      })
  }
  if (r.status === 403 || r.status === 404)
    throw new HTTPException(403, {
      message: 'Check the GitHub App installation and repository permissions.',
    })
  if (!r.ok) throw Error('GitHub response ' + r.status)
  return body<T>(r, 8 * 1024 * 1024)
}

const identity = z.object({ login: z.string().min(1).max(100) })
const repository = identity.extend({
  repo: z.string().regex(/^[a-zA-Z0-9_-][a-zA-Z0-9._-]{0,99}\/[a-zA-Z0-9_-][a-zA-Z0-9._-]{0,99}$/),
})
const branch = z
  .string()
  .regex(/^[-a-zA-Z0-9_./]{1,200}$/)
  .refine((s) => !s.includes('..'))
const checkout = repository.extend({ branch })
const revision = checkout.extend({ head: z.string().regex(oid) })
const commit = revision.extend({
  message: z.string().trim().min(1).max(200),
  files: z.record(z.string().refine(safePath), z.string().nullable()),
})
export const githubRoutes = new Hono<AppEnv>()
function tokenFor(vars: AppEnv['Variables'], login: string) {
  if (vars.login !== login) throw new HTTPException(409, { message: 'GitHub account changed.' })
  return accessToken(vars)
}

type Installation = {
  id: number
  account?: { login: string } | null
  suspended_at?: string | null
  permissions?: { repository_creation?: string; administration?: string }
}
function installationsFor(token: string) {
  return github<{ installations: Installation[]; total_count: number }>(
    token,
    '/user/installations?per_page=100',
  )
}

// POST /user/repos targets the signed-in account, even when the user has
// installed the app on an organization. Never grant or change access here.
githubRoutes.get(
  '/creation',
  describe(
    'Check personal repository creation access',
    z.object({
      login: z.string(),
      status: z.enum(['install', 'approve', 'suspended', 'ready', 'unknown']),
      installationId: z.number().optional(),
    }),
  ),
  async (c) => {
    const login = c.var.login
    const { installations, total_count } = await installationsFor(await accessToken(c.var))
    const personal = installations.find(
      (i) => i.account?.login.toLowerCase() === login.toLowerCase(),
    )
    // An incomplete list cannot establish that the personal installation is missing.
    if (!personal)
      return json({ login, status: total_count === installations.length ? 'install' : 'unknown' })
    const permissions = personal.permissions
    const status = personal.suspended_at
      ? 'suspended'
      : !permissions
        ? 'unknown'
        : permissions.repository_creation === 'write' || permissions.administration === 'write'
          ? 'ready'
          : 'approve'
    return json({ login, status, installationId: personal.id })
  },
)
githubRoutes.get(
  '/repos',
  describe(
    'List installed repositories',
    z.object({ repos: z.array(z.object({ full_name: z.string(), default_branch: z.string() })) }),
  ),
  async (c) => {
    const token = await accessToken(c.var)
    const { installations } = await installationsFor(token)
    const repos: { full_name: string; default_branch: string }[] = []
    for (const { id } of installations.slice(0, 10)) {
      const { repositories } = await github<{ repositories: typeof repos }>(
        token,
        '/user/installations/' + id + '/repositories?per_page=100',
      )
      for (const { full_name, default_branch } of repositories)
        repos.push({ full_name, default_branch })
    }
    return json({ repos })
  },
)
githubRoutes.post(
  '/repos',
  describe('Create a private repository', z.object({ repo: z.string(), branch: z.string() })),
  input(identity.extend({ name: z.string().regex(repoName) })),
  async (c) => {
    const a = c.req.valid('json'),
      token = await tokenFor(c.var, a.login)
    const result = await github<{ full_name: string; default_branch: string }>(
      token,
      '/user/repos',
      { name: a.name, private: true, auto_init: true },
    )
    return json({ repo: result.full_name, branch: result.default_branch })
  },
)
githubRoutes.post(
  '/branches/list',
  describe('List repository branches', z.object({ branches: z.array(z.string()) })),
  input(repository),
  async (c) => {
    const a = c.req.valid('json'),
      token = await tokenFor(c.var, a.login),
      base = '/repos/' + a.repo
    const refs = await github<{ name: string }[]>(token, base + '/branches?per_page=100')
    return json({ branches: refs.map((b) => b.name) })
  },
)
githubRoutes.post(
  '/checkout',
  describe(
    'Read project files at a branch head',
    z.object({ head: z.string(), files: z.record(z.string(), z.string()) }),
  ),
  input(checkout),
  async (c) => {
    const a = c.req.valid('json'),
      token = await tokenFor(c.var, a.login),
      base = '/repos/' + a.repo
    const { commit } = await github<{
      commit: { sha: string; commit: { tree: { sha: string } } }
    }>(token, base + '/branches/' + encode(a.branch))
    const data = await github<{
      tree: { path: string; mode: string; size: number; sha: string }[]
      truncated: boolean
    }>(token, base + '/git/trees/' + commit.commit.tree.sha + '?recursive=1')
    const entries = data.tree.filter((e) => safePath(e.path))
    if (data.tree.some((e) => e.path.startsWith('vendor/')))
      return json({ error: 'Use the desktop CLI for projects with vendored dependencies.' }, 422)
    if (
      data.truncated ||
      entries.length > 40 ||
      entries.some((e) => e.mode !== '100644' || e.size > 1048576) ||
      entries.reduce((sum, e) => sum + e.size, 0) > 2000000
    )
      return json({ error: 'Open a smaller project with regular UTF-8 files.' }, 422)
    const files: Record<string, string> = {}
    for (let i = 0; i < entries.length; i += 4) {
      await Promise.all(
        entries.slice(i, i + 4).map(async (e) => {
          const b = await github<{ content: string; encoding: string }>(
            token,
            base + '/git/blobs/' + e.sha,
          )
          if (b.encoding !== 'base64') throw Error('Unsupported encoding')
          const text = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(
            Uint8Array.from(atob(b.content), (c) => c.charCodeAt(0)),
          )
          if (text.includes('\0') || text.startsWith('version https://git-lfs.github.com'))
            throw Error('Binary or LFS')
          files[e.path] = text
        }),
      )
    }
    return json({ files, head: commit.sha })
  },
)
githubRoutes.post(
  '/branches',
  describe('Create a branch at a specific commit', z.object({ branch: z.string() })),
  input(revision),
  async (c) => {
    const a = c.req.valid('json'),
      token = await tokenFor(c.var, a.login),
      base = '/repos/' + a.repo
    await github(token, base + '/git/refs', { ref: 'refs/heads/' + a.branch, sha: a.head })
    return json({ branch: a.branch })
  },
)
githubRoutes.post(
  '/commits',
  describe('Commit staged files if the branch has not moved', z.object({ head: z.string() })),
  input(commit),
  async (c) => {
    const a = c.req.valid('json'),
      token = await tokenFor(c.var, a.login)
    const entries = Object.entries(a.files)
    if (!entries.length || entries.length > 40) return json({ error: 'Stage 1–40 files.' }, 400)
    const mutation = {
      branch: { repositoryNameWithOwner: a.repo, branchName: a.branch },
      expectedHeadOid: a.head,
      message: { headline: a.message },
      fileChanges: {
        additions: entries.flatMap(([path, text]) =>
          text === null ? [] : [{ path, contents: b64(text) }],
        ),
        deletions: entries.filter(([, v]) => v === null).map(([path]) => ({ path })),
      },
    }
    const result = await github<{ data?: { createCommitOnBranch?: { commit?: { oid: string } } } }>(
      token,
      '/graphql',
      {
        query:
          'mutation Commit($input:CreateCommitOnBranchInput!){createCommitOnBranch(input:$input){commit{oid}}}',
        variables: { input: mutation },
      },
    )
    const head = result.data?.createCommitOnBranch?.commit?.oid
    return head && oid.test(head)
      ? json({ head })
      : json({ error: 'Commit not confirmed. Pull to check the branch before retrying.' }, 409)
  },
)
