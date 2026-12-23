import { test } from 'node:test'
import assert from 'node:assert/strict'
const origin = 'http://127.0.0.1:8816'
const post = (path, data, headers = {}) =>
  fetch(origin + path, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', ...headers },
    body: JSON.stringify(data),
  })

const signIn = '/api/auth/sign-in/social'
const project = '/w/' + crypto.randomUUID() + '#github'
const login = { provider: 'github', callbackURL: project }
const cookies = (r) =>
  r.headers
    .getSetCookie()
    .map((v) => v.split(';')[0])
    .join('; ')
async function authorize() {
  const start = await post(signIn, login, { Origin: origin })
  assert.equal(start.status, 200)
  const u = new URL((await start.json()).url)
  assert.equal(u.origin, 'https://github.com')
  assert.equal(u.searchParams.get('redirect_uri'), origin + '/api/auth/callback/github')
  assert.equal(u.searchParams.get('code_challenge_method'), 'S256')
  const callback = new URL(u.searchParams.get('redirect_uri'))
  callback.searchParams.set('state', u.searchParams.get('state'))
  callback.searchParams.set('code', u.searchParams.get('code_challenge'))
  const finish = () => fetch(callback, { headers: { Cookie: cookies(start) }, redirect: 'manual' })
  const r = await finish()
  assert.equal(r.headers.get('location'), project)
  assert.match(r.headers.get('set-cookie'), /HttpOnly/i)
  assert.doesNotMatch(cookies(r), /mock-refresh|expired-access|mock-user-access-token/)
  assert.notEqual((await finish()).headers.get('location'), project)
  return cookies(r)
}

test('Only the GitHub web flow is exposed and the OAuth callback cannot be redirected', async () => {
  assert.equal((await post(signIn, login, { Origin: 'https://example.com' })).status, 403)
  assert.equal(
    (await post(signIn, { ...login, callbackURL: '//example.com' }, { Origin: origin })).status,
    400,
  )
  for (const path of ['get-access-token', 'refresh-token', 'sign-up/email', 'link-social']) {
    assert.equal((await post('/api/auth/' + path, {}, { Origin: origin })).status, 404)
  }
  assert.equal((await fetch(origin + '/api/v1/me')).status, 401)
})

test('Cancelling GitHub authorization returns to the same draft without signing in', async () => {
  const start = await post(signIn, login, { Origin: origin })
  const params = new URL((await start.json()).url).searchParams
  const callback = new URL(params.get('redirect_uri'))
  callback.searchParams.set('state', params.get('state'))
  callback.searchParams.set('error', 'access_denied')
  const r = await fetch(callback, { headers: { Cookie: cookies(start) }, redirect: 'manual' })
  const location = new URL(r.headers.get('location'), origin)
  assert.equal(location.origin, origin)
  assert.equal(location.pathname + location.hash, project)
  assert.equal(location.searchParams.get('error'), 'access_denied')
  assert.equal(
    (await fetch(origin + '/api/v1/me', { headers: { Cookie: cookies(r) } })).status,
    401,
  )
})

test('Better Auth + D1 rotate GitHub tokens, persist preferences, guard push and disconnect', async () => {
  const another = await authorize()
  const Cookie = await authorize()
  const storage = async () => (await fetch(origin + '/api/fixture/storage')).json()
  assert.deepEqual(await storage(), { stored: true, cleared: false, plaintext: false })
  const second = () => fetch(origin + '/api/v1/me', { headers: { Cookie: another } })
  assert.equal((await second()).status, 200)
  const headers = { Cookie, Origin: origin }
  const get = (path) => fetch(origin + '/api/v1/' + path, { headers })
  const call = (path, data = {}) =>
    post(
      '/api/v1/github/' + path,
      { login: 'ada', repo: 'ada/blink', branch: 'main', ...data },
      headers,
    )
  assert.deepEqual(await (await get('me')).json(), { login: 'ada' })
  const settings = { colorMode: 'system', font: 16, binding: 'k' }
  const put = (data) =>
    fetch(origin + '/api/v1/preferences', {
      method: 'PUT',
      headers: { ...headers, 'Content-Type': 'application/json' },
      body: JSON.stringify(data),
    })
  assert.equal((await put({ ...settings, token: 'invalid' })).status, 400)
  assert.equal((await put({ ...settings, colorMode: 'auto' })).status, 400)
  for (const colorMode of ['light', 'dark', 'system']) {
    const next = { ...settings, colorMode }
    assert.equal((await put(next)).status, 200)
    assert.deepEqual(await (await get('preferences')).json(), next)
  }
  assert.equal((await call('checkout', { login: 'other' })).status, 409)
  await new Promise((resolve) => setTimeout(resolve, 1100))
  assert.deepEqual((await (await get('github/repos')).json()).repos, [
    { full_name: 'ada/blink', default_branch: 'main' },
  ])
  assert.deepEqual(await storage(), { stored: true, cleared: false, plaintext: false })
  assert.deepEqual(await (await get('github/creation')).json(), {
    login: 'ada',
    status: 'ready',
    installationId: 3,
  })
  const createRepo = (name, login = 'ada') => post('/api/v1/github/repos', { name, login }, headers)
  assert.equal((await createRepo('blink', 'other')).status, 409)
  assert.deepEqual(await (await createRepo('blink')).json(), { repo: 'ada/blink', branch: 'main' })
  for (const [name, status, message] of [
    ['denied', 403, /personal account/],
    ['taken', 422, /already exists/],
    ['limited', 429, /limiting requests/],
  ]) {
    const result = await createRepo(name)
    assert.equal(result.status, status)
    assert.match((await result.json()).error, message)
  }
  const { head, files } = await (await call('checkout')).json()
  assert.deepEqual(files, { 'src/main.cpp': '// café\nvoid setup() {}' })
  const changes = { head, files: { 'src/main.cpp': '// staged' }, message: 'Snapshot' }
  assert.equal(
    (await call('commits', { ...changes, files: { 'src/secrets.h': 'test' } })).status,
    400,
  )
  assert.equal((await call('commits', { ...changes, head: 'c'.repeat(40) })).status, 409)
  assert.deepEqual(await (await call('commits', changes)).json(), { head: 'b'.repeat(40) })
  assert.deepEqual(await (await call('disconnect')).json(), { revoked: true })
  assert.equal((await get('me')).status, 401)
  assert.equal((await second()).status, 401)
  assert.deepEqual(await storage(), { stored: false, cleared: true, plaintext: false })
  const next = await authorize()
  assert.deepEqual(
    await (await fetch(origin + '/api/v1/preferences', { headers: { Cookie: next } })).json(),
    settings,
  )
  assert.equal((await post('/api/auth/sign-out', {}, { Origin: origin, Cookie: next })).status, 200)
  assert.equal((await fetch(origin + '/api/v1/me', { headers: { Cookie: next } })).status, 401)
})
