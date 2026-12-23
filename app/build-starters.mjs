// Generate the same pinned Rust workspaces as desktop Weirdo at packaging
// time. No developer tools or project source are required by the running IDE.
import { execFileSync } from 'node:child_process'
import { mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, relative, resolve, sep } from 'node:path'
import { zipSync } from 'fflate'

function nativeCli() {
  if (process.env.WEIRDO) return resolve(process.env.WEIRDO)
  const output = execFileSync(
    'cargo',
    [
      'build',
      '--locked',
      '-p',
      'weirdo',
      '--bin',
      'weirdo',
      '--message-format=json-render-diagnostics',
    ],
    { encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'], maxBuffer: 16 * 1024 * 1024 },
  )
  const exe = output
    .trim()
    .split('\n')
    .map((line) => JSON.parse(line))
    .find((m) => m.executable && m.target.name === 'weirdo')?.executable
  if (!exe) throw Error('Missing native Weirdo executable')
  return exe
}

const cli = nativeCli()
const env = { ...process.env }
delete env.WEIRDO_SDK
const root = mkdtempSync(join(tmpdir(), 'weirdo-starters-'))
const starters = {}
const sdk = {}
try {
  for (const target of ['chiare', 'diretta']) {
    starters[target] = {}
    for (const runtime of ['rust', 'embassy']) {
      const dir = join(root, target + '-' + runtime)
      execFileSync(cli, ['init', dir, '--board', target, '--runtime', runtime], { env })
      const files = {}
      for (const f of readdirSync(dir, { recursive: true, withFileTypes: true })) {
        if (!f.isFile()) continue
        const file = join(f.parentPath, f.name)
        const path = relative(dir, file).split(sep).join('/')
        const bytes = readFileSync(file)
        if (path.startsWith('vendor/')) {
          // An older CLI can embed SDK sources from a previous checkout.
          const source = path.slice('vendor/weird-hal/'.length)
          if (
            path.startsWith('vendor/weird-hal/crates/') &&
            source.endsWith('.rs') &&
            !readFileSync(join('..', source)).equals(bytes)
          )
            throw Error('Rebuild the native Weirdo CLI. Its SDK differs at ' + source)
          if (sdk[path] && !sdk[path].equals(bytes))
            throw Error('Rust starters use different SDKs.')
          sdk[path] = bytes
        } else files[path] = new TextDecoder('utf-8', { fatal: true }).decode(bytes)
      }
      const board = 'boards/' + target + '.toml'
      if (
        files[board] !== readFileSync('../web/compiler/' + target + '/' + board, 'utf8') ||
        !files['src/main.rs'] ||
        !files['Cargo.toml'] ||
        !files['weird.toml'] ||
        !sdk['vendor/weird-hal/Cargo.toml']
      )
        throw Error('Review ' + target + ' ' + runtime + ' starter before packaging.')
      starters[target][runtime] = files
    }
  }
  writeFileSync('rust-starters.json', JSON.stringify(starters))
  writeFileSync('rust-sdk.zip', zipSync(sdk, { mtime: new Date(2000, 0, 1) }))
} finally {
  rmSync(root, { recursive: true, force: true })
}
