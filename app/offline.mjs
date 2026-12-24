import { cpSync, unlinkSync, readdirSync, readFileSync, writeFileSync } from 'node:fs'
import { createHash } from 'node:crypto'
import { gzipSync } from 'node:zlib'
cpSync('node_modules/@yowasp/yosys/gen', 'dist/yosys', { recursive: true })
// Library notices for the separately packaged tools, fonts and API reference.
const notices = [
  'notices/sources.txt',
  '../LICENSE-MIT',
  '../LICENSE-APACHE',
  'notices/gnu.txt',
  'notices/wasm.txt',
  'notices/runtimes.txt',
  '../runtimes/libc/COPYING.NEWLIB',
  'notices/synthesis.txt',
  '../crates/weird-agrv2k/data/NOTICE',
  'node_modules/@bjorn3/browser_wasi_shim/LICENSE-MIT',
  'node_modules/@fontsource-variable/rubik/LICENSE',
  'node_modules/@fontsource/sometype-mono/LICENSE',
  'node_modules/monaco-editor/ThirdPartyNotices.txt',
  'node_modules/@scalar/api-reference/LICENSE',
  'node_modules/@scalar/api-reference/THIRD_PARTY_NOTICES',
]
writeFileSync('dist/licenses.txt', notices.map((path) => readFileSync(path, 'utf8')).join('\n\n'))

const files = readdirSync('dist', { recursive: true, withFileTypes: true })
  .filter((f) => f.isFile() && f.name !== 'offline.js')
  .map((f) => f.parentPath.slice(4) + '/' + f.name)
  .sort()
for (const asset of [
  'manifest.json',
  'headers.json',
  'fabric-engine.pack',
  'fabric-data.pack',
  'chiare.json',
  'diretta.json',
  'micropython.json',
  'check.wasm',
  'rustc.pack',
  'diretta-rust-flash.json',
  ...['imc', 'imac'].flatMap((arch) => [arch + '-core.pack', arch + '-compiler_builtins.pack']),
  ...['chiare', 'diretta'].flatMap((board) => [board + '-rust.json', board + '-embassy.json']),
]) {
  if (!files.includes('/' + asset))
    throw Error('Missing ' + asset + '. Run pnpm prepare:compiler before building.')
}
const hashes = {},
  parts = {}
const digest = (data) => createHash('sha256').update(data).digest('hex')
const limit = 12 * 1024 * 1024
for (const path of files) {
  let bytes = readFileSync('dist' + path)
  // The service worker joins and unpacks these. Packs are compressed already.
  const compress = bytes.length > limit / 3 && /\.(wasm|tar)$/.test(path)
  if (compress) bytes = gzipSync(bytes, { level: 9 })
  else if (bytes.length <= limit) {
    hashes[path] = digest(bytes)
    continue
  }
  parts[path] = []
  for (let offset = 0; offset < bytes.length; offset += limit) {
    const chunk = bytes.subarray(offset, offset + limit)
    const key = path + '.' + digest(chunk) + '.part'
    hashes[key] = digest(chunk)
    parts[path].push(key)
    writeFileSync('dist' + key, chunk)
  }
  unlinkSync('dist' + path)
}
const code =
  'const hashes=' +
  JSON.stringify(hashes) +
  ', parts=' +
  JSON.stringify(parts) +
  '\n' +
  readFileSync('service-worker.js', 'utf8')
writeFileSync('dist/offline.js', 'const version="weirdware-' + digest(code) + '"\n' + code)
writeFileSync(
  'dist/_headers',
  `/*
  Cache-Control: public, max-age=0, must-revalidate, no-transform
  Cross-Origin-Opener-Policy: same-origin
  Cross-Origin-Embedder-Policy: require-corp
  X-Content-Type-Options: nosniff
  Referrer-Policy: no-referrer
  Content-Security-Policy: frame-ancestors 'none'; base-uri 'none'; object-src 'none'; script-src 'self' 'wasm-unsafe-eval' blob:; worker-src 'self' blob:
/offline.js
  Cache-Control: no-cache
`,
)
// Keep API reference JavaScript same-origin and out of the IDE offline pack.
cpSync('node_modules/@scalar/api-reference/dist/browser/standalone.js', 'dist/scalar.js')
