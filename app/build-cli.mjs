import { execFileSync } from 'node:child_process'
import { copyFileSync } from 'node:fs'
import { homedir } from 'node:os'
import { resolve } from 'node:path'

// Panic locations survive stripping. Keep developer paths out of the public binary.
const flags =
  process.env.CARGO_ENCODED_RUSTFLAGS?.split('\x1f') ?? process.env.RUSTFLAGS?.split(/ +/) ?? []
flags.push(
  `--remap-path-prefix=${resolve('..')}=/src`,
  `--remap-path-prefix=${resolve(process.env.CARGO_HOME || homedir() + '/.cargo')}=/cargo`,
)

// Ask Cargo for the artifact path so CARGO_TARGET_DIR also works in CI.
const target = 'wasm32-unknown-unknown'
const messages = execFileSync(
  'cargo',
  [
    'build',
    '--locked',
    '--release',
    '--target',
    target,
    '-p',
    'weirdo-core',
    '-p',
    'weirdo-debug',
    '--message-format=json-render-diagnostics',
  ],
  {
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'inherit'],
    env: {
      ...process.env,
      CARGO_ENCODED_RUSTFLAGS: flags.filter(Boolean).join('\x1f'),
      CARGO_PROFILE_RELEASE_DEBUG: '0',
      CARGO_PROFILE_RELEASE_STRIP: 'true',
    },
  },
)
const artifacts = messages
  .trim()
  .split('\n')
  .map((s) => JSON.parse(s))
for (const name of ['weirdo-core', 'weirdo-debug']) {
  const artifact = artifacts.find(
    (m) => m.reason === 'compiler-artifact' && m.target.name === name.replace('-', '_'),
  )
  const file = artifact?.filenames.find((f) => f.endsWith('.wasm'))
  if (!file) throw Error('Missing ' + name + ' Wasm artifact')
  copyFileSync(file, name + '.wasm')
}
