import { Channel, invoke } from '@tauri-apps/api/core'
import type { Workspace, Files } from '../workspace'
import type { Runtime, Target } from '../boards'

export const desktop = import.meta.env.MODE === 'desktop'
export function command<T>(cmd: string, args: Record<string, unknown> = {}) {
  return invoke<T>(cmd, args).catch((e) => {
    throw new Error(String(e))
  })
}
export function openDocs(report: (error: string) => void) {
  if (!desktop) return undefined
  return (event: React.MouseEvent<HTMLAnchorElement>) => {
    event.preventDefault()
    const url = event.currentTarget.href
    void command('open_docs', { url }).catch(() => report('Open this page in your browser: ' + url))
  }
}

export type BoardInfo = {
  board: string
  target: Target | 'd121'
  chip: string
  framework: Runtime
  executor: string
  boot: string
  environment: string
  usb?: { product?: string; vid: number; pid: number } | null
}
export type Folder = {
  root: string
  trusted: boolean
  board: BoardInfo
  deferred: Record<string, unknown>
}
export type Scan = { files: Files; deferred: Record<string, unknown> }
export function menuActions(callback: (name: string) => void) {
  const handle = (event: Event) => callback((event as CustomEvent<string>).detail)
  window.addEventListener('desktop-command', handle)
  return () => window.removeEventListener('desktop-command', handle)
}
export type Snapshot = Folder & { id: string; name: string; files: Files }

export async function openNative(options: {
  id?: string
  starter?: [string, Target, Runtime]
  cloneUrl?: string
  importZip?: boolean
  chooseParent?: boolean
  custom?: string
}) {
  const p = await command<Snapshot>('open_project', options)
  const board = await command<BoardInfo>('inspect_project', { id: p.id })
  // Only the editor template uses this fallback. The native CLI resolves
  // the real target, runtime and transport, including custom D121 boards.
  const target: Target = board.target === 'd121' ? 'diretta' : board.target
  const runtime: Runtime =
    board.framework === 'rust' && board.executor === 'embassy' ? 'embassy' : board.framework
  return {
    id: p.id,
    name: p.name,
    files: p.files,
    baseline: p.files,
    profile: { target, runtime },
    native: { root: p.root, trusted: p.trusted, board, deferred: p.deferred },
    saved: Date.now(),
    revision: 1,
  } satisfies Workspace
}
export async function task<T>(
  id: string,
  action: string,
  report: (line: string) => void,
  port?: string,
) {
  const log = new Channel<string>()
  log.onmessage = report
  report(
    'weirdo ' +
      ({ 'build-debug': 'build --debug', debug: 'flash --debug' }[action] ?? action) +
      (action === 'run' ? ' --no-monitor' : '') +
      (port ? ' --port ' + port : ''),
  )
  return command<T>('task', { id, action, log, port: port || null })
}
