import { desktop } from './desktop/bridge'
import { LocalAssistant } from './desktop/assistant'
type Connection = WebSocket | LocalAssistant
import { useEffect, useRef, useState } from 'react'
import { isSource, type Workspace } from './workspace'
import type { Diagnostic, Build } from './build'
import type { Comparison } from './Diff'
import { nameOf } from './Explorer'
import { Copy } from 'lucide-react'

type Props = {
  compare: (value: Comparison) => void
  closeCompare: () => void
  ws: Workspace
  current: () => Workspace
  problems: Diagnostic[]
  build: () => Promise<Build | undefined>
  simulate: () => Promise<string[] | undefined>
  serial: () => string
  program: () => void
  edit: (path: string, text: string) => void
  reveal: () => void
  visible: boolean
  paired: (on: boolean) => void
}
type Call = { id: string; name: string; args: { path: string; text: string; revision: number } }
const scopes = {
  read: 'List and read source files',
  build: 'Build or simulate locally and read diagnostics',
  edit: 'Request source edits',
  serial: 'Request recent serial output',
  program: 'Request upload review',
}
type Scope = keyof typeof scopes
const access: Record<string, Scope> = {
  list_files: 'read',
  read_file: 'read',
  build: 'build',
  simulate: 'build',
  diagnostics: 'build',
  replace_file: 'edit',
  serial_tail: 'serial',
  request_program: 'program',
}
function shared(ws: Workspace, path: string) {
  return (
    typeof path === 'string' &&
    isSource(path) &&
    Object.hasOwn(ws.files, path) &&
    !path.split('/').some((p) => /^(secrets?|credentials?)([._-]|$)/i.test(p))
  )
}

