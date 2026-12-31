import { sketch } from './sketch'
import { controller } from './packs'
import {
  circuit,
  explainCircuit,
  type CircuitError,
  loadCli,
  plan,
  reportCircuit,
  validateConfig,
  type Circuit,
  type ImageRequest,
} from './cli'
import { buildCircuit, cancelCircuit, drawBuilt } from './fabric/build'
import { boards, resolveBoard, runtimes, type Target } from './boards'
import CompilerWorker from '../../web/compiler/worker.js?worker'
import { checkRustSdk, chooseInput, sources, type Workspace, type Files } from './workspace'

export type Build = (
  | { target: 'logica' }
  | { target: 'd121' }
  | { target: 'diretta'; fabric: Uint8Array; fabricHash: string }
) & {
  image: Uint8Array
  elf: Uint8Array
  sha256: string
  ms: number
  ram: boolean
  packed: boolean
  /** The program holds the debugger. */
  debug?: boolean
  /** The program has no USB, so the board does not come back after an upload. */
  silent?: boolean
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
  const m = line.match(
    /^((?:src|fabric)\/[^:]+|weird\.toml):(\d+)(?::(\d+))?: (?:fatal )?(error|warning)(?:\[\w+\])?: (.*)$/,
  )
  return m
    ? [
        {
          path: m[1],
          line: +m[2],
          column: +(m[3] ?? 1),
          message: m[5],
          ...(m[4] === 'warning' && { severity: 'warning' as const }),
        },
      ]
    : []
}

async function sha256(bytes: Uint8Array) {
  const hash = await crypto.subtle.digest('SHA-256', bytes.slice())
  return Array.from(new Uint8Array(hash), (b) => b.toString(16).padStart(2, '0')).join('')
}

