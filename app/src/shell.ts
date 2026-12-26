import { boards, resolveBoard, type Target, type Runtime, available, runtimes } from './boards'
import { chooseInput, download, type Files, type Workspace } from './workspace'
import { isBench, isHdl, isVhdl } from './verilog/files'
import { provable } from './prove/store'
import { library } from './verilog/library'
import {
  plan,
  inspectProject,
  completions,
  type DeviceCommand,
  type ImageRequest,
  type PiocRun,
} from './cli'
import { hasProgram } from './pioc/program'
export type { MonitorOptions } from './cli'

export type ConsoleIO = {
  signal: AbortSignal
  print: (text: string) => void
  receive: (text: string) => void
  input?: (data: string) => void
}

export type Actions = {
  workspace: Workspace
  update: (changes: Files) => void
  open: (file: string) => void
  create: (
    name: string,
    target: Target,
    runtime: Runtime,
    persistent?: boolean,
    chooseParent?: boolean,
  ) => Promise<void>
  build: (io: ConsoleIO, action: 'build' | 'sync' | 'flash', image?: ImageRequest) => Promise<void>
  simulate: (
    io: ConsoleIO,
    testbench: string | undefined,
    show: { waves: boolean; coverage: boolean },
  ) => Promise<void>
  checkBuilt: (io: ConsoleIO, testbench: string | undefined) => Promise<void>
  /** Tell what a PIOC program did in the simulator, and maybe show it. */
  showProgram: (io: ConsoleIO, done: PiocRun, waves: boolean) => Promise<void>
  prove: (io: ConsoleIO, file: string | undefined, clocks: number) => Promise<void>
  device: (io: ConsoleIO, operation: DeviceCommand) => Promise<void>
}

const builtins = ['help', 'ls', 'cd', 'pwd', 'cat', 'open', 'clear', 'history', 'weirdo']
const targets = Object.keys(boards) as Target[]
const shellHelp = [
  'weirdo                   Board, build, USB and project commands',
  'ls [path]   cd [dir]   pwd   cat <file>   open <file>',
  'history     history -c       clear        help',
  '↑/↓ history   → accept suggestion   Tab complete   Ctrl+R search',
  'Ctrl+C cancel   Ctrl+L clear   Ctrl+A/E start/end   Ctrl+W delete word',
].join('\n')

function words(line: string) {
  const args: string[] = []
  let quote = '',
    word = '',
    escaped = false
  for (const c of line) {
    if (escaped) {
      word += c
      escaped = false
    } else if (c === '\\' && quote !== "'") escaped = true
    else if (quote) {
      if (c === quote) quote = ''
      else word += c
    } else if (c === '"' || c === "'") quote = c
    else if (/\s/.test(c)) {
      if (word) args.push(word)
      word = ''
    } else word += c
  }
  if (quote || escaped) throw Error('Unfinished quote or escape')
  if (word) args.push(word)
  return args
}

function path(cwd: string, name: string) {
  const parts: string[] = []
  const value = name.replace(/^~(?=\/|$)/, '/')
  for (const part of (value.startsWith('/') ? value : cwd + '/' + value).split('/')) {
    if (part === '..') parts.pop()
    else if (part && part !== '.') parts.push(part)
  }
  return parts.join('/')
}

async function ports() {
  const hex = (n: number | undefined) => (n == null ? '????' : n.toString(16).padStart(4, '0'))
  const serial = (await navigator.serial?.getPorts?.()) ?? []
  type UsbDevice = { vendorId: number; productId: number; productName?: string }
  const { usb: api } = navigator as Navigator & { usb?: { getDevices(): Promise<UsbDevice[]> } }
  const usb = (await api?.getDevices?.()) ?? []
  const rows = serial.map((p) => {
    const info = p.getInfo()
    return 'Serial  ' + hex(info.usbVendorId) + ':' + hex(info.usbProductId)
  })
  for (const d of usb)
    rows.push('USB     ' + hex(d.vendorId) + ':' + hex(d.productId) + '  ' + (d.productName ?? ''))
  return rows.join('\n') || 'No ports granted to this site. Use Connect to choose a board.'
}

