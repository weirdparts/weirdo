import { useDeferredValue, useMemo, useState } from 'react'
import { CaseSensitive, ChevronDown, Regex, WholeWord } from 'lucide-react'
import { FileIcon } from './Explorer'
import { readOnly, type Files } from './workspace'
import type { Location } from './QuickOpen'

type Options = { exact: boolean; word: boolean; regex: boolean }
function patternFor(text: string, { exact, word, regex }: Options) {
  const body = regex ? '(?:' + text + ')' : text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
  try {
    return new RegExp(word ? '\\b' + body + '\\b' : body, exact ? 'g' : 'gi')
  } catch {
    // An unfinished expression matches nothing yet.
  }
}
function search(files: Files, text: string, options: Options) {
  const results = new Map<
    string,
    { location: Location; before: string; match: string; after: string }[]
  >()
  let count = 0
  const pattern = text ? patternFor(text, options) : undefined
  if (pattern) {
    for (const [path, source] of Object.entries(files)) {
      const lines = source.split('\n')
      for (const [i, line] of lines.entries()) {
        for (const found of line.matchAll(pattern)) {
          if (!found[0]) continue
          const start = found.index
          if (!results.has(path)) results.set(path, [])
          results.get(path)!.push({
            location: { path, line: i + 1, column: start + 1, length: found[0].length },
            before: line.slice(Math.max(0, start - 32), start).trimStart(),
            match: found[0],
            after: line.slice(start + found[0].length, start + found[0].length + 80),
          })
          if (++count === 500) return { results, count, invalid: false }
        }
      }
    }
  }
  return { results, count, invalid: !!text && !pattern }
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
  const [regex, setRegex] = useState(false)
  const text = useDeferredValue(input)
  const options = { exact, word, regex }
  const { results, count, invalid } = useMemo(
    () => search(files, text, options),
    [files, text, exact, word, regex],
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
        <button
          aria-pressed={regex}
          onClick={() => setRegex(!regex)}
          title="Use regular expression"
        >
          <Regex size={16} />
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
              const pattern = patternFor(text, options)
              if (!pattern) return
              const edits: Files = {}
              for (const path of results.keys())
                if (!readOnly(path)) {
                  const next = regex
                    ? files[path].replace(pattern, replacement)
                    : files[path].replace(pattern, () => replacement)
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
        {invalid
          ? 'Finish the regular expression to search.'
          : text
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
            <FileIcon path={path} />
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
                {replacing && !readOnly(path) && (
                  <ins>
                    {' '}
                    → {regex ? match.replace(patternFor(text, options)!, replacement) : replacement}
                  </ins>
                )}
                {after}
              </span>
            </button>
          ))}
        </details>
      ))}
    </section>
  )
}
