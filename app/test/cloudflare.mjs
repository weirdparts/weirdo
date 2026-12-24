// Run against the local Wrangler server only. Never talk to GitHub or hardware.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { chromium } from 'playwright-core'
const origin = 'http://127.0.0.1:8816'
const post = (path, data, headers = {}) =>
  fetch(origin + path, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', ...headers },
    body: JSON.stringify(data),
  })

test('MCP respects scope, review, revision and revocation on a real browser socket', async (t) => {
  const browser = await chromium.launch({ channel: process.env.CHROME_CHANNEL || 'chrome' })
  t.after(() => browser.close())
  const p = await browser.newPage()
  p.setDefaultTimeout(15000)
  p.on('pageerror', (e) => console.error(e.message))
  await p.addInitScript(() =>
    Object.defineProperty(navigator, 'clipboard', {
      value: {
        writeText: async (t) => {
          window.token = t
        },
      },
    }),
  )
  await p.goto(origin)
  await p.getByRole('button', { name: 'Chiare Arduino' }).click()
  await p.waitForSelector('.view-lines')
  await p.waitForFunction(() => navigator.serviceWorker.controller !== null)
  const button = (name) => p.getByRole('button', { name, exact: true })
  await button('Assistant (MCP)').click()
  await p.getByLabel('Request source edits').check()
  await p.getByLabel('Build or simulate locally and read diagnostics').check()
  await button('Pair assistant').click()
  await button('Copy bearer token').click()
  const token = await p.evaluate(() => window.token)
  assert.ok(/^[a-f0-9]{64}$/.test(token))
  const headers = { Authorization: 'Bearer ' + token }
  const rpc = (method, params) => post('/mcp', { jsonrpc: '2.0', id: 1, method, params }, headers)
  const call = async (name, args = {}) =>
    (await (await rpc('tools/call', { name, arguments: args })).json()).result
  assert.equal((await post('/mcp', {})).status, 401)
  assert.equal((await post('/mcp', {}, { ...headers, Origin: 'https://example.org' })).status, 403)
  assert.equal((await rpc('initialize')).status, 200)
  assert.equal((await (await rpc('tools/list')).json()).result.tools.length, 8)
  assert.ok((await call('serial_tail')).isError)
  assert.ok((await call('read_file', { path: '../secret' })).isError)
  const path = 'src/main.cpp'
  const { revision } = JSON.parse((await call('read_file', { path })).content[0].text)
  const change = { revision, path, text: 'void setup(){} void loop(){}' }
  const deny = call('replace_file', change)
  await button('Deny').click()
  assert.ok((await deny).isError)
  const edit = call('replace_file', change)
  await button('Approve once').click()
  assert.equal((await edit).isError, false)
  assert.equal(JSON.parse((await call('read_file', { path })).content[0].text).text, change.text)
  assert.ok((await call('replace_file', change)).isError)
  const built = await call('build')
  assert.equal(built.isError, false)
  assert.ok(JSON.parse(built.content[0].text).bytes > 0)
  await button('Revoke access').click()
  await p
    .getByText(/Disconnected/)
    .first()
    .waitFor()
  await assert.doesNotReject(async () => {
    for (let i = 0; i < 10; i++) if ((await rpc('ping')).status === 401) return
    throw Error('Token still active')
  })
})

test('Scalar renders the generated API without loading third-party scripts', async (t) => {
  const spec = await (await fetch(origin + '/api/openapi.json')).json()
  assert.ok(spec.paths['/github/commits']?.post?.requestBody)
  assert.ok(spec.paths['/preferences']?.put)
  const browser = await chromium.launch({ channel: process.env.CHROME_CHANNEL || 'chrome' })
  t.after(() => browser.close())
  const p = await browser.newPage()
  await p.goto(origin + '/api/docs')
  await p.getByText('Weirdo', { exact: true }).first().waitFor({ timeout: 8000 })
})

test('IDE returns to the draft after GitHub sign-in, syncs settings and signs out', async (t) => {
  const browser = await chromium.launch({ channel: process.env.CHROME_CHANNEL || 'chrome' })
  t.after(() => browser.close())
  const p = await browser.newPage({ serviceWorkers: 'block' })
  p.setDefaultTimeout(12000)
  const button = (name) => p.getByRole('button', { name, exact: true })
  await p.route('https://github.com/login/oauth/authorize**', (route) => {
    const params = new URL(route.request().url()).searchParams
    const callback = new URL(params.get('redirect_uri'))
    assert.equal(callback.origin, origin)
    callback.searchParams.set('state', params.get('state'))
    callback.searchParams.set('code', params.get('code_challenge'))
    return route.fulfill({ status: 302, headers: { location: callback.href } })
  })
  await p.goto(origin)
  await button('Chiare Arduino').click()
  await p.waitForSelector('.view-lines')
  const draft = new URL(p.url()).pathname
  await button('Source Control').click()
  await button('Sign in to GitHub').click()
  await button('Sign out').waitFor()
  assert.equal(new URL(p.url()).pathname, draft)
  await button('Settings').click()
  const mode = p.getByLabel('Color mode')
  await p.emulateMedia({ colorScheme: 'dark' })
  assert.equal(await mode.inputValue(), 'system')
  await button('Save to account').click()
  await p.getByText('Saved to your account.').waitFor()
  await mode.selectOption('light')
  await p.locator('body:not(.dark)').waitFor()
  await button('Load from account').click()
  await p.getByText('Applied account settings.').waitFor()
  assert.equal(await mode.inputValue(), 'system')
  await p.locator('body.dark').waitFor()
  await button('Source Control').click()
  // The fixture issues a one-second token to exercise rotation.
  await new Promise((resolve) => setTimeout(resolve, 1100))
  await button('List repositories').click()
  await p.locator('#repositories option[value="ada/blink"]').waitFor({ state: 'attached' })
  await button('Sign out').click()
  await button('Sign in to GitHub').waitFor()
  assert.equal((await p.request.get(origin + '/api/v1/me')).status(), 401)
})
