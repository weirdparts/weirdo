export function json(value: unknown, status = 200, headers: Record<string, string> = {}) {
  return Response.json(value, {
    status,
    headers: { 'Cache-Control': 'no-store', 'X-Content-Type-Options': 'nosniff', ...headers },
  })
}
export async function body<T>(r: Request | Response, limit = 4 * 1024 * 1024): Promise<T> {
  if (!r.body) throw Error('Empty body')
  const reader = r.body.getReader()
  let n = 0,
    s = ''
  const decoder = new TextDecoder('utf-8', { fatal: true })
  try {
    for (;;) {
      const { value, done } = await reader.read()
      if (done) break
      n += value.byteLength
      if (n > limit) throw Error('Payload too large')
      s += decoder.decode(value, { stream: true })
    }
    return JSON.parse(s + decoder.decode())
  } finally {
    await reader.cancel()
  }
}
export function random() {
  const a = crypto.getRandomValues(new Uint8Array(32))
  return Array.from(a, (b) => b.toString(16).padStart(2, '0')).join('')
}
export function b64(text: string) {
  const bytes = new TextEncoder().encode(text)
  let raw = ''
  for (let i = 0; i < bytes.length; i += 8192)
    raw += String.fromCharCode(...bytes.subarray(i, i + 8192))
  return btoa(raw)
}
