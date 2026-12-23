import { useEffect, useRef, useState } from 'react'
import { Channel } from '@tauri-apps/api/core'
import { Ghostty, Terminal, FitAddon } from 'ghostty-web'
import wasm from 'ghostty-web/ghostty-vt.wasm?url'
import { command } from './bridge'
import { Plus, Columns2, X } from 'lucide-react'
import type { Actions } from '../shell'
let engine: Promise<Ghostty> | undefined
function Pane({
  id,
  focus,
  active,
  profile,
}: {
  id: string
  focus: number
  active: boolean
  profile: string
}) {
  const [search, find] = useState<string>()
  const [match, mark] = useState('')
  const position = useRef(-1)
  function locate(needle: string, direction: number) {
    const term = terminal.current
    if (!term) return
    const buffer = term.buffer.active
    const hits: [number, number][] = []
    if (needle)
      for (let row = 0; row < buffer.length; row++) {
        const line = buffer.getLine(row)?.translateToString(true).toLowerCase() ?? ''
        for (
          let at = line.indexOf(needle.toLowerCase());
          at >= 0;
          at = line.indexOf(needle.toLowerCase(), at + needle.length)
        )
          hits.push([row, at])
      }
    if (!hits.length) {
      mark(needle ? 'No results' : '')
      term.clearSelection()
      return
    }
    const i = (position.current = direction
      ? (position.current + direction + hits.length) % hits.length
      : hits.length - 1)
    const [row, col] = hits[i]
    term.scrollToLine(Math.max(0, row - Math.floor(term.rows / 2)))
    term.select(col, row, needle.length)
    mark(i + 1 + ' / ' + hits.length)
  }
  function dismiss() {
    find(undefined)
    terminal.current?.clearSelection()
    terminal.current?.focus()
  }
  useEffect(() => {
    if (!active) return
    const show = () => find('')
    const onKey = (e: KeyboardEvent) => {
      if (
        e.key.toLowerCase() === 'f' &&
        (e.metaKey || (e.ctrlKey && e.shiftKey)) &&
        (e.target as HTMLElement)?.closest('.terminal-host')
      ) {
        e.preventDefault()
        e.stopImmediatePropagation()
        show()
      }
    }
    window.addEventListener('terminal-find', show)
    window.addEventListener('keydown', onKey, true)
    return () => {
      window.removeEventListener('terminal-find', show)
      window.removeEventListener('keydown', onKey, true)
    }
  }, [active])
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
      // ConPTY can ask Ghostty for the cursor position before terminal_open
      // returns. Queue replies and keystrokes until the session has a key.
      const opened = command<number>('terminal_open', {
        id,
        cols: term.cols,
        rows: term.rows,
        output,
        profile,
      })
      let writes = Promise.resolve()
      term.onData((data) => {
        writes = writes
          .then(async () => {
            const session = await opened
            if (!closed) await command<void>('terminal_write', { key: session, data })
          })
          .catch(fail)
      })
      key = await opened
      if (closed) {
        void command('terminal_close', { key })
        return
      }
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
  }, [id, profile])
  useEffect(() => {
    if (active) terminal.current?.focus()
  }, [focus, active])
  return (
    <div className="flex-1 min-w-0 h-full relative">
      <div className="h-full" ref={host} />
      {search !== undefined && (
        <div className="absolute right-3 top-1 p-2 bg-white text-black shadow-md flex items-center gap-2 z-10">
          <input
            autoFocus
            value={search}
            aria-label="Find in terminal"
            onChange={(e) => {
              find(e.target.value)
              locate(e.target.value, 0)
            }}
            onKeyDown={(e) => {
              e.stopPropagation()
              if (e.key === 'Enter') locate(search, e.shiftKey ? -1 : 1)
              if (e.key === 'Escape') dismiss()
            }}
          />
          <span role="status">{match}</span>
          <button title="Previous match" onClick={() => locate(search, -1)}>
            ↑
          </button>
          <button title="Next match" onClick={() => locate(search, 1)}>
            ↓
          </button>
          <button title="Close search" onClick={dismiss}>
            ×
          </button>
        </div>
      )}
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
  const [profiles, setProfiles] = useState<string[]>([])
  const [preferred, setPreferred] = useState('Default')
  const selections = useRef(new Map<number, string>())
  useEffect(() => {
    void command<string[]>('profiles').then((names) => {
      const saved = localStorage.getItem('weirdware-shell') || 'Default'
      const choice = names.includes(saved) ? saved : 'Default'
      selections.current.set(1, choice)
      setPreferred(choice)
      setProfiles(names)
    })
  }, [])
  const counter = useRef(1)
  const [tabs, setTabs] = useState([1]),
    [tab, setTab] = useState(1),
    [split, setSplit] = useState(false)
  if (!profiles.length) return null
  const add = () => {
    const n = ++counter.current
    selections.current.set(n, preferred)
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
        <select
          aria-label="Shell for new terminals"
          title="Shell for new terminals"
          value={preferred}
          onChange={(e) => {
            setPreferred(e.target.value)
            localStorage.setItem('weirdware-shell', e.target.value)
          }}
        >
          {profiles.map((name) => (
            <option key={name}>{name}</option>
          ))}
        </select>
        <button
          title="Find in terminal"
          onClick={() => window.dispatchEvent(new Event('terminal-find'))}
        >
          Find
        </button>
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
            <Pane
              profile={selections.current.get(n) ?? 'Default'}
              id={id}
              focus={focus}
              active={visible && tab === n}
            />
          </div>
        ))}
      </div>
    </div>
  )
}