// Logica programs built here always start USB, but an imported ELF may not. The
// CLI looks for the same symbol. Only a program that starts USB has the driver's
// buffers.
function startsUsb(elf: Uint8Array) {
  return new TextDecoder('latin1').decode(elf).includes('weird_hal_wch3usb3DMA')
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
    cancelCircuit()
  }
  async build(
    ws: Workspace,
    log: (s: string) => void,
    external?: ImageRequest,
    debug = false,
  ): Promise<Build> {
    const generation = this.generation
    const { files } = ws
    const board = resolveBoard(ws)
    if (external) {
      const issue = validateConfig(board, files).diagnostics[0]
      if (issue) throw Error(issue.message)
      const name = external.file.replace(/^\.\//, '')
      log('Select ' + name + ' to check it for ' + (external.ram ? 'RAM' : 'flash') + '.')
      const elf = await chooseInput(name, 2097152)
      if (generation !== this.generation) throw Error('Build canceled')
      const design = this.circuit(ws)
      const result = await this.request(ws, log, false, design, undefined, {
        name,
        elf,
        ram: external.ram,
      })
      if (!result) throw Error('Missing checked firmware.')
      return {
        ...(await this.pair(ws, result, design, log)),
        silent: board.id === 'logica' ? !startsUsb(elf) : design.usb === false,
      }
    }
    await loadCli()
    if (generation !== this.generation) throw Error('Build canceled')
    const inputs = plan([], '', board, files, undefined, true)
    if (!('action' in inputs) || inputs.action !== 'inputs') throw Error('Missing compiler inputs.')
    const design = this.circuit(ws)
    // MicroPython holds its circuit in the program. The others are saved beside it.
    const python = board.runtime === 'micropython'
    const image =
      python && !design.circuit?.packaged ? await this.image(ws, design, log) : undefined
    const result = await this.request(
      ws,
      log,
      false,
      design,
      sketch({ ...sources(files, board.runtime, inputs.roots), ...inputs.headers }),
      undefined,
      debug,
      image,
    )
    if (!result) throw Error('Compiler returned no firmware.')
    const paired = python ? result : await this.pair(ws, result, design, log)
    return { ...paired, silent: design.usb === false }
  }
  async prepare(ws: Workspace, log: (s: string) => void) {
    await this.request(ws, log, true)
  }
  private circuit(ws: Workspace): Circuit {
    const board = resolveBoard(ws)
    return board.id === 'diretta' ? circuit(board, ws.files) : {}
  }
  // The compiler pairs firmware with the starter's circuit. Replace it with the project's.
  private async pair(
    ws: Workspace,
    build: Build,
    design: Circuit,
    log: (s: string) => void,
  ): Promise<Build> {
    if (build.target !== 'diretta') return build
    if (!design.circuit || design.circuit.packaged) {
      if (!build.packed)
        log(
          'Paired FPGA circuit · USB serial' +
            (resolveBoard(ws).runtime === 'rust' ? '' : ' + D2 on IO18'),
        )
      return build
    }
    const start = performance.now()
    const fabric = await this.image(ws, design, log)
    return {
      ...build,
      fabric,
      fabricHash: await sha256(fabric),
      ms: build.ms + Math.round(performance.now() - start),
    }
  }
  /** Build the project's own circuit. */
  private async image(ws: Workspace, { circuit }: Circuit, log: (s: string) => void) {
    const generation = this.generation
    for (const [name, address] of circuit!.addresses)
      log('Circuit ' + name + ' · registers at 0x' + address.toString(16))
    let fabric: Uint8Array
    try {
      const { files, pcf, request } = circuit!
      fabric = await buildCircuit({ files, pcf, request }, log)
    } catch (error) {
      if (generation !== this.generation) throw error
      const failure = error as CircuitError
      const reason = explainCircuit(resolveBoard(ws), ws.files, failure)
      if (reason) log(reason)
      else for (const line of failure.message.trim().split('\n').slice(-12)) log(line)
      if (failure.mapped) throw Error('The circuit is too slow for its clock.')
      throw Error(reason ? 'Check the code.' : 'The circuit did not fit or route.')
    }
    await this.warn(ws, circuit!, log)
    if (generation !== this.generation) throw Error('Build canceled')
    log('Built the circuit · SHA-256 ' + (await sha256(fabric)).slice(0, 12))
    return fabric
  }
  /** Say which signals a register can catch while they change. */
  private async warn(
    ws: Workspace,
    circuit: NonNullable<Circuit['circuit']>,
    log: (s: string) => void,
  ) {
    try {
      const drawn = await drawBuilt(circuit, circuit.schematic, log)
      const board = resolveBoard(ws)
      const results = { ...drawn, log: '', layout: '' }
      const { warnings, rules } = reportCircuit(board, ws.files, results).report
      const lines = rules.some((rule) => rule.problem) && validateConfig(board, ws.files).rules
      if (lines)
        rules.forEach(({ problem }, i) => {
          if (problem) log(`weird.toml:${lines[i].line}:1: warning: ${problem}.`)
        })
      for (const { at, message } of warnings)
        log(`${at.path}:${at.line}:${at.column}: warning: ${message}.`)
    } catch {
      // The image is good without them.
    }
  }
  private async request(
    ws: Workspace,
    log: (s: string) => void,
    prepareOnly: boolean,
    design?: Circuit,
    inputs?: Files,
    imported?: { name: string; elf: Uint8Array; ram: boolean },
    debug = false,
    fabric?: Uint8Array,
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
    const config = validateConfig(board, ws.files)
    // The debugger does not fit in the 8 KiB of a program in RAM.
    const flash = bare && (debug || !!config.rustFlash)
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
            board: design?.board ?? undefined,
            assembly: design?.assembly,
            links: design?.links,
            linker: design?.linker,
            clock: design?.clock_hz,
            fabric,
            elf: imported?.elf,
            ram,
            debug,
            capture: !!config.pins?.on,
            pioc: !!config.pioc,
            live: !!config.live,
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
            else resolve({ ...data, debug, imported: imported?.name })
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
