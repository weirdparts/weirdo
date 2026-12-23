import { DurableObject } from 'cloudflare:workers'
import { body, json, random } from './common'

const methods = [
  ['list_files', 'List source paths and workspace revision.'],
  ['read_file', 'Read one source file.', 'path'],
  [
    'replace_file',
    'Request replacement of an existing source file at a specific revision. Requires local approval.',
    'path',
    'revision',
    'text',
  ],
  ['build', 'Build in the open browser tab.'],
  ['diagnostics', 'Read current IDE diagnostics.'],
  ['serial_tail', 'Request recent serial output. Requires local approval.'],
  [
    'request_program',
    'Ask the user to review a verified image. Only the user can program the board.',
  ],
]
const tools = methods.map(([name, description, ...required]) => ({
  name,
  description,
  inputSchema: {
    type: 'object',
    additionalProperties: false,
    required,
    properties: Object.fromEntries(
      required.map((key) => [key, { type: key === 'revision' ? 'integer' : 'string' }]),
    ),
  },
}))
type Rpc = {
  jsonrpc: string
  id?: number | string
  method: string
  params?: { name?: string; arguments?: Record<string, unknown>; protocolVersion?: string }
}

// The server creates a new, unguessable session for each browser socket.
// The external credential can only send MCP POSTs to the existing session.
export async function assistantRoute(r: Request, env: Env) {
  const u = new URL(r.url),
    origin = r.headers.get('Origin')
  if (u.origin !== env.APP_ORIGIN || (origin !== null && origin !== u.origin))
    return json({ error: 'Invalid origin' }, 403)
  const pairing = u.pathname === '/api/assistant'
  if (
    pairing &&
    (r.method !== 'GET' ||
      origin !== u.origin ||
      r.headers.get('Upgrade')?.toLowerCase() !== 'websocket')
  )
    return json({ error: 'Expected a local WebSocket' }, 403)
  if (!pairing && r.method !== 'POST')
    return new Response(null, { status: 405, headers: { Allow: 'POST' } })
  const key = pairing
    ? random()
    : r.headers.get('Authorization')?.match(/^Bearer ([0-9a-f]{64})$/)?.[1]
  if (!key) return json({ error: 'Pair from the IDE.' }, 401, { 'WWW-Authenticate': 'Bearer' })
  if (!pairing && !r.headers.get('Content-Type')?.match(/^application\/json(?:;|$)/i))
    return json({ error: 'Expected JSON' }, 415)
  const stub = env.ASSISTANTS.getByName(key)
  return stub.fetch(
    new Request(r, {
      headers: pairing
        ? { Upgrade: 'websocket', 'X-Pair': key }
        : { 'Content-Type': 'application/json' },
    }),
  )
}

export class Assistant extends DurableObject<Env> {
  private socket?: WebSocket
  private pending?: { id: string; finish: (text: string, error: boolean) => void }
  private expires = 0
  private close() {
    this.pending?.finish('Disconnected', true)
    this.socket?.close(1000, 'Revoked')
    this.socket = undefined
  }
  async fetch(r: Request) {
    if (new URL(r.url).pathname === '/api/assistant') {
      if (this.socket) return json({ error: 'Already paired' }, 409)
      const [client, server] = Object.values(new WebSocketPair())
      server.accept()
      this.socket = server
      this.expires = Date.now() + 3600000
      server.addEventListener('close', () => this.close())
      server.addEventListener('error', () => this.close())
      server.addEventListener('message', ({ data }) => {
        if (typeof data !== 'string' || data.length > 512000) return this.close()
        try {
          const msg = JSON.parse(data)
          if (msg.id === this.pending?.id && typeof msg.text === 'string')
            this.pending?.finish(msg.text, !!msg.error)
        } catch {
          this.close()
        }
      })
      server.send(JSON.stringify({ token: r.headers.get('X-Pair'), expires: this.expires }))
      setTimeout(() => this.close(), 3600000)
      return new Response(null, { status: 101, webSocket: client })
    }
    if (!this.socket || Date.now() >= this.expires) return json({ error: 'Session closed' }, 401)
    let rpc: Rpc
    try {
      rpc = await body<Rpc>(r, 256 * 1024)
    } catch {
      return json(
        { jsonrpc: '2.0', id: null, error: { code: -32700, message: 'Invalid JSON' } },
        400,
      )
    }
    if (rpc?.jsonrpc !== '2.0' || typeof rpc.method !== 'string')
      return json(
        { jsonrpc: '2.0', id: null, error: { code: -32600, message: 'Invalid request' } },
        400,
      )
    const { id, method, params } = rpc
    if (id === undefined) return new Response(null, { status: 202 })
    const result = (result: unknown) => json({ jsonrpc: '2.0', id, result })
    const fail = (code: number, message: string) =>
      json({ jsonrpc: '2.0', id, error: { code, message } })
    if (method === 'initialize') {
      const versions = ['2025-11-25', '2025-06-18', '2025-03-26']
      return result({
        protocolVersion: versions.find((v) => v === params?.protocolVersion) ?? versions[0],
        capabilities: { tools: {} },
        serverInfo: { name: 'weirdware-ide', version: '0.1.0' },
      })
    }
    if (method === 'ping') return result({})
    if (method === 'tools/list') return result({ tools })
    if (method !== 'tools/call') return fail(-32601, 'Unknown method')
    const tool = tools.find((t) => t.name === params?.name)
    const args = params?.arguments ?? {}
    if (
      !tool ||
      typeof args !== 'object' ||
      Array.isArray(args) ||
      Object.keys(args).length !== tool.inputSchema.required.length ||
      tool.inputSchema.required.some((k) =>
        k === 'revision' ? !Number.isSafeInteger(args[k]) : typeof args[k] !== 'string',
      )
    )
      return fail(-32602, 'Invalid tool arguments')
    if (!this.socket || Date.now() >= this.expires) return fail(-32000, 'Session expired')
    if (this.pending) return fail(-32000, 'Complete the previous request first.')
    const socket = this.socket
    return new Promise<Response>((resolve) => {
      const id = random()
      const finish = (text: string, isError: boolean) => {
        clearTimeout(timer)
        this.pending = undefined
        resolve(result({ content: [{ type: 'text', text }], isError }))
      }
      const timer = setTimeout(() => {
        finish('IDE timed out', true)
        socket.send(JSON.stringify({ cancel: id }))
      }, 90000)
      this.pending = { id, finish }
      try {
        socket.send(JSON.stringify({ id, name: tool.name, args }))
      } catch {
        finish('Session closed', true)
      }
    })
  }
}
