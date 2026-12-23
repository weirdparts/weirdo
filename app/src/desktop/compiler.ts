import type { Workspace } from '../workspace'
import type { Build } from '../build'
import { task, command } from './bridge'
export const diagnose = (line: string) => {
  const plain = line.replace(/\x1b\[[0-9;]*m/g, '')
  const match = plain.match(
    /(?:^|[\\/\s"'])((?:src|boards|libraries|include|examples|fabric)[\\/][^:"'\n]+?|(?:weird|Cargo)\.toml|build\.rs)(?::(\d+)(?::(\d+))?|\((\d+)(?:,(\d+))?\)|", line (\d+))(?::?\s*(.*))?/,
  )
  return match
    ? [
        {
          path: match[1].replaceAll('\\', '/'),
          line: +(match[2] || match[4] || match[6]),
          column: +(match[3] || match[5] || 1),
          message: match[7] || plain.trim(),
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
        extension: string
        elf: number[]
        fabric: number[]
        packed: boolean
        board: string
        target: 'chiare' | 'd121' | 'diretta'
        boot: string
      }>(ws.id, 'build', log)
      if (b.target !== ws.native?.board.target || b.board !== ws.native?.board.board)
        throw Error('Board changed. Reopen the folder before uploading.')
      const image = new Uint8Array(b.image),
        elf = new Uint8Array(b.elf),
        fabric = new Uint8Array(b.fabric)
      const result = {
        image,
        extension: b.extension,
        elf,
        sha256: await hash(image),
        ms: Math.round(performance.now() - start),
        ram: b.boot === 'ag32-usb-sram' || b.boot === 'd121-rom-sram',
        packed: b.packed,
      }
      return b.target !== 'diretta'
        ? { ...result, target: b.target }
        : { ...result, target: 'diretta', fabric, fabricHash: await hash(fabric) }
    } finally {
      this.active = undefined
    }
  }
}
