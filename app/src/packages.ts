// Downloads are explicit 'add' operations. The compiler itself never fetches
// dependencies. Each selected library becomes editable project source.
import type { Plan } from './cli'
import { validLibrary, type Files } from './workspace'
import { unzipSync } from 'fflate'

const index = 'https://downloads.arduino.cc/libraries/library_index.json.gz'
const cacheName = 'weirdo-arduino-archives-v1'
type Entry = { name: string; version: string; url: string; checksum: string }

async function bytes(response: Response, limit: number) {
  const reader = response.body?.getReader()
  if (!reader) throw Error('Empty package response.')
  const chunks: Uint8Array[] = []
  let size = 0
  for (;;) {
    const { done, value } = await reader.read()
    if (done) break
    size += value.length
    if (size > limit) {
      await reader.cancel()
      throw Error('Package exceeds the browser size limit.')
    }
    chunks.push(value)
  }
  const output = new Uint8Array(size)
  let offset = 0
  for (const block of chunks) {
    output.set(block, offset)
    offset += block.length
  }
  return output
}

export async function fetchLibrary(
  request: Extract<Plan, { action: 'fetch' }>,
  signal: AbortSignal,
) {
  const { folder, name, version, offline } = request
  const cache = await caches.open(cacheName)
  async function get(url: string, checksum?: string) {
    const address = new URL(url)
    if (address.protocol !== 'https:' || address.username || address.password)
      throw Error('Expected an HTTPS package URL.')
    const cached = await cache.match(url)
    if (!cached && offline) throw Error('Package is not cached. Omit --offline to download it.')
    const response =
      cached ??
      (await fetch(address, { credentials: 'omit', referrerPolicy: 'no-referrer', signal }))
    if (!response.ok) throw Error('Package download failed (' + response.status + ').')
    const data = await bytes(response, 8 * 1024 * 1024)
    if (checksum) {
      const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', data))
      const hex = Array.from(digest, (b) => b.toString(16).padStart(2, '0')).join('')
      if (checksum.toLowerCase() !== 'sha-256:' + hex) {
        await cache.delete(url)
        throw Error('Arduino library checksum mismatch.')
      }
    }
    if (!cached) await cache.put(url, new Response(data))
    return data
  }
  let url = request.url,
    checksum: string | undefined
  if (!url) {
    const compressed = await get(index)
    const stream = new Blob([compressed]).stream().pipeThrough(new DecompressionStream('gzip'))
    const text = await bytes(new Response(stream), 128 * 1024 * 1024)
    const { libraries }: { libraries: Entry[] } = JSON.parse(new TextDecoder().decode(text))
    const matches = libraries.filter(
      (e) =>
        e.name === name && (version ? e.version === version : /^\d+\.\d+\.\d+$/.test(e.version)),
    )
    const entry = matches.sort((a, b) =>
      b.version.localeCompare(a.version, 'en', { numeric: true }),
    )[0]
    if (!entry) throw Error('No matching Arduino library. Specify Name@version or use --path.')
    url = entry.url.replace(/^http:/, 'https:')
    if (!/^SHA-256:[a-f0-9]{64}$/i.test(entry.checksum)) throw Error('Missing registry checksum.')
    checksum = entry.checksum
  }
  const archive = await get(url, checksum)
  let total = 0
  const names = new Set<string>()
  const files: Files = {}
  let root: string | undefined
  const entries = unzipSync(archive, {
    filter: (entry) => {
      if (entry.name.endsWith('/')) return false
      const parts = entry.name.split('/')
      if (parts.some((p) => !p || p === '..' || p === '.' || p.includes('\\')))
        throw Error('Invalid package path.')
      const top = parts.shift()
      const path = parts.join('/')
      if (
        !path.startsWith('src/') &&
        path !== 'library.properties' &&
        !/^(LICENSE|COPYING|NOTICE)(\.(txt|md))?$/i.test(path)
      )
        return false
      if (root !== undefined && root !== top) throw Error('Expected a single library per ZIP.')
      root = top
      const key = folder + '/' + path
      if (!validLibrary.test(key) || names.has(key.toLowerCase()))
        throw Error('Unsupported or duplicate library file: ' + path)
      names.add(key.toLowerCase())
      total += entry.originalSize
      if (names.size > 250 || entry.originalSize > 1048576 || total > 8388608)
        throw Error('Library exceeds project limits.')
      return true
    },
  })
  for (const [key, data] of Object.entries(entries)) {
    files[folder + key.slice(key.indexOf('/'))] = new TextDecoder('utf-8', { fatal: true }).decode(
      data,
    )
  }
  if (
    !files[folder + '/library.properties'] ||
    !Object.keys(files).some((k) => k.startsWith(folder + '/src/'))
  )
    throw Error('Expected an Arduino ZIP with library.properties and src/.')
  return files
}

export async function prune() {
  return (await caches.delete(cacheName))
    ? 'Removed cached library downloads. Project sources and the offline compiler are unchanged.'
    : 'No cached library downloads.'
}
