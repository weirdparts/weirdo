import { useEffect, useRef, useState } from 'react'
import { Ghostty, Terminal, FitAddon } from 'ghostty-web'
import wasm from 'ghostty-web/ghostty-vt.wasm?url'
import { loadCli } from './cli'
import { BrowserShell, type Actions, type ConsoleIO } from './shell'

let engine: Promise<Ghostty> | undefined
const green = '\x1b[1;32m',
  blue = '\x1b[34m',
  reset = '\x1b[0m'
// Never interpret control sequences from source files, devices or pasted text.
const plain = (s: string) =>
  s.replace(/\r\n?/g, '\n').replace(/\p{Cc}/gu, (c) => (c === '\n' ? c : c === '\t' ? '    ' : ''))
const pasted = (s: string) => plain(s).replace(/\n+/g, ' ')
const limit = 2048
const moves: Record<string, string> = {
  '\x1b[A': 'ArrowUp',
  '\x1b[B': 'ArrowDown',
  '\x1b[C': 'ArrowRight',
  '\x1b[D': 'ArrowLeft',
  '\x1b[H': 'Home',
  '\x1b[F': 'End',
  '\x1b[3~': 'Delete',
  '\x1b[5~': 'PageUp',
  '\x1b[6~': 'PageDown',
  '\x7f': 'Backspace',
  '\b': 'Backspace',
  '\r': 'Enter',
  '\t': 'Tab',
  '\x1b': 'Escape',
  '\x01': 'Home',
  '\x05': 'End',
  '\x02': 'ArrowLeft',
  '\x06': 'ArrowRight',
  '\x10': 'ArrowUp',
  '\x0e': 'ArrowDown',
  '\x03': 'cancel',
  '\x04': 'Delete',
  '\x0c': 'clear',
  '\x15': 'killLeft',
  '\x0b': 'killRight',
  '\x17': 'eraseWord',
  '\x12': 'search',
  '\x1b[1;5D': 'prevWord',
  '\x1b[1;5C': 'nextWord',
}

