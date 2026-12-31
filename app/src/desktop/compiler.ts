import type { Workspace } from '../workspace'
import type { Build } from '../build'
import { task, command } from './bridge'
export { diagnose } from './diagnose'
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
  async build(
    ws: Workspace,
    log: (s: string) => void,
    _external?: unknown,
    debug = false,
  ): Promise<Build> {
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
        target: 'logica' | 'd121' | 'diretta'
        boot: string
        manual_upload: boolean
      }>(ws.id, debug ? 'build-debug' : 'build', log)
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
        silent: b.manual_upload,
        debug,
      }
      return b.target !== 'diretta'
        ? { ...result, target: b.target }
        : { ...result, target: 'diretta', fabric, fabricHash: await hash(fabric) }
    } finally {
      this.active = undefined
    }
  }
}
