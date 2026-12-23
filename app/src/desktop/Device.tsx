import { useEffect, useState, useRef, useImperativeHandle } from 'react'
import { Channel } from '@tauri-apps/api/core'
import { Cable, Zap } from 'lucide-react'
import { command, task } from './bridge'
import type { DeviceProps } from '../Device'

export const canProgram = () => true
export default function Device({
  ref,
  id,
  target,
  ram,
  build,
  live,
  visible,
  onBusy,
  show,
  settingUp,
  ready,
}: DeviceProps) {
  const [ports, setPorts] = useState<[string, string][]>([])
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
  const active = useRef(false),
    end = useRef<HTMLPreElement>(null)
  const log = (value: string) => setOutput((s) => (s + value).slice(-100000))
  const report = (s: string) => log(s + '\n')
  useEffect(() => {
    if (end.current) end.current.scrollTop = end.current.scrollHeight
  }, [output])
  function refresh() {
    return command<[string, string][]>('ports').then((rows) => {
      setPorts(rows)
      return rows
    })
  }
  useEffect(() => {
    if (visible) void refresh().catch((e) => report(String(e)))
  }, [visible])
  useEffect(
    () => () => {
      if (active.current) void command('serial_close')
    },
    [],
  )
  useEffect(() => confirm(false), [build])
  useImperativeHandle(ref, () => ({
    serial: () => output,
    review: () => {
      show()
      confirm(true)
    },
    command: async () => {
      throw Error('Use the native terminal.')
    },
  }))
  async function close() {
    if (active.current) {
      active.current = false
      opened(false)
      await command('serial_close')
    }
  }
  async function monitor(path: string) {
    if (!path) throw Error('Select a serial port.')
    const data = new Channel<number[]>(),
      decoder = new TextDecoder()
    data.onmessage = (bytes) => {
      if (!bytes.length) {
        report('Disconnected')
        void close()
        return
      }
      log(
        (time.current ? new Date().toLocaleTimeString() + ' ' : '') +
          decoder.decode(new Uint8Array(bytes), { stream: true }),
      )
    }
    await command('serial_open', { id, path, baud, data })
    active.current = true
    opened(true)
  }
  async function perform(fn: () => Promise<void>) {
    busyState(true)
    onBusy(true)
    try {
      await fn()
    } catch (e) {
      report(String(e))
    } finally {
      busyState(false)
      onBusy(false)
    }
  }
  async function upload() {
    if (!build || !live()) throw Error('Rebuild before programming.')
    await ready?.()
    if (!live()) throw Error('The project changed. Rebuild before programming.')
    const resume = open
    confirm(false)
    await close()
    await task(id!, ram ? 'run' : 'flash', report, port)
    report('Transfer completed.')
    if (resume) {
      for (let n = 0; n < 12; n++) {
        await new Promise((r) => setTimeout(r, 400))
        if ((await refresh()).some(([p]) => p === port)) {
          await monitor(port)
          return
        }
      }
      report('Select the new port to reconnect.')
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
            onChange={(e) => select(e.target.value)}
          >
            <option value="">Auto-detect for upload</option>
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
          <button onClick={() => setOutput('')}>Clear</button>
        </div>
        {review && build && (
          <div className="flex gap-2 items-center">
            <span>
              {target === 'diretta' ? 'Diretta' : 'Chiare'} ·{' '}
              {ram
                ? 'Run in RAM until reset'
                : build.packed
                  ? 'Replace program and MicroPython VM in flash'
                  : target === 'diretta'
                    ? 'Replace program and circuit in flash'
                    : 'Replace program in flash'}
            </span>
            <button className="primary" disabled={busy || !live()} onClick={() => perform(upload)}>
              {ram ? 'Run in RAM' : 'Write flash'}
            </button>
            <button onClick={() => confirm(false)}>Cancel</button>
          </div>
        )}
        <pre ref={end} className="flex-1 min-h-0 overflow-auto whitespace-pre-wrap" role="log">
          {output}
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
