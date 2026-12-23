// Local test entry point. The production worker never imports this module.
import app from '../worker/index'
export { Assistant } from '../worker/index'
// Assert storage properties without returning credentials, even in local tests.
export default {
  async fetch(request, env, ctx) {
    if (new URL(request.url).pathname === '/api/fixture/storage') {
      const row = await env.DB.prepare(
        'SELECT access_token,refresh_token FROM account LIMIT 1',
      ).first()
      return Response.json({
        stored: !!(row?.access_token && row?.refresh_token),
        cleared: row?.access_token === null && row?.refresh_token === null,
        plaintext: /mock-|expired-access/.test(JSON.stringify(row)),
      })
    }
    return app.fetch(request, env, ctx)
  },
}

const token = 'mock-user-access-token'
const head = 'a'.repeat(40)
const base = '/repos/ada/blink'
const path = 'src/main.cpp'
const source = '// café\nvoid setup() {}'
const json = (value) => Response.json(value)
globalThis.fetch = async (input, init) => {
  const r = new Request(input, init)
  const u = new URL(r.url)
  if (u.href === 'https://github.com/login/oauth/access_token') {
    const form = new URLSearchParams(await r.text())
    if (form.get('grant_type') === 'refresh_token') {
      if (form.get('refresh_token') !== 'mock-refresh') throw Error('Wrong refresh token')
      return json({ access_token: token, expires_in: 28800, refresh_token: 'mock-rotated' })
    }
    const digest = await crypto.subtle.digest(
      'SHA-256',
      new TextEncoder().encode(form.get('code_verifier')),
    )
    const challenge = btoa(String.fromCharCode(...new Uint8Array(digest)))
      .replaceAll('+', '-')
      .replaceAll('/', '_')
      .replace(/=+$/, '')
    if (form.get('client_secret') !== 'dummy' || challenge !== form.get('code'))
      throw Error('Invalid PKCE')
    return json({
      access_token: 'expired-access',
      refresh_token: 'mock-refresh',
      expires_in: 1,
      token_type: 'bearer',
    })
  }
  if (u.href === 'https://api.github.com/applications/dummy/token' && r.method === 'DELETE') {
    return new Response(null, { status: (await r.json()).access_token === token ? 204 : 400 })
  }
  if (
    u.origin === 'https://api.github.com' &&
    r.headers.get('Authorization') === 'Bearer expired-access'
  ) {
    if (u.pathname === '/user')
      return json({ login: 'ada', name: 'Ada Lovelace', id: 42, email: null })
    if (u.pathname === '/user/emails')
      return json([{ email: 'ada@example.com', primary: true, verified: true }])
  }
  if (u.origin !== 'https://api.github.com' || r.headers.get('Authorization') !== 'Bearer ' + token)
    throw Error('Unexpected request')
  switch (u.pathname) {
    case '/user':
      return json({ login: 'ada' })
    case '/user/installations':
      return json({
        total_count: 1,
        installations: [
          { id: 3, account: { login: 'Ada' }, permissions: { repository_creation: 'write' } },
        ],
      })
    case '/user/repos': {
      const data = await r.json()
      if (r.method !== 'POST' || !data.private || !data.auto_init)
        throw Error('Unexpected create request')
      if (data.name === 'denied') return new Response(null, { status: 403 })
      if (data.name === 'taken') return new Response(null, { status: 422 })
      if (data.name === 'limited')
        return new Response(null, { status: 403, headers: { 'Retry-After': '30' } })
      return json({ full_name: 'ada/' + data.name, default_branch: 'main' })
    }
    case '/user/installations/3/repositories':
      return json({ repositories: [{ full_name: 'ada/blink', default_branch: 'main' }] })
    case base + '/branches/main':
      return json({ commit: { sha: head, commit: { tree: { sha: head } } } })
    case base + '/git/trees/' + head:
      return json({
        truncated: false,
        tree: [
          { path, mode: '100644', size: 30, sha: head },
          { path: 'src/secrets.h', mode: '100644', size: 100, sha: 'forbidden' },
        ],
      })
    case base + '/git/blobs/' + head:
      return json({
        encoding: 'base64',
        content: btoa(String.fromCharCode(...new TextEncoder().encode(source))),
      })
    case '/graphql': {
      const {
        variables: { input },
      } = await r.json()
      if (input.expectedHeadOid !== head) return json({ errors: [{ message: 'Moved' }] })
      if (
        input.branch.repositoryNameWithOwner !== 'ada/blink' ||
        input.fileChanges.additions[0].path !== path ||
        atob(input.fileChanges.additions[0].contents) !== '// staged'
      )
        throw Error('Wrong data')
      return json({ data: { createCommitOnBranch: { commit: { oid: 'b'.repeat(40) } } } })
    }
  }
  throw Error('Unmocked endpoint')
}
