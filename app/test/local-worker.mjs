// Use a loopback origin without the custom domain rewrite performed by Wrangler.
import { execFileSync, spawn } from 'node:child_process'
import { tmpdir } from 'node:os'
import { once } from 'node:events'
import { mkdtempSync, rmSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { setTimeout as pause } from 'node:timers/promises'
const config = JSON.parse(readFileSync('wrangler.jsonc', 'utf8'))
delete config.routes
config.vars.APP_ORIGIN = 'http://127.0.0.1:8816'
config.d1_databases[0].migrations_dir = '../migrations'
config.main = '../test/github-fixture.js'
const apiOnly = process.argv.includes('--api-only')
if (apiOnly) delete config.assets
else config.assets.directory = '../dist'
mkdirSync('.wrangler', { recursive: true })
writeFileSync('.wrangler/local-test.json', JSON.stringify(config))
const state = mkdtempSync(tmpdir() + '/weirdware-worker-')
const options = ['--local', '--config', '.wrangler/local-test.json', '--persist-to', state]
execFileSync('wrangler', ['d1', 'migrations', 'apply', 'DB', ...options], {
  stdio: ['ignore', 'pipe', 'inherit'],
})
const child = spawn(
  'wrangler',
  ['dev', ...options, '--ip', '127.0.0.1', '--port', '8816', '--log-level', 'error'],
  {
    env: {
      ...process.env,
      GITHUB_CLIENT_ID: 'dummy',
      GITHUB_CLIENT_SECRET: 'dummy',
      BETTER_AUTH_SECRET: crypto.randomUUID() + crypto.randomUUID(),
    },
    stdio: 'inherit',
    detached: true,
  },
)
try {
  const start = Date.now()
  while (true) {
    if (child.exitCode !== null || Date.now() - start > 30000)
      throw Error('Local Worker did not start')
    await pause(200)
    if (
      await fetch(config.vars.APP_ORIGIN + '/api/openapi.json').then(
        (r) => r.ok,
        () => false,
      )
    )
      break
  }
  const test = spawn(
    process.execPath,
    [
      '--test',
      '--test-concurrency=1',
      'test/account.mjs',
      ...(apiOnly ? [] : ['test/cloudflare.mjs']),
    ],
    { stdio: 'inherit' },
  )
  const [code] = await once(test, 'exit')
  process.exitCode = code ?? 1
} finally {
  if (child.exitCode === null) process.kill(-child.pid, 'SIGTERM')
  rmSync(state, { recursive: true, force: true })
}