export default function Assistant(props: Props) {
  const latest = useRef(props)
  latest.current = props
  const [allowed, setAllowed] = useState<Scope[]>(['read'])
  const [active, setActive] = useState(false)
  const [token, setToken] = useState('')
  const [events, setEvents] = useState<string[]>([])
  const [review, setReview] = useState<Call>()
  const socket = useRef<Connection | undefined>(undefined)
  const pending = useRef<Call | undefined>(undefined)
  function record(event: string) {
    setEvents((old) => [new Date().toLocaleTimeString() + ' ' + event, ...old].slice(0, 40))
  }
  function stop() {
    const ws = socket.current
    socket.current = undefined
    ws?.close()
    pending.current = undefined
    setActive(false)
    setToken('')
    setReview(undefined)
    props.paired(false)
    record('Disconnected')
  }
  useEffect(
    () => () => {
      const s = socket.current
      socket.current = undefined
      s?.close()
    },
    [],
  )
  async function answer(s: Connection, call: Call, approved?: boolean) {
    if (socket.current !== s || s.readyState !== WebSocket.OPEN) return
    const p = latest.current,
      ws = p.current()
    const {
      id,
      name,
      args: { path, text, revision },
    } = call
    const scope = access[name]
    const label = name + (typeof path === 'string' ? ' ' + path : '')
    function reply(value: unknown, error = false) {
      if (socket.current !== s || s.readyState !== WebSocket.OPEN) return
      const data = JSON.stringify(value)
      if (data.length > 160000) throw Error('Result too large')
      s.send(JSON.stringify({ id, text: data, error }))
      record((error ? 'Denied · ' : 'Sent · ') + label)
    }
    try {
      if (!allowed.includes(scope) || approved === false) throw Error('Permission denied')
      if (['read_file', 'replace_file'].includes(name) && !shared(ws, path))
        throw Error('Source unavailable')
      if (name === 'replace_file' && (revision !== ws.revision || typeof text !== 'string'))
        throw Error('Refresh the workspace revision.')
      if (['edit', 'serial', 'program'].includes(scope) && approved === undefined) {
        pending.current = call
        setReview(call)
        if (name === 'replace_file')
          p.compare({
            title: nameOf(path) + ' (proposed)',
            path,
            before: ws.files[path],
            after: text,
          })
        record('Requested · ' + label)
        p.reveal()
        return
      }
      switch (name) {
        case 'list_files':
          return reply({
            revision: ws.revision,
            files: Object.keys(ws.files).filter((k) => shared(ws, k)),
          })
        case 'read_file':
          return reply({ revision: ws.revision, text: ws.files[path] })
        case 'build': {
          const built = await p.build()
          return reply(
            built
              ? { sha256: built.sha256, bytes: built.image.length }
              : 'Build unavailable or failed. Check diagnostics.',
            !built,
          )
        }
        case 'simulate': {
          const output = await p.simulate()
          return reply(
            output?.join('\n').slice(-60000) ?? 'Open a Verilog testbench in a Diretta project.',
            !output,
          )
        }
        case 'diagnostics':
          return reply(p.problems.slice(0, 100))
        case 'serial_tail':
          return reply(p.serial().slice(-4096))
        case 'replace_file':
          p.edit(path, text)
          return reply({ revision: p.current().revision })
        case 'request_program':
          p.program()
          return reply('Opened the local review. The user controls programming.')
        default:
          throw Error('Unsupported request')
      }
    } catch (e) {
      reply((e as Error).message, true)
    }
  }
  function connect() {
    if (socket.current) return
    const url = new URL('/api/assistant', location.href)
    url.protocol = url.protocol === 'https:' ? 'wss:' : 'ws:'
    const s = (socket.current = desktop ? new LocalAssistant(props.ws.id) : new WebSocket(url))
    setActive(true)
    s.onclose = () => {
      if (socket.current === s) stop()
    }
    s.onerror = () =>
      record(
        desktop
          ? 'Pairing failed. Check project trust.'
          : 'Connection failed. Check the Worker service.',
      )
    s.onmessage = (e: MessageEvent) => {
      if (socket.current !== s) return
      const msg = JSON.parse(e.data)
      if (msg.token) {
        setToken(msg.token)
        props.paired(true)
        record('Connected for up to one hour')
        return
      }
      if (msg.cancel) {
        if (pending.current?.id === msg.cancel) {
          pending.current = undefined
          setReview(undefined)
          latest.current.closeCompare()
          record('Request expired')
        }
        return
      }
      void answer(s, msg)
    }
  }
  function decide(ok: boolean) {
    const s = socket.current,
      call = pending.current
    pending.current = undefined
    setReview(undefined)
    if (call?.name === 'replace_file') props.closeCompare()
    if (s && call && call === review) void answer(s, call, ok)
  }
  return (
    <section className="source-control" hidden={!props.visible}>
      <h3>Assistant · MCP</h3>
      <p>
        {desktop
          ? 'Pair one local assistant within five minutes. Access ends after one hour.'
          : 'Pair this tab with a trusted assistant. Approved data travels through Cloudflare.'}{' '}
        Anyone with the token can use these permissions until you disconnect or leave the project.
      </p>
      <fieldset disabled={active}>
        {Object.entries(scopes).map(([key, label]) => {
          const scope = key as Scope
          return (
            <label key={key} className="check">
              <input
                type="checkbox"
                checked={allowed.includes(scope)}
                onChange={(e) =>
                  setAllowed(
                    e.target.checked ? [...allowed, scope] : allowed.filter((k) => k !== scope),
                  )
                }
              />
              {label}
            </label>
          )
        })}
      </fieldset>
      {active ? (
        <button className="tool" onClick={stop}>
          Revoke access
        </button>
      ) : (
        <button
          className="tool primary"
          disabled={!allowed.length || props.ws.native?.trusted === false}
          onClick={connect}
        >
          Pair assistant
        </button>
      )}
      {token && (
        <>
          {desktop ? (
            <p>
              Use the copied stdio configuration in your assistant. Keep the pairing key private.
            </p>
          ) : (
            <p>Streamable HTTP · {location.origin}/mcp</p>
          )}
          <button
            className="tool"
            onClick={() =>
              void navigator.clipboard.writeText(token).then(
                () => record('Copied token'),
                () => record('Clipboard unavailable'),
              )
            }
          >
            <Copy size={14} /> {desktop ? 'Copy MCP configuration' : 'Copy bearer token'}
          </button>
          {!desktop && (
            <button
              className="tool"
              onClick={() =>
                void navigator.clipboard
                  .writeText(
                    JSON.stringify(
                      {
                        mcpServers: {
                          weirdo: {
                            type: 'http',
                            url: location.origin + '/mcp',
                            headers: { Authorization: 'Bearer ' + token },
                          },
                        },
                      },
                      null,
                      2,
                    ),
                  )
                  .then(
                    () => record('Copied configuration'),
                    () => record('Clipboard unavailable'),
                  )
              }
            >
              <Copy size={14} /> Copy MCP configuration
            </button>
          )}
        </>
      )}
      {review && (
        <div className="approval" role="alertdialog" aria-label="Assistant request">
          <h3>Approve once?</h3>
          <p>
            {scopes[access[review.name]]} {review.args.path && <code>{review.args.path}</code>}
          </p>
          {review.name === 'replace_file' ? (
            <>
              <p>The editor shows the current file next to the proposed one.</p>
              <button
                onClick={() =>
                  props.compare({
                    title: nameOf(review.args.path) + ' (proposed)',
                    path: review.args.path,
                    before: props.ws.files[review.args.path],
                    after: review.args.text,
                  })
                }
              >
                Show the proposed edit
              </button>
            </>
          ) : review.name === 'serial_tail' ? (
            <p>Share up to 4,096 characters from Serial.</p>
          ) : (
            <p>Open Serial to review the upload. You must still confirm on the device panel.</p>
          )}
          <div className="flex gap-2">
            <button className="tool" onClick={() => decide(false)}>
              Deny
            </button>
            <button className="tool primary" onClick={() => decide(true)}>
              Approve once
            </button>
          </div>
        </div>
      )}
      {!!events.length && <h3>Activity</h3>}
      {events.map((line, i) => (
        <p key={i}>{line}</p>
      ))}
    </section>
  )
}
