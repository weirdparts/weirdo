// The packager prepends the version, asset hashes and chunk map.
const notices = ['/licenses.txt', '/client-licenses.txt']
const shell = Object.keys(hashes).filter(
  (p) => p.startsWith('/assets/') || p === '/index.html' || notices.includes(p),
)
// The FPGA tools download when a project first builds its own circuit, and
// Python when it first runs a Python testbench.
const tools = Object.keys(hashes).filter(
  (p) => !shell.includes(p) && !/^\/(yosys\/|python\/|fabric-)/.test(p),
)
async function sha256(bytes) {
  const hash = await crypto.subtle.digest('SHA-256', bytes)
  return Array.from(new Uint8Array(hash), (b) => b.toString(16).padStart(2, '0')).join('')
}
/** The caches of earlier versions, oldest first. */
const earlier = async () =>
  (await caches.keys()).filter((name) => name.startsWith('weirdware-') && name !== version)
async function cached(path) {
  const cache = await caches.open(version)
  const hit = await cache.match(path)
  if (hit) return hit
  const r = await fetch(path === '/index.html' ? '/' : path, { cache: 'reload', redirect: 'error' })
  if (!r.ok) throw Error('Could not download ' + path)
  const bytes = await r.arrayBuffer()
  if ((await sha256(bytes)) !== hashes[path]) {
    // The server has another version already. Get it, and the page says to reload.
    void self.registration.update()
    throw Error('Weirdo was updated. Reload to use the new version.')
  }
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
/** Take the downloaded tools that did not change from the version before. */
async function keepTools() {
  const cache = await caches.open(version)
  for (const name of await earlier()) {
    const old = await caches.open(name)
    for (const request of await old.keys()) {
      const path = new URL(request.url).pathname
      if (shell.includes(path) || !Object.hasOwn(hashes, path) || (await cache.match(path)))
        continue
      const response = await old.match(request)
      if ((await sha256(await response.clone().arrayBuffer())) === hashes[path])
        await cache.put(path, response)
    }
  }
}
// Start at once. Otherwise the last version stays until every tab closes, even
// after a reload, while the server no longer has its files.
self.addEventListener('install', (e) =>
  e.waitUntil(
    (async () => {
      await install(shell)
      await keepTools()
      await self.skipWaiting()
    })(),
  ),
)
self.addEventListener('activate', (e) =>
  e.waitUntil(
    (async () => {
      // Open tabs still load parts of the version before. Drop the rest.
      const old = await earlier()
      const last = old.pop()
      for (const name of old) await caches.delete(name)
      if (last) {
        const cache = await caches.open(last)
        for (const request of await cache.keys())
          if (!new URL(request.url).pathname.startsWith('/assets/')) await cache.delete(request)
      }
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
  else if (path.startsWith('/assets/'))
    e.respondWith(caches.match(path).then((hit) => hit ?? fetch(e.request)))
})
