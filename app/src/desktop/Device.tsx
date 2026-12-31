import { useEffect, useState, useRef, useImperativeHandle } from 'react'
import { Channel } from '@tauri-apps/api/core'
import { Cable, Zap } from 'lucide-react'
import { command, task } from './bridge'
import { boards } from '../boards'
import { Link } from '../link'
import { productOf, reconnect, validUpload, type Port } from './ports'
import type { Build } from '../build'
import type { DeviceProps } from '../Device'
import NoUsb, { warnsNoUsb } from '../NoUsb'

export const canProgram = () => true
export default function Device({
  ref,
  id,
  target,
  nativeBoard,
  ram,
  build,
  live,
  visible,
  onBusy,
  onDebug,
  onSerial,
  show,
  settingUp,
  ready,
}: DeviceProps) {
  const [warning, setWarning] = useState(false)
  const [ports, setPorts] = useState<Port[]>([])
  const chosen = useRef<Port | undefined>(undefined)
  const pick = (p?: Port) => {
    chosen.current = p
    select(p?.[0] ?? '')
  }
  const generation = useRef(0)
  const [listenAfterUpload, setListenAfterUpload] = useState(true)
  const [paused, pause] = useState(false)
  const [frozen, freeze] = useState('')
  const [port, select] = useState(''),
    [baud, setBaud] = useState(115200)
  const [busy, busyState] = useState(false),
    [open, opened] = useState(false),
    [review, confirm] = useState(false)
  const [text, setText] = useState(''),
    [output, setOutput] = useState(''),
    [timestamps, stamp] = useState(false)
  const time = useRef(false)
  time.current = timestamps
  // Answers of the board's recorder and debugger never reach the log.
  const answers = useRef<Link | undefined>(undefined)
  // The debug build that the board runs.
  const debugging = useRef<Build | undefined>(undefined)
  const active = useRef(false),
    end = useRef<HTMLPreElement>(null)
  const log = (value: string) => setOutput((s) => (s + value).slice(-100000))
  const report = (s: string) => log(s + '\n')
  useEffect(() => {
    if (end.current) end.current.scrollTop = end.current.scrollHeight
  }, [output])
  function refresh() {
    return command<Port[]>('ports').then((rows) => {
      setPorts(rows)
      return rows
    })
  }
  useEffect(() => {
    if (!visible || busy) return
    const update = () => void refresh().catch((e) => report(String(e)))
    update()
    const interval = setInterval(update, 1800)
    return () => clearInterval(interval)
  }, [visible, busy])
  useEffect(
    () => () => {
      generation.current++
      if (active.current) void command('serial_close')
    },
    [],
  )
  useEffect(() => {
    confirm(false)
    if (!build?.debug) return
    show()
    // Debug is one step once the board is known. The first upload asks.
    if (debugging.current && chosen.current) void perform(upload)
    else confirm(true)
  }, [build])
  useImperativeHandle(ref, () => ({
    serial: () => output,
    review: () => {
      show()
      confirm(true)
    },
    command: async () => {
      throw Error('Use the native terminal.')
    },
    async talk(service, use) {
      if (busy) throw Error('Finish the upload in Serial first.')
      if (!active.current)
        await exclusive(async () => {
          const rows = await refresh()
          const { name } = boards[target]
          const found = rows.filter((row) => row[1] === name && validUpload(row, target))
          if (!chosen.current || !rows.some((row) => row[0] === chosen.current![0])) {
            if (!found.length) throw Error('Connect ' + name + ' over USB, then try again.')
            if (found.length > 1) throw Error('Choose a port in Serial first.')
            pick(found[0])
          }
          await monitor(chosen.current![0])
        })
      const link = answers.current
      if (!link) throw Error('Open serial, then try again.')
      return use((request) => link.ask(service, request))
    },
  }))
  async function close() {
    generation.current++
    answers.current?.close(Error('Serial closed.'))
    answers.current = undefined
    onSerial()
    if (active.current) {
      active.current = false
      opened(false)
      await command('serial_close')
    }
  }
  async function monitor(path: string) {
    if (!path) throw Error('Select a serial port.')
    const selected = chosen.current
    if (
      !selected ||
      selected[0] !== path ||
      !(await refresh()).some((row) => row.every((v, i) => v === selected[i]))
    )
      throw Error('The selected device changed. Choose the board again.')
    const ticket = ++generation.current
    const data = new Channel<number[]>(),
      decoder = new TextDecoder()
    const board = new Link((text) => command('serial_send', { text }))
    data.onmessage = (bytes) => {
      if (ticket !== generation.current) return
      if (!bytes.length) {
        report('Disconnected. Reconnect the board and open serial again.')
        void close()
        return
      }
      const output = board.receive(new Uint8Array(bytes))
      if (!output.length) return
      log(
        (time.current ? new Date().toLocaleTimeString() + ' ' : '') +
          decoder.decode(output, { stream: true }),
      )
    }
    await command('serial_open', { id, path, baud, data })
    if (ticket !== generation.current) {
      await command('serial_close')
      return
    }
    active.current = true
    answers.current = board
    opened(true)
    onSerial(board)
    if (debugging.current) onDebug(debugging.current, (request) => board.ask('debugger', request))
  }
  async function exclusive(fn: () => Promise<void>) {
    busyState(true)
    onBusy(true)
    try {
      await fn()
    } finally {
      busyState(false)
      onBusy(false)
    }
  }
  const perform = (fn: () => Promise<void>) => exclusive(fn).catch((e) => report(String(e)))
  async function upload() {
    if (!build || !live()) throw Error('Rebuild before programming.')
    await ready?.()
    if (!live()) throw Error('The project changed. Rebuild before programming.')
    const rows = await refresh()
    const previous = chosen.current
    if (previous && !rows.some((row) => row.every((v, i) => v === previous[i])))
      throw Error('The selected device changed. Choose the board again.')
    const family = nativeBoard?.target ?? target
    if (previous && !validUpload(previous, family, nativeBoard?.usb))
      throw Error('That port belongs to another board. Select the project board.')
    const matches = rows.filter((row) => validUpload(row, family, nativeBoard?.usb))
    if (!previous && matches.length > 1)
      throw Error('Multiple matching devices. Choose a port first.')
    const resume = open || build.debug
    const source = previous ?? matches[0]
    let transferred = false
    confirm(false)
    await close()
    let owner = generation.current
    debugging.current = undefined
    try {
      await task(id!, build.debug ? 'debug' : ram ? 'run' : 'flash', report, port)
      transferred = true
      if (build.debug) debugging.current = build
      report('Transfer completed.')
    } finally {
      const listen =
        transferred &&
        listenAfterUpload &&
        family !== 'd121' &&
        source &&
        ['logica', 'diretta', 'diretta boot'].includes(productOf(source))
      if (source && (resume || listen)) {
        let found = false,
          lastError = ''
        for (let n = 0; n < 20; n++) {
          await new Promise((r) => setTimeout(r, 400))
          if (generation.current !== owner) break
          const match = reconnect(source, await refresh())
          if (generation.current !== owner) break
          if (!match) continue
          try {
            pick(match)
            await monitor(match[0])
            found = true
            report('Serial reconnected.')
            break
          } catch (e) {
            owner = generation.current
            lastError = String(e)
          }
        }
        if (!found) {
          pick()
          report(lastError || 'Select the returning board to reconnect.')
        }
      }
    }
  }
  return (
    <>
      <button className="tool" onClick={show}>
        <Cable size={16} />
        {open ? 'Serial open' : 'Connect'}
      </button>
      <button
        className="tool"
        disabled={busy || !build || settingUp}
        onClick={() => {
          show()
          confirm(true)
        }}
      >
        <Zap size={15} />
        {ram ? 'Run…' : 'Flash…'}
      </button>
      <section className="device-panel" hidden={!visible}>
        <div className="flex items-center flex-wrap gap-2">
          <select
            aria-label="Serial port"
            disabled={busy || open}
            value={port}
            onChange={(e) => pick(ports.find((p) => p[0] === e.target.value))}
          >
            <option value="">Auto-detect for upload</option>
            {port && !ports.some((p) => p[0] === port) && (
              <option value={port}>{port} (disconnected)</option>
            )}
            {ports.map(([p, name]) => (
              <option key={p} value={p}>
                {name} · {p}
              </option>
            ))}
          </select>
          <button
            disabled={busy || open}
            onClick={() => void refresh().catch((e) => report(String(e)))}
          >
            Refresh
          </button>
          <select
            aria-label="Baud"
            value={baud}
            disabled={open}
            onChange={(e) => setBaud(+e.target.value)}
          >
            {[9600, 19200, 38400, 57600, 115200, 230400, 460800, 921600].map((b) => (
              <option key={b}>{b}</option>
            ))}
          </select>
          <button
            disabled={busy || (!port && !open)}
            onClick={() => perform(open ? close : () => monitor(port))}
          >
            {open ? 'Close serial' : 'Open serial'}
          </button>
          <label>
            <input type="checkbox" checked={timestamps} onChange={(e) => stamp(e.target.checked)} />{' '}
            Timestamps
          </label>
          <button
            disabled={!output}
            onClick={() =>
              void command('export_serial', { text: output }).catch((e) => report(String(e)))
            }
          >
            Save log
          </button>
          <button
            onClick={() => {
              freeze(output)
              pause(!paused)
            }}
          >
            {paused ? 'Resume' : 'Pause'}
          </button>
          <button
            onClick={() => {
              setOutput('')
              freeze('')
            }}
          >
            Clear
          </button>
        </div>
        {warning && (
          <NoUsb target={target} close={() => setWarning(false)} run={() => void perform(upload)} />
        )}
        {review && build && (
          <div className="flex flex-wrap gap-2 items-center">
            <span>
              {nativeBoard?.board ?? target} ·{' '}
              {build.debug
                ? 'Replace the saved program and debug it'
                : ram
                  ? 'Run in RAM until reset'
                  : build.packed
                    ? 'Replace program and MicroPython VM in flash'
                    : build.target === 'diretta'
                      ? 'Replace program and circuit in flash'
                      : 'Replace program in flash'}
            </span>
            {!open && !build.debug && nativeBoard?.target !== 'd121' && (
              <label>
                <input
                  type="checkbox"
                  checked={listenAfterUpload}
                  disabled={busy}
                  onChange={(event) => setListenAfterUpload(event.target.checked)}
                />{' '}
                Open serial after upload
              </label>
            )}
            <button
              className="primary"
              disabled={busy || !live()}
              onClick={() => {
                if (warnsNoUsb(build)) setWarning(true)
                else void perform(upload)
              }}
            >
              {build.debug ? 'Write flash and debug' : ram ? 'Run in RAM' : 'Write flash'}
            </button>
            <button onClick={() => confirm(false)}>Cancel</button>
          </div>
        )}
        <pre ref={end} className="flex-1 min-h-0 overflow-auto whitespace-pre-wrap" role="log">
          {paused ? frozen : output}
        </pre>
        {open && (
          <form
            className="flex gap-2"
            onSubmit={(e) => {
              e.preventDefault()
              void command('serial_send', { text: text + '\r\n' })
                .then(() => setText(''))
                .catch((e) => report(String(e)))
            }}
          >
            <input
              className="grow"
              value={text}
              onChange={(e) => setText(e.target.value)}
              aria-label="Send over serial"
            />
            <button>Send</button>
          </form>
        )}
      </section>
    </>
  )
}
