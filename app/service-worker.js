// The packager prepends the version, asset hashes and chunk map.
const notices = ['/licenses.txt', '/client-licenses.txt']
const shell = Object.keys(hashes).filter(
  (p) => p.startsWith('/assets/') || p === '/index.html' || notices.includes(p),
)
// The FPGA tools download when a project first builds its own circuit.
const tools = Object.keys(hashes).filter(
  (p) => !shell.includes(p) && !p.startsWith('/yosys/') && !p.startsWith('/fabric-'),
)
async function cached(path) {
  const cache = await caches.open(version)
  const hit = await cache.match(path)
  if (hit) return hit
  const r = await fetch(path === '/index.html' ? '/' : path, { cache: 'reload', redirect: 'error' })
  if (!r.ok) throw Error('Could not download ' + path)
  const bytes = await r.arrayBuffer()
  const hash = await crypto.subtle.digest('SHA-256', bytes)
  if (
    Array.from(new Uint8Array(hash), (b) => b.toString(16).padStart(2, '0')).join('') !==
    hashes[path]
  )
    throw Error('Compiler changed. Close other IDE tabs and reload.')
  const headers = new Headers(r.headers)
  headers.delete('Content-Encoding')
  headers.set('Content-Length', String(bytes.byteLength))
  const response = new Response(bytes, { headers })
  await cache.put(path, response.clone())
  return response
}
async function install(paths) {
  // Bound memory while storing large compiler parts.
  for (let i = 0; i < paths.length; i += 3) await Promise.all(paths.slice(i, i + 3).map(cached))
}
self.addEventListener('install', (e) => e.waitUntil(install(shell)))
self.addEventListener('activate', (e) =>
  e.waitUntil(
    (async () => {
      for (const name of await caches.keys())
        if (name.startsWith('weirdware-') && name !== version) await caches.delete(name)
      await self.clients.claim()
    })(),
  ),
)
self.addEventListener('message', (e) => {
  if (!e.ports[0] || !['status', 'install'].includes(e.data)) return
  e.waitUntil(
    (async () => {
      try {
        if (e.data === 'install') await install(tools)
        const store = await caches.open(version)
        const paths = new Set((await store.keys()).map((r) => new URL(r.url).pathname))
        e.ports[0].postMessage(tools.every((p) => paths.has(p)))
      } catch {
        e.ports[0].postMessage(false)
      }
    })(),
  )
})
self.addEventListener('fetch', (e) => {
  const url = new URL(e.request.url)
  if (
    e.request.method !== 'GET' ||
    url.origin !== location.origin ||
    url.pathname.startsWith('/api/') ||
    url.pathname === '/mcp'
  )
    return
  const path =
    e.request.mode === 'navigate' && !notices.includes(url.pathname) ? '/index.html' : url.pathname
  if (Object.hasOwn(parts, path)) {
    const queue = [...parts[path]]
    const stream = new ReadableStream({
      async pull(controller) {
        const p = queue.shift()
        if (!p) return controller.close()
        controller.enqueue(new Uint8Array(await (await cached(p)).arrayBuffer()))
      },
    })
    const packed = /\.(wasm|tar)$/.test(path)
    e.respondWith(
      new Response(packed ? stream.pipeThrough(new DecompressionStream('gzip')) : stream, {
        headers: {
          'Content-Type': path.endsWith('.wasm') ? 'application/wasm' : 'application/octet-stream',
        },
      }),
    )
  } else if (Object.hasOwn(hashes, path)) e.respondWith(cached(path))
})
