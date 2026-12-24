import { sketch } from './sketch'
import { controller } from './packs'
import { loadCli, plan, validateConfig, type ImageRequest } from './cli'
import { boards, resolveBoard, runtimes, type Target } from './boards'
import CompilerWorker from '../../web/compiler/worker.js?worker'
import { checkRustSdk, chooseInput, sources, type Workspace, type Files } from './workspace'

export type Build = (
  | { target: 'chiare' }
  | { target: 'd121' }
  | { target: 'diretta'; fabric: Uint8Array; fabricHash: string }
) & {
  image: Uint8Array
  elf: Uint8Array
  sha256: string
  ms: number
  ram: boolean
  packed: boolean
  extension?: string
  imported?: string
}
export type Diagnostic = {
  path: string
  line: number
  column: number
  message: string
  severity?: 'warning'
}
export const diagnose = (line: string): Diagnostic[] => {
  const m = line.match(/^(src\/[^:]+):(\d+):(\d+): (?:fatal )?(error|warning)(?:\[\w+\])?: (.*)$/)
  return m
    ? [
        {
          path: m[1],
          line: +m[2],
          column: +m[3],
          message: m[5],
          ...(m[4] === 'warning' && { severity: 'warning' as const }),
        },
      ]
    : []
}

export class Compiler {
  private worker?: Worker
  private target?: Target
  private runtime?: string
  private abort?: () => void
  private generation = 0
  cancel() {
    this.generation++
    this.worker?.terminate()
    this.worker = undefined
    this.abort?.()
  }
  async build(ws: Workspace, log: (s: string) => void, external?: ImageRequest): Promise<Build> {
    const generation = this.generation
    const { files } = ws
    const board = resolveBoard(ws)
    if (Object.keys(files).some((p) => p.endsWith('.v')))
      throw Error(
        'A custom FPGA circuit needs native placement and routing. Use FPGA: Synthesize Verilog to export a netlist.',
      )
    if (external) {
      const issue = validateConfig(board, files).diagnostics[0]
      if (issue) throw Error(issue.message)
      const name = external.file.replace(/^\.\//, '')
      log('Select ' + name + ' to check it for ' + (external.ram ? 'RAM' : 'flash') + '.')
      const elf = await chooseInput(name, 2097152)
      if (generation !== this.generation) throw Error('Build canceled')
      const result = await this.request(ws, log, false, undefined, {
        name,
        elf,
        ram: external.ram,
      })
      if (!result) throw Error('Missing checked firmware.')
      return result
    }
    await loadCli()
    if (generation !== this.generation) throw Error('Build canceled')
    const inputs = plan([], '', board, files, undefined, true)
    if (!('action' in inputs) || inputs.action !== 'inputs') throw Error('Missing compiler inputs.')
    const result = await this.request(
      ws,
      log,
      false,
      sketch(sources(files, board.runtime, inputs.roots)),
    )
    if (!result) throw Error('Compiler returned no firmware.')
    return result
  }
  async prepare(ws: Workspace, log: (s: string) => void) {
    await this.request(ws, log, true)
  }
  private async request(
    ws: Workspace,
    log: (s: string) => void,
    prepareOnly: boolean,
    inputs?: Files,
    imported?: { name: string; elf: Uint8Array; ram: boolean },
  ): Promise<Build | undefined> {
    if (import.meta.env.PROD) await controller()
    if (this.abort) throw Error('Build already running')
    const board = resolveBoard(ws)
    const target = board.id
    // Rust ELF imports need the active executor identity and matching circuit.
    // Packed Python imports supply their own VM in the second payload.
    const runtime = imported && board.runtime === 'micropython' ? 'arduino' : board.runtime
    const python = runtime === 'micropython'
    const bare = target === 'diretta' && runtime === 'rust'
    const flash = bare && !!validateConfig(board, ws.files).rustFlash
    const ram = imported ? imported.ram : bare && !flash
    if (runtimes[runtime].cargo) {
      if (ram !== (bare && !flash))
        throw Error('Select the Rust project that matches this ELF’s RAM or flash layout.')
      const generation = this.generation
      await checkRustSdk(ws)
      if (generation !== this.generation) throw Error('Build canceled')
    }
    const profile = flash ? 'rust-flash' : runtime
    if (target !== this.target || profile !== this.runtime) this.cancel()
    this.runtime = profile
    this.target = target
    const ready = !!this.worker
    const worker = (this.worker ??= new CompilerWorker())
    return new Promise((resolve, reject) => {
      const finish = () => {
        this.abort = undefined
        clearTimeout(timer)
        worker.onmessage = worker.onerror = null
      }
      const timer = setTimeout(() => this.cancel(), 120000)
      this.abort = () => {
        finish()
        reject(Error('Build canceled'))
      }
      worker.onerror = (e) => {
        worker.terminate()
        this.worker = undefined
        finish()
        reject(Error(e.message || 'Compiler stopped'))
      }
      const run = () => {
        if (prepareOnly) {
          finish()
          resolve(undefined)
        } else
          worker.postMessage({
            type: 'build',
            files: inputs,
            elf: imported?.elf,
            ram,
          })
      }
      worker.onmessage = ({ data }) => {
        switch (data.type) {
          case 'log':
            log(data.line)
            break
          case 'ready':
            run()
            break
          case 'built':
            finish()
            if (
              data.target !== target ||
              data.ram !== ram ||
              (!imported && data.packed !== python) ||
              (data.packed && (data.ram || target !== 'diretta' || data.image?.length !== 36864)) ||
              (target === 'diretta' && (data.fabric?.length !== 99944 || !data.fabricHash))
            )
              reject(Error('Compiler returned an incomplete or mismatched board image.'))
            else resolve({ ...data, imported: imported?.name })
            break
          case 'error':
            worker.terminate()
            this.worker = undefined
            finish()
            reject(Error(data.message))
            break
        }
      }
      if (ready) run()
      else {
        log('Loading and checking the ' + boards[target].name + ' toolchain…')
        worker.postMessage({
          type: 'prepare',
          target,
          python,
          runtime,
          flash,
          root: location.origin + '/',
        })
      }
    })
  }
}
