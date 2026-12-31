import { DesktopLink, desktopAvailable } from './DesktopLink'
import { useImperativeHandle, type Ref, useEffect, useRef, useState } from 'react'
import { capabilities, choosePort, returningPort } from '../../web/index.js'
import { download } from './workspace'
import type { Build } from './build'
import type { Actions, ConsoleIO, MonitorOptions } from './shell'
import { Cable, ChevronRight, Send, Usb, Zap } from 'lucide-react'

import { boards, uploadBrowsers, type Target } from './boards'
import { Link, type Ask, type Service } from './link'
import NoUsb, { warnsNoUsb } from './NoUsb'
import { loaderCommand, connectLoader, type Loader, type Port } from './loader'

export function canProgram(target: Target) {
  const api = capabilities()
  return api.usb || (target === 'diretta' && api.serial)
}

export type DeviceHandle = {
  serial: () => string
  review: () => void
  command: Actions['device']
  /** Ask the board over serial, which stays open. */
  talk: <T>(service: Service, use: (ask: Ask) => Promise<T>) => Promise<T>
}

export type DeviceProps = {
  nativeBoard?: import('./desktop/bridge').BoardInfo
  id?: string
  ready?: () => Promise<void>
  ref: Ref<DeviceHandle>
  target: Target
  ram: boolean
  build?: Build
  live: () => boolean
  visible: boolean
  settingUp: boolean
  onBusy: (busy: boolean) => void
  /** The board runs a debug build, and serial is open. */
  onDebug: (build: Build, ask: Ask) => void
  /** Serial opened, or closed without a link. */
  onSerial: (link?: Link) => void
  show: () => void
}
export default function Device({
  ref,
  target,
  ram,
  build,
  live,
  visible,
  settingUp,
  onBusy,
  onDebug,
  onSerial,
  show,
}: DeviceProps) {
  const { name } = boards[target]
  const diretta = target === 'diretta'
  const canFlash = canProgram(target)
  const instructions = !canFlash
    ? `You can still edit and build here. To upload, export your project and open it in ${uploadBrowsers(target)} on a computer.`
    : diretta
      ? 'Choose Diretta or Diretta Boot in the picker. Connecting for upload stops the running program. Open serial to listen without resetting.'
      : 'Connect Logica and start the loader. For manual recovery, choose Use BOOT, then hold BOOT while plugging in.'
  const [port, setPort] = useState<Port>()
  const [listenAfterUpload, setListenAfterUpload] = useState(true)
  const [monitor, setMonitor] = useState(false)
  const [loader, setLoader] = useState<Loader>()
  const [message, setMessage] = useState(instructions)
  const [busy, setBusy] = useState(false)
  const [log, setLog] = useState('')
  const [text, setText] = useState('')
  const [confirming, setConfirming] = useState(false)
  const scroll = useRef<HTMLPreElement>(null)
  const api = capabilities()
  const canSelect = api.serial || (diretta && api.usb)
  const reading = useRef<(() => Promise<void>) | undefined>(undefined)
  const checkedBuild = useRef<Build | undefined>(undefined)
  const session = useRef<Loader | undefined>(undefined)
  // Answers of the board's recorder and debugger never reach the log.
  const answers = useRef<Link | undefined>(undefined)
  // The debug build that the board runs.
  const debugging = useRef<Build | undefined>(undefined)
  const mounted = useRef(true)
  function forget() {
    const last = session.current
    session.current = undefined
    setLoader(undefined)
    void last?.close()
  }
  useEffect(() => {
    if (build !== checkedBuild.current && session.current) {
      forget()
      setMessage('Rebuild before opening the loader again.')
    }
  }, [build])
  useEffect(
    () => () => {
      mounted.current = false
      void reading.current?.()
      void session.current?.close()
    },
    [],
  )
  useEffect(() => {
    if (scroll.current) scroll.current.scrollTop = scroll.current.scrollHeight
  }, [log, visible])
  const perform = async (fn: () => Promise<void>) => {
    if (busy) return
    setBusy(true)
    onBusy(true)
    try {
      await fn()
    } catch (e) {
      setMessage(e instanceof Error ? e.message : String(e))
    } finally {
      setBusy(false)
      onBusy(false)
    }
  }
  async function select() {
    const selected = await choosePort(target)
    setPort(selected)
    setMessage(
      diretta
        ? 'Diretta selected. Prepare upload stops the running program. Open serial leaves it running.'
        : 'Port selected. Open serial or start the loader. Check you chose Logica before resetting.',
    )
  }
  async function listen() {
    const selected = port ?? (await choosePort(target))
    if (!mounted.current) return
    setPort(selected)
    await open(selected)
  }
  async function stop() {
    const last = reading.current
    reading.current = undefined
    setMonitor(false)
    await last?.()
    setMessage('Serial closed. You can reopen it or prepare an upload.')
  }
  function review() {
    show()
    if (monitor) setMessage('Close serial to start the loader.')
    else if (!loader) setMessage(instructions)
  }
  useImperativeHandle(ref, () => ({
    serial: () => log,
    review,
    async command(io, operation) {
      if (busy || reading.current || session.current)
        throw Error('Close the active connection in Serial first.')
      setBusy(true)
      onBusy(true)
      try {
        if (operation.action !== 'monitor') {
          const { target: board, initiate } = operation
          io.print(
            board === 'diretta'
              ? 'Select Diretta Boot.'
              : 'Select the WCH USB loader. Hold BOOT while plugging in if needed.',
          )
          if (initiate && !port)
            throw Error('Select the running board with Connect before using --initiate.')
          if (initiate) setPort(undefined)
          const result = await loaderCommand(operation, io.signal, initiate ? port : undefined)
          if (!io.signal.aborted || operation.action === 'erase') io.print(result)
        } else {
          const options = operation
          if (options.log && !/^[a-zA-Z0-9_-]+(?:\.[a-zA-Z0-9_-]+)?$/.test(options.log))
            throw Error('Use a download filename for --log.')
          const selected = port ?? (await choosePort(target))
          if (io.signal.aborted || !mounted.current) return
          setPort(selected)
          await open(selected, io, options)
        }
      } finally {
        setBusy(false)
        onBusy(false)
      }
    },
    async talk(service, use) {
      if (busy || session.current) throw Error('Finish the upload in Serial first.')
      if (!reading.current) {
        setBusy(true)
        try {
          await listen()
        } finally {
          setBusy(false)
        }
      }
      const link = answers.current
      if (!link) throw Error('Open serial, then try again.')
      return use((request) => link.ask(service, request))
    },
  }))
  async function open(
    link: Port,
    io?: ConsoleIO,
    options: MonitorOptions = { baud: 115200, noInput: false },
  ) {
    try {
      await link.open(options.baud)
      await link.dtr(true)
      if (!mounted.current || io?.signal.aborted) {
        await link.close()
        return
      }
      setMonitor(true)
      setMessage(
        io ? 'Monitoring in Terminal. Press Ctrl+C there to close.' : 'Listening at 115200 baud',
      )
    } catch (e) {
      await link.close()
      setPort(undefined)
      throw e
    }
    const task = readSerial(link, io, options)
    if (io) await task
  }
  async function readSerial(link: Port, io: ConsoleIO | undefined, options: MonitorOptions) {
    const decoder = new TextDecoder()
    const chunks: Uint8Array[] = []
    let logged = 0
    let closing: Promise<void> | undefined
    const close = () => (closing ??= link.close())
    reading.current = close
    const encoder = new TextEncoder()
    const board = new Link((request) => link.write(encoder.encode(request)))
    answers.current = board
    onSerial(board)
    if (debugging.current && !io)
      onDebug(debugging.current, (request) => board.ask('debugger', request))
    const timer = options.seconds ? setTimeout(close, options.seconds * 1000) : undefined
    if (io) {
      io.print(
        'Connected at ' +
          options.baud +
          ' baud.' +
          (options.noInput ? ' Receive only.' : '') +
          ' Press Ctrl+C to close.',
      )
      io.signal.addEventListener('abort', close)
      if (!options.noInput)
        io.input = (data) => {
          void link.write(encoder.encode(data)).catch(close)
        }
    }
    try {
      while (reading.current === close && !closing) {
        const received = await link.read()
        if (!received) break
        const data = board.receive(received)
        if (options.log) {
          if (logged + data.length > 8 * 1024 * 1024) {
            io?.print('8 MiB log limit reached. Stopping the monitor.')
            break
          }
          logged += data.length
          chunks.push(data.slice())
        }
        const line = decoder.decode(data, { stream: true })
        if (io) io.receive(line)
        else setLog((prev) => (prev + line).slice(-32000))
      }
    } catch {
      /* Closing a port cancels reads. */
    } finally {
      clearTimeout(timer)
      board.close(Error('Serial closed.'))
      if (answers.current === board) {
        answers.current = undefined
        onSerial()
      }
      if (io) {
        delete io.input
        io.signal.removeEventListener('abort', close)
      }
      if (reading.current === close) {
        reading.current = undefined
        setMonitor(false)
        await close()
        setPort(undefined)
        setMessage('Disconnected. Choose the application again.')
        if (options.log && mounted.current) {
          const bytes = new Uint8Array(logged)
          let offset = 0
          for (const chunk of chunks) {
            bytes.set(chunk, offset)
            offset += chunk.length
          }
          download(options.log, bytes)
        }
        io?.print('Serial closed.')
      }
    }
  }
  // Debug is one step once the board is known. The first upload asks.
  useEffect(() => {
    if (!build?.debug) return
    show()
    void perform(async () => {
      if (monitor) await stop()
      // Logica's loader is another device, which the browser asks for.
      if (!diretta || !port || !debugging.current) {
        setMessage(
          'Built with the debugger. ' +
            (!port ? 'Connect ' + name : diretta ? 'Prepare the upload' : 'Start the loader') +
            ' to replace the saved program and debug it.',
        )
        return
      }
      await start(true)
      if (session.current) await flash(session.current)
    })
  }, [build])
  async function start(reset: boolean) {
    if (!build || build.target !== target || !live()) return
    const selected = reset ? (port ?? (await choosePort(target))) : undefined
    if (!mounted.current || !live()) return
    setMessage(
      diretta
        ? 'Connecting to Diretta…'
        : 'Choose the WCH device. It may appear as “Unknown device from QinHeng Electronics”.',
    )
    setPort(undefined)
    let checked: Loader
    try {
      checked = await connectLoader(build, selected)
    } catch (error) {
      if (!diretta) throw error
      setMessage(
        String(error) +
          ' Click Connect Diretta again and choose Diretta Boot. If it’s missing, double-tap RESET first.',
      )
      return
    }
    if (!live() || !mounted.current) {
      await checked.close()
      setMessage('Rebuild after editing.')
      return
    }
    checked.watchDisconnect(() => {
      if (session.current !== checked) return
      forget()
      setMessage(name + ' disconnected. Reconnect before flashing.')
    })
    checkedBuild.current = build
    session.current = checked
    setLoader(checked)
    setMessage(
      build.ram
        ? 'Diretta Boot verified. Runs with the starter FPGA circuit until reset. Flash stays intact.'
        : build.packed
          ? 'Diretta Boot verified. MicroPython replaces the program and FPGA slot. The USB bootloader stays installed.'
          : diretta
            ? 'Diretta Boot verified. Flash replaces the program and FPGA circuit and keeps the USB bootloader.'
            : 'CH32X035G8U6 verified. Flash replaces the program. USB cannot back it up.',
    )
  }
  async function flash(loader = session.current) {
    if (
      !loader ||
      !build ||
      !live() ||
      build !== checkedBuild.current ||
      session.current !== loader
    )
      return
    session.current = undefined
    setLoader(undefined)
    debugging.current = undefined
    let result
    try {
      result = await loader.program((n) =>
        setMessage('Programming and verifying · ' + Math.round(n * 100) + '%'),
      )
    } catch (e) {
      setMessage('Upload outcome uncertain. No automatic retry. ' + String(e))
      return
    }
    if (build.debug) debugging.current = build
    if (!result.resetAcknowledged) {
      setMessage('Verified. Press RESET to start the program.')
      return
    }
    if (build.silent) {
      setMessage(
        'Verified. This program has no USB, so the board disconnects while it runs. ' +
          (diretta
            ? 'Double-tap RESET to upload again.'
            : 'Hold BOOT while plugging in to upload again.'),
      )
      return
    }
    if (loader.selected && (listenAfterUpload || build.debug)) {
      setMessage('Verified. Waiting for ' + name + ' to restart…')
      const link = await returningPort(loader.selected, () => mounted.current)
      if (link && mounted.current) {
        try {
          setPort(link)
          await open(link)
          setMessage('Verified. Listening at 115200 baud.')
          return
        } catch {
          // Serial may be busy even though the program verified.
        }
      }
    }
    setMessage(
      build.debug
        ? 'Verified. Select Open serial and choose ' + name + ' to start debugging.'
        : diretta
          ? 'Verified. Click Open serial and choose Diretta to see its output.'
          : 'Verified. Reconnect Logica to open serial.',
    )
  }
  return (
    <>
      <button
        className="tool"
        disabled={busy}
        onClick={() => {
          show()
          if (canSelect && !port && !loader) void perform(select)
        }}
      >
        <Cable size={16} />
        {monitor ? 'Serial open' : port ? 'Selected' : 'Connect'}
      </button>
      <button
        className="tool"
        disabled={settingUp || !build || busy || !canFlash}
        title={
          !canFlash
            ? 'USB programming is unavailable in this browser'
            : !build
              ? 'Build the project before programming'
              : 'Review USB programming'
        }
        onClick={review}
      >
        <Zap size={15} />
        {ram ? 'Run…' : 'Flash…'}
      </button>
      {confirming && (
        <NoUsb
          target={target}
          close={() => setConfirming(false)}
          run={() => void perform(() => flash())}
        />
      )}
      <section className="device-panel" hidden={!visible}>
        {build?.imported && (
          <code>
            {build.imported} · {build.ram ? 'RAM' : 'Flash'}
            {build.packed
              ? ' · MicroPython application and VM'
              : diretta
                ? ' · Bundled FPGA circuit'
                : ''}
          </code>
        )}
        <div className="flex items-center flex-wrap gap-2">
          {!canFlash && (
            <span>
              Programming requires {diretta ? 'Web Serial or WebUSB' : 'WebUSB'} in a supported
              browser.
            </span>
          )}
          {diretta && !loader && !monitor && canFlash && (
            <button
              disabled={busy || !build}
              onClick={() => perform(() => start(true))}
              title={
                build ? 'Stop the running program and check the loader' : 'Build the project first'
              }
            >
              <Usb size={14} /> {port ? 'Prepare upload' : 'Connect Diretta'}
            </button>
          )}
          {!loader && !monitor && canSelect && (!diretta || port) && (
            <button disabled={busy} onClick={() => perform(select)}>
              <Usb size={14} />
              {port ? 'Change port' : 'Connect Logica'}
            </button>
          )}
          {!loader && canSelect && (
            <button disabled={busy} onClick={() => perform(monitor ? stop : listen)}>
              {monitor ? 'Close serial' : 'Open serial'}
            </button>
          )}
          {!diretta && canFlash && !monitor && !loader && (
            <>
              {port && (
                <button disabled={busy || !build} onClick={() => perform(() => start(true))}>
                  Start loader <ChevronRight size={14} />
                </button>
              )}
              <button disabled={busy || !build} onClick={() => perform(() => start(false))}>
                Use BOOT
              </button>
            </>
          )}
          {loader && build && (
            <>
              <code>
                {build.image.length} bytes · {build.sha256.slice(0, 12)}
                {build.target === 'diretta' &&
                  (build.packed ? ' · VM ' : ' · FPGA ') +
                    build.fabric.length +
                    ' bytes · ' +
                    build.fabricHash.slice(0, 12)}
              </code>
              {loader.selected && !build.debug && (
                <label>
                  <input
                    type="checkbox"
                    checked={listenAfterUpload}
                    onChange={(event) => setListenAfterUpload(event.target.checked)}
                  />{' '}
                  Open serial after upload
                </label>
              )}
              <button
                className="danger"
                onClick={() => {
                  if (warnsNoUsb(build)) setConfirming(true)
                  else void perform(() => flash())
                }}
              >
                {build.debug
                  ? 'Replace the saved program and debug'
                  : build.ram
                    ? 'Run in RAM on Diretta'
                    : build.packed
                      ? 'Install MicroPython on Diretta'
                      : diretta
                        ? 'Replace program and FPGA circuit on Diretta'
                        : 'Replace program on Logica'}
              </button>
              <button
                onClick={() => {
                  forget()
                  setMessage('Canceled.')
                }}
              >
                Cancel
              </button>
            </>
          )}
          {monitor && <button onClick={() => setLog('')}>Clear</button>}
        </div>
        <p role="status">
          {!canFlash && desktopAvailable && message === instructions ? (
            <>
              You can edit and build here. To upload, open the project in {uploadBrowsers(target)}{' '}
              on a computer or <DesktopLink>check desktop support for your project</DesktopLink>.
            </>
          ) : (
            message
          )}
        </p>
        <pre ref={scroll} className="flex-1 min-h-0 overflow-auto whitespace-pre-wrap">
          {log}
        </pre>
        {monitor && (
          <form
            className="flex gap-2"
            onSubmit={(e) => {
              e.preventDefault()
              if (text)
                void perform(async () => {
                  await port?.write(new TextEncoder().encode(text + '\r\n'))
                  setText('')
                })
            }}
          >
            <input
              value={text}
              onChange={(e) => setText(e.target.value)}
              aria-label={'Send a line to ' + name}
              placeholder={'Send a line to ' + name}
              className="flex-1 min-w-0"
            />
            <button disabled={busy || !text}>
              <Send size={14} /> Send
            </button>
          </form>
        )}
      </section>
    </>
  )
}
