import { Channel, invoke } from '@tauri-apps/api/core'
import type { Workspace, Files } from '../workspace'
import type { Runtime, Target } from '../boards'

export const desktop = import.meta.env.MODE === 'desktop'
export function command<T>(cmd: string, args: Record<string, unknown> = {}) {
  return invoke<T>(cmd, args).catch((e) => {
    throw new Error(String(e))
  })
}
export type Folder = { root: string; trusted: boolean }
export type Snapshot = Folder & { id: string; name: string; files: Files }

export async function openNative(options: {
  id?: string
  starter?: [string, Target, Runtime]
  cloneUrl?: string
  importZip?: boolean
}) {
  const p = await command<Snapshot>('open_project', options)
  const settings = p.files['weird.toml']
  const target = settings.match(
    /^board\s*=\s*["'](?:boards\/)?(chiare|diretta)(?:\.toml)?["']/m,
  )?.[1] as Target
  const lang = settings.match(/^framework\s*=\s*["'](rust|arduino|micropython)["']/m)?.[1]
  const runtime = (
    lang === 'rust' && /^executor\s*=\s*["']embassy["']/m.test(settings)
      ? 'embassy'
      : (lang ?? 'rust')
  ) as Runtime
  if (!target)
    throw Error('Open a Chiare or Diretta folder. For a custom board, use the bundled CLI.')
  return {
    id: p.id,
    name: p.name,
    files: p.files,
    baseline: p.files,
    profile: { target, runtime },
    native: { root: p.root, trusted: p.trusted },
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
      action +
      (action === 'run' ? ' --no-monitor' : '') +
      (port ? ' --port ' + port : ''),
  )
  return command<T>('task', { id, action, log, port: port || null })
}
