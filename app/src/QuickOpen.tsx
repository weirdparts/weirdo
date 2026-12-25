import { useEffect, useRef, useState, type ReactNode } from 'react'
import { Braces, CornerDownLeft, SquareTerminal } from 'lucide-react'
import { FileIcon, nameOf } from './Explorer'
import type { SymbolInfo } from './symbols'
export type Command = {
  label: string
  detail?: string
  keys?: string
  run: () => void
  disabled?: boolean
  /** Only listed once the search asks for it. */
  extra?: boolean
}
export type Location = { path: string; line: number; column: number; length?: number }
type Row = Command & { id: string; path?: string; recent?: boolean }

const recentKey = 'weirdo:recent-commands'
function recentCommands(): string[] {
  try {
    const saved = JSON.parse(localStorage.getItem(recentKey) ?? '[]')
    return Array.isArray(saved) ? saved.filter((s) => typeof s === 'string') : []
  } catch {
    return []
  }
}

// Favor contiguous filename matches, then allow abbreviated paths.
function rank(text: string, query: string): { score: number; hits: number[] } {
  const value = text.toLowerCase()
  const exact = value.indexOf(query)
  if (exact >= 0)
    return { score: exact, hits: Array.from({ length: query.length }, (_, i) => exact + i) }
  const hits: number[] = []
  let i = 0
  for (const c of query) {
    i = value.indexOf(c, i) + 1
    if (!i) return { score: Infinity, hits: [] }
    hits.push(i - 1)
  }
  return { score: 1000 + i, hits }
}
function Highlighted({ text, hits }: { text: string; hits: number[] }): ReactNode {
  const marked = new Set(hits)
  return [...text].map((c, i) => (marked.has(i) ? <b key={i}>{c}</b> : c))
}

const modes = {
  '>': { title: 'Run a command', empty: 'No matching commands' },
  '@': { title: 'Go to symbol', empty: 'No matching symbols' },
  '': { title: 'Go to file', empty: 'No matching files' },
}

export default function QuickOpen({
  initial,
  files,
  current,
  commands,
  symbols,
  open,
  go,
  close,
}: {
  initial: string
  files: string[]
  current?: string
  commands: Command[]
  symbols: SymbolInfo[]
  open: (path: string) => void
  go: (location: Location) => void
  close: (restore: boolean) => void
}) {
  const [input, setInput] = useState(initial)
  const [index, setIndex] = useState(0)
  const [recent] = useState(recentCommands)
  const list = useRef<HTMLDivElement>(null)
  const mode = input[0] === '>' || input[0] === '@' ? input[0] : ''
  const address = !mode && input.match(/:(\d*)(?::(\d+))?$/)
  const query = (mode ? input.slice(1) : address ? input.slice(0, address.index) : input)
    .trim()
    .toLowerCase()
  let rows: Row[]
  if (mode === '>') {
    rows = commands.map((c) => ({ ...c, id: c.label, recent: recent.includes(c.label) }))
    if (!query)
      rows.sort(
        (a, b) =>
          (a.recent ? recent.indexOf(a.id) : Infinity) -
            (b.recent ? recent.indexOf(b.id) : Infinity) || 0,
      )
  } else if (mode === '@')
    rows = symbols.map((s) => ({
      id: s.path + ':' + s.line + ':' + s.column,
      label: s.name,
      detail: s.path + ':' + s.line,
      run: () => go(s),
    }))
  else if (address && !query)
    rows = current
      ? [
          {
            id: 'line',
            label: 'Go to line ' + (address[1] || 1) + ' in ' + current,
            run: () =>
              go({ path: current, line: +address[1] || 1, column: Number(address[2]) || 1 }),
          },
        ]
      : []
  else
    rows = files.map((path) => ({
      id: path,
      label: path,
      path,
      run: () =>
        address
          ? go({ path, line: +address[1] || 1, column: Number(address[2]) || 1 })
          : open(path),
    }))
  const matches = rows
    .filter((c) => !c.disabled && (query || !c.extra))
    .map((c) => ({ c, ...(address && !query ? { score: 0, hits: [] } : rank(c.label, query)) }))
    .filter((m) => isFinite(m.score))
    .sort((a, b) => a.score - b.score)
  const selected = Math.min(index, matches.length - 1)
  useEffect(() => {
    list.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: 'nearest' })
  }, [selected, input])
  function choose(row: Row) {
    if (mode === '>')
      localStorage.setItem(
        recentKey,
        JSON.stringify([row.id, ...recentCommands().filter((id) => id !== row.id)].slice(0, 5)),
      )
    close(false)
    row.run()
  }
  const title = address && !query ? 'Go to line' : modes[mode].title
  return (
    <div
      className="quick-open"
      onBlur={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget)) close(false)
      }}
    >
      <input
        autoFocus
        role="combobox"
        aria-label={title}
        aria-controls="matches"
        aria-expanded="true"
        aria-activedescendant={selected < 0 ? undefined : 'match-' + selected}
        placeholder="Find a file by name"
        spellCheck={false}
        autoComplete="off"
        value={input}
        onChange={(e) => {
          setInput(e.target.value)
          setIndex(0)
        }}
        onKeyDown={(e) => {
          if (e.nativeEvent.isComposing) return
          const step = { ArrowDown: 1, ArrowUp: -1, PageDown: 10, PageUp: -10 }[e.key]
          if (e.key === 'Escape') {
            e.preventDefault()
            close(true)
          } else if (step) {
            e.preventDefault()
            if (matches.length)
              setIndex(
                Math.abs(step) === 1
                  ? (selected + step + matches.length) % matches.length
                  : Math.max(0, Math.min(matches.length - 1, selected + step)),
              )
          } else if (e.key === 'Enter' && selected >= 0) {
            e.preventDefault()
            choose(matches[selected].c)
          }
        }}
      />
      <div ref={list} role="listbox" id="matches" aria-label={title}>
        {matches.map(({ c, hits }, i) => {
          const cut = c.path ? c.path.length - nameOf(c.path).length : 0
          return (
            <button
              key={c.id}
              id={'match-' + i}
              type="button"
              role="option"
              aria-selected={selected === i}
              tabIndex={-1}
              onMouseDown={(e) => e.preventDefault()}
              onClick={() => choose(c)}
            >
              {c.path ? (
                <FileIcon path={c.path} />
              ) : mode === '@' ? (
                <Braces size={15} />
              ) : (
                <SquareTerminal size={15} />
              )}
              <span className="truncate">
                <Highlighted
                  text={c.label.slice(cut)}
                  hits={query ? hits.map((h) => h - cut) : []}
                />
                {(c.detail || cut > 0) && (
                  <small> {c.detail ?? c.path!.slice(0, cut).replace(/\/$/, '')}</small>
                )}
              </span>
              {mode === '>' && !query && c.recent && <small className="ml-auto">Recent</small>}
              {c.keys ? <kbd>{c.keys}</kbd> : selected === i ? <CornerDownLeft size={14} /> : null}
            </button>
          )
        })}
        {!matches.length && <p>{modes[mode].empty}</p>}
      </div>
      <div className="quick-hints" aria-hidden="true">
        {(
          [
            ['', 'Files'],
            ['>', 'Commands'],
            ['@', 'Symbols'],
            [':', 'Line'],
          ] as const
        ).map(([prefix, label]) => (
          <button
            key={label}
            type="button"
            tabIndex={-1}
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => {
              setInput(prefix)
              setIndex(0)
            }}
          >
            {prefix && <kbd>{prefix}</kbd>} {label}
          </button>
        ))}
      </div>
    </div>
  )
}