export class BrowserShell {
  cwd = ''
  private binaries: Record<string, number[]> = Object.create(null)
  constructor(private actions: () => Actions) {}
  get board() {
    return resolveBoard(this.actions().workspace)
  }
  private entries(dir: string) {
    const prefix = dir ? dir + '/' : ''
    const entries = new Set<string>()
    for (const file of [
      ...Object.keys(this.actions().workspace.files),
      ...Object.keys(this.binaries),
    ]) {
      if (!file.startsWith(prefix)) continue
      const rest = file.slice(prefix.length)
      entries.add(rest.includes('/') ? rest.slice(0, rest.indexOf('/') + 1) : rest)
    }
    return [...entries].sort()
  }
  complete(before: string) {
    const tokens = before.trimStart().split(/\s+/)
    const prefix = tokens.pop() ?? ''
    let choices: string[] = []
    if (!tokens.length) choices = builtins
    else if (tokens.at(-1) === '--board')
      choices = tokens.includes('init') ? targets : [...targets, 'aria']
    else if (tokens.at(-1) === '--env') {
      try {
        choices = [inspectProject(this.actions().workspace.files['weird.toml']).environment]
      } catch {
        choices = []
      }
    } else if (tokens.at(-1) === '--runtime') {
      const index = tokens.indexOf('--board')
      const board = index === -1 ? this.board.id : tokens[index + 1]
      choices = available(board === 'diretta' ? 'diretta' : 'chiare')
    } else if (tokens[0] === 'weirdo') {
      choices = completions(tokens.slice(1))
      if (tokens.at(-1) === 'check') choices.push(...targets)
      if (tokens.at(-1) === 'sim' && tokens[1] === 'pioc')
        for (const [path, text] of Object.entries(this.actions().workspace.files)) {
          if (hasProgram(path, text)) choices.push(path)
        }
      else if (tokens.at(-1) === 'sim')
        choices.push(...Object.keys(this.actions().workspace.files).filter(isBench))
      if (tokens.at(-1) === 'prove')
        for (const [path, text] of Object.entries(this.actions().workspace.files))
          if (provable(path, text)) choices.push(path)
      if (tokens[1] === 'fmt')
        choices.push(
          ...Object.keys(this.actions().workspace.files).filter((k) => isHdl(k) && !isVhdl(k)),
        )
      if (tokens.at(-1) === 'block') choices.push(...library.map(({ name }) => name))
      if (tokens.at(-1) === '--format') choices = ['c', 'rust', 'bin', 'list']
    }
    if (
      ['ls', 'cat', 'cd', 'open'].includes(tokens[0]) ||
      ['check', 'asm', 'disasm', '--path'].includes(tokens.at(-1) ?? '')
    ) {
      const base = prefix.slice(0, prefix.lastIndexOf('/') + 1)
      const names = this.entries(path(this.cwd, base))
      choices = [
        ...choices,
        ...names.filter((k) => tokens[0] !== 'cd' || k.endsWith('/')).map((k) => base + k),
      ]
    }
    return choices.filter((k) => k.startsWith(prefix))
  }

  async execute(line: string, io: ConsoleIO) {
    const [cmd, ...args] = words(line)
    const {
      workspace: { files },
      open,
    } = this.actions()
    if (!cmd) return
    if (cmd === 'weirdo') return this.weirdo(args, io)
    if (cmd === 'help')
      return args[0] === 'weirdo'
        ? this.weirdo(['help', ...args.slice(1)], io)
        : io.print(shellHelp)
    if (cmd === 'pwd') return io.print('/' + this.cwd)
    const file = path(this.cwd, args[0] ?? (cmd === 'cd' ? '/' : '.'))
    if (args.length > 1) throw Error(cmd + ': expected one path')
    if (cmd === 'ls' || cmd === 'cd') {
      if (cmd === 'ls' && Object.hasOwn(files, file)) return io.print(file)
      const names = this.entries(file)
      if (!names.length) throw Error(cmd + ': no such directory: ' + args[0])
      if (cmd === 'cd') this.cwd = file
      else io.print(names.join('  '))
      return
    }
    if (cmd === 'cat' || cmd === 'open') {
      if (!args.length || !Object.hasOwn(files, file))
        throw Error(cmd + ': expected a project file')
      if (cmd === 'open') open(file)
      else io.print(files[file].replace(/\n$/, ''))
      return
    }
    throw Error(cmd + ': command not found. Type help for browser commands.')
  }

