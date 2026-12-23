import type { Workspace } from '../workspace'
import type { Build } from '../build'
import { task, command } from './bridge'
export const diagnose = (line: string) => {
  const match = line.match(
    /(?:^|[\\/\s])((?:src|boards)[\\/][^:]+|weird\.toml):(\d+):(\d+)(?:: (?:fatal )?error: (.*))?/,
  )
  return match
    ? [
        {
          path: match[1].replaceAll('\\', '/'),
          line: +match[2],
          column: +match[3],
          message: match[4] || line.trim(),
        },
      ]
    : []
}
async function hash(bytes: Uint8Array) {
  const value = await crypto.subtle.digest('SHA-256', bytes.slice())
  return Array.from(new Uint8Array(value), (v) => v.toString(16).padStart(2, '0')).join('')
}
export class Compiler {
  private active?: string
  cancel() {
    if (this.active) void command('cancel', { id: this.active })
  }
  async prepare(ws: Workspace, log: (s: string) => void) {
    await task(ws.id, 'sync', log)
  }
  async build(ws: Workspace, log: (s: string) => void): Promise<Build> {
    this.active = ws.id
    const start = performance.now()
    try {
      const b = await task<{
        image: number[]
        elf: number[]
        fabric: number[]
        packed: boolean
        target: string
        boot: string
      }>(ws.id, 'build', log)
      if (b.target !== ws.profile.target)
        throw Error('Board changed. Reopen the folder before uploading.')
      const image = new Uint8Array(b.image),
        elf = new Uint8Array(b.elf),
        fabric = new Uint8Array(b.fabric)
      const result = {
        image,
        elf,
        sha256: await hash(image),
        ms: Math.round(performance.now() - start),
        ram: b.boot === 'ag32-usb-sram',
        packed: b.packed,
      }
      return b.target === 'chiare'
        ? { ...result, target: 'chiare' }
        : { ...result, target: 'diretta', fabric, fabricHash: await hash(fabric) }
    } finally {
      this.active = undefined
    }
  }
}
