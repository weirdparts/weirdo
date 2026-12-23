import { useEffect, useRef, useState } from 'react'
import { FileCode2, TerminalSquare, CornerDownLeft } from 'lucide-react'
export type Command = { label: string; keys?: string; run: () => void; disabled?: boolean }
export type Location = { path: string; line: number; column: number; length?: number }
export const mod = /Mac|iPhone|iPad/.test(navigator.platform) ? '⌘' : 'Ctrl+'

// Favor contiguous filename matches, then allow abbreviated paths.
function rank(text: string, query: string) {
  const value = text.toLowerCase()
  const exact = value.indexOf(query)
  if (exact >= 0) return exact
  let i = 0
  for (const c of query) {
    i = value.indexOf(c, i) + 1
    if (!i) return Infinity
  }
  return 1000 + i
}

export default function QuickOpen({
  initial,
  files,
  current,
  commands,
  open,
  go,
  close,
}: {
  initial: string
  files: string[]
  current?: string
  commands: Command[]
  open: (path: string) => void
  go: (location: Location) => void
  close: (restore: boolean) => void
}) {
  const [input, setInput] = useState(initial)
  const [index, setIndex] = useState(0)
  const list = useRef<HTMLDivElement>(null)
  const actions = input.startsWith('>')
  const address = !actions && input.match(/:(\d*)(?::(\d+))?$/)
  const query = (actions ? input.slice(1) : address ? input.slice(0, address.index) : input)
    .trim()
    .toLowerCase()
  const rows: Command[] = actions
    ? commands
    : address && !query
      ? current
        ? [
            {
              label: 'Go to line ' + (address[1] || 1) + ' in ' + current,
              run: () =>
                go({ path: current, line: +address[1] || 1, column: Number(address[2]) || 1 }),
            },
          ]
        : []
      : files.map((path) => ({
          label: path,
          run: () =>
            address
              ? go({ path, line: +address[1] || 1, column: Number(address[2]) || 1 })
              : open(path),
        }))
  const matches = rows
    .filter((c) => !c.disabled)
    .map((c) => ({ c, score: address && !query ? 0 : rank(c.label, query) }))
    .filter((m) => isFinite(m.score))
    .sort((a, b) => a.score - b.score)
  const selected = Math.min(index, matches.length - 1)
  useEffect(() => {
    list.current?.querySelector('[aria-selected="true"]')?.scrollIntoView({ block: 'nearest' })
  }, [selected, input])
  function choose(command: Command) {
    close(false)
    command.run()
  }
  const title = actions ? 'Run a command' : address && !query ? 'Go to line' : 'Go to file'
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
        placeholder="Find a file by name, or type > for commands"
        value={input}
        onChange={(e) => {
          setInput(e.target.value)
          setIndex(0)
        }}
        onKeyDown={(e) => {
          if (e.nativeEvent.isComposing) return
          if (e.key === 'Escape') {
            e.preventDefault()
            close(true)
          }
          if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
            e.preventDefault()
            if (matches.length)
              setIndex(
                (selected + (e.key === 'ArrowDown' ? 1 : -1) + matches.length) % matches.length,
              )
          }
          if (e.key === 'Enter' && selected >= 0) {
            e.preventDefault()
            choose(matches[selected].c)
          }
        }}
      />
      <div ref={list} role="listbox" id="matches" aria-label={title}>
        {matches.map(({ c }, i) => (
          <button
            key={c.label}
            id={'match-' + i}
            type="button"
            role="option"
            aria-selected={selected === i}
            tabIndex={-1}
            onMouseDown={(e) => e.preventDefault()}
            onClick={() => choose(c)}
          >
            {actions ? <TerminalSquare size={15} /> : <FileCode2 size={15} />}
            <span className="truncate">{c.label}</span>
            {c.keys ? <kbd>{c.keys}</kbd> : selected === i ? <CornerDownLeft size={14} /> : null}
          </button>
        ))}
        {!matches.length && <p>No matching {actions ? 'commands' : 'files'}</p>}
      </div>
    </div>
  )
}
