import { useDeferredValue, useMemo, useState } from 'react'
import { CaseSensitive, WholeWord, ChevronDown } from 'lucide-react'
import { readOnly, type Files } from './workspace'
import type { Location } from './QuickOpen'

function patternFor(text: string, exact: boolean, word: boolean) {
  const escaped = text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
  return new RegExp(word ? '\\b' + escaped + '\\b' : escaped, exact ? 'g' : 'gi')
}
function search(files: Files, text: string, exact: boolean, word: boolean) {
  const results = new Map<
    string,
    { location: Location; before: string; match: string; after: string }[]
  >()
  let count = 0
  if (text) {
    const pattern = patternFor(text, exact, word)
    for (const [path, source] of Object.entries(files)) {
      const lines = source.split('\n')
      for (const [i, line] of lines.entries()) {
        for (const found of line.matchAll(pattern)) {
          const start = found.index
          if (!results.has(path)) results.set(path, [])
          results.get(path)!.push({
            location: { path, line: i + 1, column: start + 1, length: text.length },
            before: line.slice(Math.max(0, start - 32), start).trimStart(),
            match: found[0],
            after: line.slice(start + text.length, start + text.length + 80),
          })
          if (++count === 500) return { results, count }
        }
      }
    }
  }
  return { results, count }
}
export default function Search({
  files,
  go,
  replace,
}: {
  files: Files
  replace: (changes: Files) => void
  go: (loc: Location) => void
}) {
  const [replacement, setReplacement] = useState('')
  const [replacing, setReplacing] = useState(false)
  const [input, setInput] = useState('')
  const [exact, setExact] = useState(false)
  const [word, setWord] = useState(false)
  const text = useDeferredValue(input)
  const { results, count } = useMemo(
    () => search(files, text, exact, word),
    [files, text, exact, word],
  )
  return (
    <section className="search-pane">
      <div className="row">
        <h3>Search</h3>
        <button onClick={() => setReplacing(!replacing)} aria-expanded={replacing}>
          Replace
        </button>
      </div>
      <div className="search-field">
        <input
          type="text"
          aria-label="Search project"
          placeholder="Search"
          value={input}
          onChange={(e) => setInput(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && input === text && count)
              go(results.values().next().value![0].location)
            if (e.key === 'Escape') setInput('')
          }}
        />
        <button aria-pressed={exact} onClick={() => setExact(!exact)} title="Match case">
          <CaseSensitive size={17} />
        </button>
        <button aria-pressed={word} onClick={() => setWord(!word)} title="Match whole word">
          <WholeWord size={17} />
        </button>
      </div>
      {replacing && (
        <div className="search-field">
          <input
            type="text"
            aria-label="Replace with"
            placeholder="Replace with"
            value={replacement}
            onChange={(e) => setReplacement(e.target.value)}
          />
          <button
            disabled={!count || count === 500 || text !== input}
            onClick={() => {
              const edits: Files = {}
              for (const path of results.keys())
                if (!readOnly(path)) {
                  const next = files[path].replace(patternFor(text, exact, word), () => replacement)
                  if (next !== files[path]) edits[path] = next
                }
              if (Object.keys(edits).length) replace(edits)
            }}
          >
            Replace all
          </button>
        </div>
      )}
      <p role="status">
        {text
          ? count === 500
            ? 'Showing first 500 matches'
            : count +
              ' ' +
              (count === 1 ? 'match' : 'matches') +
              ' in ' +
              results.size +
              ' ' +
              (results.size === 1 ? 'file' : 'files')
          : 'Search across project files'}
      </p>
      {[...results].map(([path, rows]) => (
        <details open key={path}>
          <summary>
            <ChevronDown size={14} />
            <span className="truncate">{path}</span>
            <small>{rows.length}</small>
          </summary>
          {rows.map(({ location: l, before, match, after }) => (
            <button
              key={l.line + ':' + l.column}
              title={path + ':' + l.line + ':' + l.column}
              onClick={() => go(l)}
            >
              <small>{l.line}</small>
              <span className="truncate">
                {before}
                <mark>{match}</mark>
                {replacing && !readOnly(path) && <ins> → {replacement}</ins>}
                {after}
              </span>
            </button>
          ))}
        </details>
      ))}
    </section>
  )
}
