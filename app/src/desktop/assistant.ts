import { Channel } from '@tauri-apps/api/core'
import { dispatch, type Rpc } from '../../mcp-tools'
import { command } from './bridge'

// Adapt the local JSON-RPC transport to the same review flow as the web IDE.
export class LocalAssistant {
  readyState: number = WebSocket.CONNECTING
  onmessage?: (event: MessageEvent) => void
  onclose?: () => void
  onerror?: () => void
  private key?: string
  private pending?: { id: string; timer: number; result: (v: unknown) => void }

  constructor(id: string) {
    const output = new Channel<string>()
    output.onmessage = (line) => {
      if (!line) return this.onclose?.()
      if (this.readyState !== WebSocket.OPEN) return
      let rpc: Rpc
      try {
        rpc = JSON.parse(line)
      } catch {
        return this.write({
          jsonrpc: '2.0',
          id: null,
          error: { code: -32700, message: 'Invalid JSON' },
        })
      }
      if (rpc?.jsonrpc !== '2.0' || typeof rpc.method !== 'string')
        return this.write({
          jsonrpc: '2.0',
          id: null,
          error: { code: -32600, message: 'Invalid request' },
        })
      if (rpc.id === undefined) return
      const base = { jsonrpc: '2.0', id: rpc.id }
      const result = (value: unknown) => this.write({ ...base, result: value })
      const fail = (code: number, message: string) =>
        this.write({ ...base, error: { code, message } })
      dispatch(rpc, result, fail, (name, args) => {
        if (this.pending) return fail(-32000, 'Complete the previous request first.')
        const id = crypto.randomUUID()
        const timer = window.setTimeout(() => {
          this.pending = undefined
          this.receive({ cancel: id })
          fail(-32000, 'IDE timed out')
        }, 90000)
        this.pending = { id, timer, result }
        this.receive({ id, name, args })
      })
    }
    void command<[string, string]>('pair_assistant', { id, output })
      .then(([pair, exe]) => {
        this.key = pair.split('.')[1]
        if (this.readyState === WebSocket.CLOSED) return this.close()
        this.readyState = WebSocket.OPEN
        this.receive({
          token: JSON.stringify(
            { mcpServers: { weirdware: { command: exe, env: { WEIRDWARE_PAIR: pair } } } },
            null,
            2,
          ),
        })
      })
      .catch(() => {
        this.onerror?.()
        this.onclose?.()
      })
  }
  private receive(data: unknown) {
    this.onmessage?.(new MessageEvent('message', { data: JSON.stringify(data) }))
  }
  private write(value: unknown) {
    void command('assistant_reply', { key: this.key, line: JSON.stringify(value) }).catch(() =>
      this.onclose?.(),
    )
  }
  send(data: string) {
    const { id, text, error } = JSON.parse(data)
    if (!this.pending || this.pending.id !== id) return
    clearTimeout(this.pending.timer)
    this.pending.result({ content: [{ type: 'text', text }], isError: error })
    this.pending = undefined
  }
  close() {
    this.readyState = WebSocket.CLOSED
    clearTimeout(this.pending?.timer)
    if (this.key) void command('assistant_reply', { key: this.key, line: null }).catch(() => {})
    this.key = undefined
  }
}
