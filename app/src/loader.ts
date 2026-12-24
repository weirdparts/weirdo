import {
  chooseChiare,
  choosePort,
  enterLoader,
  identify,
  identifyAria,
  upload,
} from '../../web/index.js'
import { eraseReply, type DeviceCommand } from './cli'
import type { Build } from './build'

export type Port = Awaited<ReturnType<typeof choosePort>>
export type Loader = {
  selected?: Port
  close(): Promise<void>
  watchDisconnect(fn: () => void): void
  program(progress: (fraction: number) => void): Promise<{ resetAcknowledged: boolean }>
}

// Reserve programming for this origin
// before requesting a reset, and never queue a stale request behind another tab.
async function reserveLoader(): Promise<() => void> {
  if (!navigator.locks) throw Error('Programming requires browser support for Web Locks.')
  return new Promise((resolve, reject) => {
    navigator.locks
      .request('weirdo-loader', { ifAvailable: true }, async (lock) => {
        if (!lock) {
          reject(Error('Another tab is using the loader. Close its session and try again.'))
          return
        }
        await new Promise<void>((release) => resolve(release))
      })
      .catch(reject)
  })
}

async function openDiretta(selected?: Port) {
  const link = selected ?? (await choosePort())
  try {
    await enterLoader(link, { restart: !!selected })
    await link.dtr(true)
    await identify(link)
  } catch (error) {
    await link.close()
    throw error
  }
  return link
}

async function eraseDiretta(link: Port, packet: number[]) {
  let timeout: number | undefined
  const transfer = async () => {
    await link.write(Uint8Array.from(packet))
    const reply = new Uint8Array(20)
    for (let pos = 0; pos < reply.length;) {
      const chunk = await link.read()
      if (!chunk?.length || pos + chunk.length > reply.length)
        throw Error('Invalid Diretta erase reply.')
      reply.set(chunk, pos)
      pos += chunk.length
    }
    return eraseReply(reply)
  }
  try {
    return await Promise.race([
      transfer(),
      new Promise<never>((_, reject) => {
        timeout = window.setTimeout(() => reject(Error('Erase timed out.')), 20000)
      }),
    ])
  } finally {
    clearTimeout(timeout)
  }
}

// Identification and confirmation share one connection. No automatic retry
// after an erase, including a missing or malformed acknowledgement.
export async function loaderCommand(
  command: Exclude<DeviceCommand, { action: 'monitor' }>,
  signal: AbortSignal,
  selected?: Port,
) {
  const release = await reserveLoader()
  try {
    if (signal.aborted) throw Error('Canceled.')
    return await runCommand(command, signal, selected)
  } finally {
    release()
  }
}

async function runCommand(
  command: Exclude<DeviceCommand, { action: 'monitor' }>,
  signal: AbortSignal,
  selected?: Port,
) {
  if (command.target === 'aria') return (await identifyAria()) + ' verified.'
  const chiare =
    command.target === 'chiare'
      ? await chooseChiare(selected ? { restartFrom: selected } : {})
      : undefined
  const diretta = chiare ? undefined : await openDiretta()
  try {
    if (command.action === 'info') {
      const result = chiare ? 'Chiare · CH32X035G8U6 verified.' : 'Diretta Boot · DUB1 verified.'
      if (command.layout) return result + '\n' + command.layout
      if (command.options && chiare) {
        const bytes = Array.from(chiare.options, (n: number) => n.toString(16).padStart(2, '0'))
        return result + '\nOption bytes (RDPR, USER, DATA, WRPR): ' + bytes.join(' ')
      }
      return result
    }
    const warning = chiare
      ? 'Erase the program and all stored data on Chiare? USB cannot back it up.'
      : 'Erase the saved program and FPGA circuit on Diretta? Diretta Boot will stay installed.'
    if (signal.aborted || !window.confirm(warning)) return 'Erase canceled. No flash changed.'
    try {
      if (chiare && command.target === 'chiare') {
        await chiare.erase(command.sectors)
        return 'Chiare erased. Reconnect with BOOT held to program it again.'
      }
      if (diretta && command.target === 'diretta')
        return await eraseDiretta(diretta, command.packet)
      throw Error('Mismatched loader.')
    } catch (e) {
      throw Error('Erase outcome uncertain. No automatic retry. ' + String(e))
    }
  } finally {
    await chiare?.close()
    await diretta?.close()
  }
}

// Bind the confirmed transfer to the same build and connection we checked.
export async function connectLoader(build: Build, selected?: Port): Promise<Loader> {
  const release = await reserveLoader()
  try {
    const session = await beginSession(build, selected)
    return {
      selected,
      watchDisconnect: session.watchDisconnect,
      close: () => session.close().finally(release),
      program: (progress) => session.program(progress).finally(release),
    }
  } catch (error) {
    release()
    throw error
  }
}

async function beginSession(build: Build, selected?: Port): Promise<Loader> {
  if (build.target === 'chiare') {
    const loader = await chooseChiare(selected ? { restartFrom: selected } : {})
    return {
      close: loader.close,
      watchDisconnect: loader.watchDisconnect,
      program: (progress) => loader.upload(build.image, (n = 0) => progress(n)),
    }
  }

  if (build.target !== 'diretta') throw Error('Use the desktop uploader for this board.')
  const link = await openDiretta(selected)
  return {
    close: () => link.close(),
    watchDisconnect: (fn) => link.watchDisconnect(fn),
    async program(progress) {
      try {
        await upload(
          link,
          { program: build.image, fabric: build.fabric, mode: build.ram ? 'ram' : 'flash' },
          (n = 0) => progress(n),
        )
        return { resetAcknowledged: true }
      } finally {
        await link.close()
      }
    },
  }
}