  private async weirdo(args: string[], io: ConsoleIO) {
    const actions = this.actions()
    const { files } = actions.workspace
    const board = this.board
    if (args.length === 1 && args[0] === 'board')
      return io.print(
        [
          board.name,
          board.chip,
          runtimes[board.runtime].label,
          board.arch,
          board.flashKiB + ' KiB',
        ].join('  '),
      )
    const additions: Files = {}
    const imported: string[] = []
    let reply = plan(args, this.cwd, board, files, this.binaries)
    if ('action' in reply && reply.action === 'read') {
      io.print('Select ' + reply.file + ' to inspect it.')
      const bytes = await chooseInput(reply.file, reply.binary ? 4096 : 1048576)
      if (io.signal.aborted) return
      const { path } = reply
      reply = reply.binary
        ? plan(args, this.cwd, board, files, { [path]: Array.from(bytes) })
        : plan(args, this.cwd, board, {
            ...files,
            [path]: new TextDecoder('utf-8', { fatal: true }).decode(bytes),
          })
    }
    while ('action' in reply && reply.action === 'fetch') {
      const { fetchLibrary } = await import('./packages')
      if (imported.length >= 16 || imported.includes(reply.folder))
        throw Error('Too many library requests.')
      const folder = reply.folder
      if (Object.keys(files).some((k) => k.startsWith(folder + '/')))
        throw Error('Refusing to overwrite ' + reply.folder)
      io.print('Resolving ' + reply.name + '…')
      Object.assign(additions, await fetchLibrary(reply, io.signal))
      if (io.signal.aborted) return
      if (this.actions().workspace.files !== files) throw Error('Project changed. Retry add.')
      imported.push(reply.folder)
      reply = plan(args, this.cwd, board, { ...files, ...additions }, undefined, false, imported)
    }
    if ('text' in reply) {
      io.print(reply.text + (/^weirdo \d+\.\d+\.\d+$/.test(reply.text) ? ' (browser)' : ''))
      if (!args.length || (args.length === 1 && ['--help', '-h', 'help'].includes(args[0])))
        io.print(
          'Browser · Use weirdo board list for available targets. Some commands require desktop tools.',
        )
      return
    }
    switch (reply.action) {
      case 'boards':
        return io.print(
          Object.values(boards)
            .map(
              (t) =>
                (t.id === board.id ? '* ' : '  ') +
                t.id +
                '  ' +
                t.chip +
                '  ' +
                available(t.id)
                  .map((r) => runtimes[r].label)
                  .join(', '),
            )
            .join('\n') + '\n  aria  CH572  identification only',
        )
      case 'init':
        return actions.create(reply.name, reply.target, reply.runtime)
      case 'ports':
        return io.print(await ports())
      case 'image':
        return actions.build(io, 'flash', reply)
      case 'run':
        return actions.build(io, 'flash')
      case 'build':
      case 'sync':
      case 'flash':
        return actions.build(io, reply.action)
      case 'circuit': {
        const { inspect } = await import('./circuit/report')
        const { text, report } = await inspect(actions.workspace, io.print)
        if (!io.signal.aborted) io.print(reply.json ? JSON.stringify(report) : text.trimEnd())
        return
      }
      case 'sim':
        if (reply.built) return actions.checkBuilt(io, reply.testbench)
        return actions.simulate(io, reply.testbench, reply)
      case 'pioc':
        return actions.showProgram(io, reply.simulation, reply.waves)
      case 'prove':
        return actions.prove(io, reply.file ?? undefined, reply.clocks)
      case 'info':
      case 'erase':
      case 'monitor':
        return actions.device(io, reply)
      case 'write': {
        const { path, bytes, binary, note } = reply
        if (Object.hasOwn(files, path) || Object.hasOwn(this.binaries, path))
          throw Error(path + ' already exists.')
        if (binary) {
          if (!/^(src\/)?[\w-]+\.bin$/.test(path))
            throw Error('Use a .bin filename in the project root or src/.')
          this.binaries[path] = bytes
          download(path.split('/').at(-1)!, new Uint8Array(bytes))
          io.print('Downloaded ' + path + '. Available to pioc disasm until this terminal closes.')
        } else {
          if (!/^(src|fabric)\//.test(path)) throw Error('Save generated source files in src/.')
          actions.update({ [path]: new TextDecoder().decode(new Uint8Array(bytes)) })
          io.print('Wrote ' + path + (note ? '\n\n' + note : ''))
        }
        return
      }
      case 'packages':
        if (Object.keys(reply.changes).length) actions.update({ ...additions, ...reply.changes })
        if (reply.message) io.print(reply.message)
        if (reply.sync) await actions.build(io, 'sync')
        return
      case 'prune':
        return io.print(await (await import('./packages')).prune())
      default:
        throw Error('Unexpected operation from Weirdo.')
    }
  }
}
