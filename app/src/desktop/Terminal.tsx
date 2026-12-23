import { useEffect, useRef, useState } from 'react'
import { Channel } from '@tauri-apps/api/core'
import { Ghostty, Terminal, FitAddon } from 'ghostty-web'
import wasm from 'ghostty-web/ghostty-vt.wasm?url'
import { command } from './bridge'
import { Plus, Columns2, X } from 'lucide-react'
import type { Actions } from '../shell'
let engine: Promise<Ghostty> | undefined
function Pane({ id, focus, active }: { id: string; focus: number; active: boolean }) {
  const host = useRef<HTMLDivElement>(null)
  const terminal = useRef<Terminal | null>(null)
  const [error, setError] = useState('')
  useEffect(() => {
    const el = host.current!
    let closed = false,
      key: number | undefined,
      observer: ResizeObserver | undefined
    const fail = (err: unknown) => {
      if (!closed) setError(String(err))
    }
    async function start() {
      const ghostty = await (engine ??= Ghostty.load(wasm))
      if (closed) return
      const term = (terminal.current = new Terminal({
        ghostty,
        fontFamily: 'Sometype Mono, monospace',
        fontSize: 14,
        scrollback: 10000,
        cursorBlink: true,
        cursorStyle: 'bar',
        theme: {
          background: '#13211c',
          foreground: '#edf5ee',
          cursor: '#94dfb9',
          selectionBackground: '#36594d',
        },
      }))
      const fit = new FitAddon()
      term.loadAddon(fit)
      term.open(el)
      if (el.clientWidth) fit.fit()
      const output = new Channel<number[]>()
      output.onmessage = (data) => {
        if (!closed) {
          if (data.length) term.write(new Uint8Array(data))
          else setError('Shell exited. Open a new terminal to continue.')
        }
      }
      key = await command<number>('terminal_open', { id, cols: term.cols, rows: term.rows, output })
      if (closed) {
        void command('terminal_close', { key })
        return
      }
      let writes = Promise.resolve()
      term.onData((data) => {
        writes = writes.then(() => command<void>('terminal_write', { key, data })).catch(fail)
      })
      term.onResize(
        ({ cols, rows }) => void command('terminal_resize', { key, cols, rows }).catch(fail),
      )
      observer = new ResizeObserver(() => {
        if (el.clientWidth) fit.fit()
      })
      observer.observe(el)
      term.focus()
    }
    start().catch(fail)
    return () => {
      closed = true
      observer?.disconnect()
      terminal.current?.dispose()
      terminal.current = null
      if (key) void command('terminal_close', { key })
    }
  }, [id])
  useEffect(() => {
    if (active) terminal.current?.focus()
  }, [focus, active])
  return (
    <div className="flex-1 min-w-0 h-full relative">
      <div className="h-full" ref={host} />
      {error && (
        <span className="absolute inset-x-0 bottom-0 bg-red-950 text-white px-3">{error}</span>
      )}
    </div>
  )
}
export default function Shell({
  actions,
  visible,
  focus,
}: {
  actions: Actions
  visible: boolean
  focus: number
}) {
  const id = actions.workspace.id
  const counter = useRef(1)
  const [tabs, setTabs] = useState([1]),
    [tab, setTab] = useState(1),
    [split, setSplit] = useState(false)
  const add = () => {
    const n = ++counter.current
    setTabs([...tabs, n])
    setTab(n)
  }
  return (
    <div className="terminal-host h-full flex flex-col" hidden={!visible}>
      <div className="flex items-center gap-2 px-3">
        {tabs.map((n) => (
          <button key={n} aria-pressed={tab === n} onClick={() => setTab(n)}>
            Shell {n}
          </button>
        ))}
        <button title="New terminal" onClick={add}>
          <Plus size={15} />
        </button>
        <button
          title="Split terminal"
          aria-pressed={split}
          onClick={() => {
            if (tabs.length === 1) add()
            setSplit(!split)
          }}
        >
          <Columns2 size={15} />
        </button>
        <button
          title="Close terminal"
          onClick={() => {
            const keep = tabs.filter((n) => n !== tab)
            if (!keep.length) keep.push(++counter.current)
            setTabs(keep)
            setTab(keep.at(-1)!)
            if (keep.length === 1) setSplit(false)
          }}
        >
          <X size={15} />
        </button>
      </div>
      <div className="flex flex-1 min-h-0 bg-[#13211c] px-2 py-1 gap-2">
        {tabs.map((n) => (
          <div
            key={n}
            className="flex-1 min-w-0"
            hidden={tab !== n && (!split || tabs.find((t) => t !== tab) !== n)}
          >
            <Pane id={id} focus={focus} active={visible && tab === n} />
          </div>
        ))}
      </div>
    </div>
  )
}