function session(term: Terminal, shell: BrowserShell, key: string, log: HTMLElement) {
  let history: string[] = []
  try {
    const stored = JSON.parse(sessionStorage.getItem(key) ?? '[]')
    if (Array.isArray(stored))
      history = stored
        .filter((s) => typeof s === 'string')
        .slice(-100)
        .map((s) => pasted(s).slice(0, limit))
  } catch {
    /* Storage may be blocked. Keep the session usable in memory. */
  }
  function save() {
    try {
      sessionStorage.setItem(key, JSON.stringify(history))
    } catch {
      /* In-memory history only. */
    }
  }
  let line = '',
    cursor = 0,
    index = history.length,
    draft = '',
    search: string | undefined
  let job: ConsoleIO | undefined
  let closed = false
  function suggest() {
    if (!line || cursor !== line.length || index !== history.length || search !== undefined)
      return ''
    const match = history.findLast((s) => s.startsWith(line))
    return match?.slice(line.length) ?? ''
  }
  function write(text: string, color = '') {
    if (closed) return
    const out = plain(text)
    term.write(color + out + reset)
    log.textContent = ((log.textContent ?? '') + out).slice(-12000)
  }
  function print(text: string, color = '') {
    const max = 65536
    write((text.length > max ? text.slice(0, max) + '\n… output truncated' : text) + '\n', color)
  }
  // Keep the editable prompt on one row even after a resize. Committed
  // commands and their output wrap normally in Ghostty scrollback.
  function redraw(submit = false, showSuggestion = true) {
    if (closed || job) return
    const dir = '~' + (shell.cwd ? '/' + shell.cwd : '')
    const name = term.cols > 34 ? shell.board.id + ' ' : ''
    const label = search === undefined ? name + dir + ' ❯ ' : 'search: ' + search + ' ❯ '
    const prompt =
      search === undefined
        ? green + name + reset + blue + dir + reset + green + ' ❯ ' + reset
        : blue + label + reset
    const width = Math.max(1, term.cols - label.length - 2)
    const start = submit ? 0 : Math.max(0, cursor - width)
    const end = start + width + 1
    const row = '\r\x1b[2K' + prompt
    if (submit) {
      term.write(row + line + '\n')
      log.textContent = ((log.textContent ?? '') + label + line + '\n').slice(-12000)
    } else {
      const hint = showSuggestion ? suggest().slice(0, Math.max(0, end - cursor)) : ''
      const tail = hint ? '\x1b[38;2;129;143;135m' + hint + reset : line.slice(cursor, end)
      term.write(row + line.slice(start, cursor) + (tail ? '\x1b7' + tail + '\x1b8' : ''))
    }
  }
  function set(text: string) {
    line = text
    cursor = line.length
  }
  function recall(next: number) {
    if (index === history.length) draft = line
    index = Math.max(0, Math.min(history.length, next))
    set(history[index] ?? draft)
  }
  function find(repeat = false) {
    if (search === undefined) {
      draft = line
      search = ''
      index = history.length
    }
    const from = repeat ? index : history.length
    const match = history.slice(0, from).findLastIndex((s) => s.includes(search!))
    if (match >= 0) {
      index = match
      set(history[index])
    } else if (!repeat) {
      index = history.length
      set('')
    }
  }
  function complete() {
    const before = line.slice(0, cursor)
    const items = shell.complete(before)
    if (!items.length) return
    const prefix = before.match(/\S*$/)![0]
    let shared = items[0]
    while (!items.every((s) => s.startsWith(shared))) shared = shared.slice(0, -1)
    if (items.length > 1 && shared === prefix) {
      redraw(true)
      print(items.join('  '), blue)
    } else {
      const suffix =
        items.length === 1 && !shared.endsWith('/') && cursor === line.length ? ' ' : ''
      insert(shared.slice(prefix.length) + suffix)
    }
  }
  function insert(value: string) {
    const s = pasted(value).slice(0, limit - line.length)
    line = line.slice(0, cursor) + s + line.slice(cursor)
    cursor += s.length
  }
  function clear() {
    term.clear()
    term.write('\x1b[3J')
    log.textContent = ''
  }
  let abort: AbortController
  async function run() {
    search = undefined
    redraw(true)
    const command = line.trim()
    set('')
    draft = ''
    if (command && command !== history.at(-1)) {
      history = [...history, command].slice(-100)
      save()
    }
    index = history.length
    if (command === 'clear') clear()
    else if (command === 'history -c') {
      history = []
      index = 0
      save()
    } else if (command === 'history')
      print(history.map((s, i) => String(i + 1).padStart(4) + '  ' + s).join('\n'))
    else if (command) {
      abort = new AbortController()
      job = {
        signal: abort.signal,
        print: (s) =>
          print(s, /error:|Build stopped/i.test(s) ? '\x1b[31m' : s.startsWith('✓') ? green : ''),
        receive: write,
      }
      try {
        await shell.execute(command, job)
      } catch (e) {
        if (!abort.signal.aborted)
          print(
            e instanceof DOMException && e.name === 'NotFoundError'
              ? 'Device selection canceled.'
              : e instanceof Error
                ? e.message
                : String(e),
            '\x1b[31m',
          )
      } finally {
        job = undefined
      }
    }
    redraw()
  }
  function handle(action: string | undefined, data = '') {
    if (action === 'clear') {
      clear()
      redraw()
      return
    }
    if (action === 'cancel') {
      if (job) abort.abort()
      else {
        search = undefined
        cursor = line.length
        redraw(false, false)
        set('')
        index = history.length
        draft = ''
      }
      print('^C')
      redraw()
      return
    }
    if (action === 'PageUp' || action === 'PageDown') {
      term.scrollLines((action === 'PageUp' ? -1 : 1) * Math.max(1, term.rows - 1))
      return
    }
    if (job) {
      if (!job.signal.aborted && data) job.input?.(data)
      return
    }
    if (action === 'search') find(true)
    else if (search !== undefined && action === 'Escape') {
      set(draft)
      index = history.length
      search = undefined
    } else if (search !== undefined && (!action || action === 'Backspace')) {
      search = (action === 'Backspace' ? search.slice(0, -1) : search + pasted(data)).slice(
        0,
        Math.max(1, term.cols - 16),
      )
      find()
    } else {
      search = undefined
      const left = line.slice(0, cursor),
        right = line.slice(cursor)
      const prev = left.replace(/\S+\s*$/, '').length
      const next = cursor + (right.match(/^\s*\S+/)?.[0].length ?? right.length)
      const back = cursor - (Array.from(left).at(-1)?.length ?? 0)
      const forward = cursor + (Array.from(right)[0]?.length ?? 0)
      switch (action) {
        case 'Enter':
          void run()
          return
        case 'ArrowUp':
          recall(index - 1)
          break
        case 'ArrowDown':
          recall(index + 1)
          break
        case 'Home':
          cursor = 0
          break
        case 'End':
          cursor = line.length
          break
        case 'ArrowLeft':
          cursor = back
          break
        case 'ArrowRight':
          if (right) cursor = forward
          else insert(suggest())
          break
        case 'prevWord':
          cursor = prev
          break
        case 'nextWord':
          cursor = next
          break
        case 'eraseWord':
        case 'Backspace':
        case 'killLeft':
          cursor = action === 'eraseWord' ? prev : action === 'killLeft' ? 0 : back
          line = left.slice(0, cursor) + right
          break
        case 'Delete':
          line = left + line.slice(forward)
          break
        case 'killRight':
          line = left
          break
        case 'Tab':
          complete()
          break
        case undefined:
          insert(data)
          break
      }
    }
    redraw()
  }

  term.attachCustomKeyEventHandler((e) => {
    if (e.ctrlKey && e.key === ']' && job) {
      handle('cancel')
      return true
    }
    if (e.metaKey && e.key.toLowerCase() === 'k') {
      handle('clear')
      return true
    }
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'c' && term.hasSelection()) {
      void navigator.clipboard?.writeText(term.getSelection()).catch(() => {})
      return true
    }
    if (e.metaKey || e.ctrlKey || e.altKey) {
      const action = (
        {
          ArrowLeft: e.metaKey ? 'Home' : 'prevWord',
          ArrowRight: e.metaKey ? 'End' : 'nextWord',
          Backspace: e.metaKey ? 'killLeft' : 'eraseWord',
        } as Record<string, string>
      )[e.key]
      if (action && !job) {
        handle(action)
        return true
      }
    }
    if (e.ctrlKey && !e.altKey && !e.metaKey && /^[a-z]$/i.test(e.key)) {
      const code = String.fromCharCode(e.key.toUpperCase().charCodeAt(0) - 64)
      if (moves[code]) {
        handle(moves[code], code)
        return true
      }
    }
    return false
  })
  const data = term.onData((s) => {
    if (!job && s.startsWith('\x1b') && !moves[s]) return
    handle(moves[s], s)
  })
  const resize = term.onResize(() => redraw())
  print(
    'Weirdo  ·  ' + shell.board.name + '  ·  Type weirdo for commands or help for shortcuts.',
    blue,
  )
  redraw()
  return {
    paste(text: string) {
      handle(undefined, pasted(text))
    },
    close() {
      closed = true
      abort?.abort()
      data.dispose()
      resize.dispose()
    },
  }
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
  const host = useRef<HTMLDivElement>(null)
  const log = useRef<HTMLDivElement>(null)
  const termRef = useRef<Terminal | null>(null)
  const active = useRef(actions)
  active.current = actions
  const [error, setError] = useState('')
  const id = actions.workspace.id
  useEffect(() => {
    const element = host.current!
    let disposed = false
    let cleanup: (() => void) | undefined
    async function start() {
      const [ghostty] = await Promise.all([(engine ??= Ghostty.load(wasm)), loadCli()])
      if (disposed) return
      const term = new Terminal({
        ghostty,
        fontFamily: 'Sometype Mono, monospace',
        fontSize: 14,
        convertEol: true,
        cursorStyle: 'bar',
        cursorBlink: true,
        scrollback: 5000,
        theme: {
          background: '#ffffff',
          foreground: '#27332c',
          cursor: '#12734b',
          selectionBackground: '#c9e8d7',
          green: '#12734b',
          brightGreen: '#12734b',
          blue: '#356185',
          red: '#ab321c',
        },
      })
      const fit = new FitAddon()
      term.loadAddon(fit)
      term.open(element)
      termRef.current = term
      if (element.clientWidth) {
        fit.fit()
        term.focus()
      }
      const shell = session(
        term,
        new BrowserShell(() => active.current),
        'weirdo:history:' + id,
        log.current!,
      )
      const paste = (event: ClipboardEvent) => {
        event.preventDefault()
        event.stopPropagation()
        shell.paste(event.clipboardData?.getData('text/plain') ?? '')
      }
      element.addEventListener('paste', paste, true)
      const resize = new ResizeObserver(() => {
        if (element.clientWidth) fit.fit()
      })
      resize.observe(element)
      cleanup = () => {
        element.removeEventListener('paste', paste, true)
        shell.close()
        resize.disconnect()
        termRef.current = null
        term.dispose()
      }
    }
    start().catch((e) => setError(String(e)))
    return () => {
      disposed = true
      cleanup?.()
    }
  }, [id])
  useEffect(() => {
    if (visible) termRef.current?.focus()
  }, [visible, focus])
  return (
    <div className="terminal-host h-full px-4 py-2" hidden={!visible}>
      <div className="h-full overflow-hidden" ref={host}>
        {error}
      </div>
      <div role="log" aria-label="Terminal output" className="sr-only" ref={log} />
    </div>
  )
}
