import { Tcl } from './tcl.ts'

// The filesystem of a running Yosys (@yowasp/runtime's Directory). The patch
// in patches/ passes it out so the script can read what each command wrote.
export type Tree = { [name: string]: Tree | string | Uint8Array }
type Entry = { data: Uint8Array }
type Root = {
  traverse: (path: string, options?: { create?: 'file'; remove?: boolean }) => Entry
}
export type RunYosys = (
  args: string[],
  files: Tree,
  options: {
    stdin: (length: number) => Uint8Array | null
    stdout: (bytes: Uint8Array | null) => void
    stderr: (bytes: Uint8Array | null) => void
    environment: (environment: { root: Root }) => void
    synchronously: true
  },
) => Tree

const encoder = new TextEncoder()
const decoder = new TextDecoder()

/** Download Yosys, in a worker. */
export async function loadYosys(): Promise<RunYosys> {
  const url = new URL('/yosys/bundle.js', self.location.origin).href
  const { runYosys } = await import(/* @vite-ignore */ url).catch(() => {
    throw Error('Could not download the FPGA tools. Check your connection, then reload Weirdo.')
  })
  // The first run downloads Yosys. Later ones can then run synchronously.
  await runYosys(['-V'], {}, { stdout: null, stderr: null, fetchProgress: () => {} })
  return runYosys
}

// Script lines split at spaces, except inside a quoted word.
function line(args: string[]) {
  for (const arg of args)
    if (!arg || /[\n;#]$|^[#!]/.test(arg) || (/\s/.test(arg) && !/^"[^"]*"$/.test(arg)))
      throw Error('Yosys cannot take the argument ' + JSON.stringify(arg))
  return encoder.encode(args.join(' ') + '\n')
}

const clean = (output: string) => output.replace(/\x1b\[[\d;]*m/g, '').trim()

/** Run Yosys commands. Returns the files they leave. */
export function runScript(run: RunYosys, script: string, files: Tree): Tree {
  let output = ''
  const print = (bytes: Uint8Array | null) => {
    if (bytes) output += decoder.decode(bytes)
  }
  try {
    return run(['-q', '-p', script], files, {
      synchronously: true,
      environment: () => {},
      stdin: () => null,
      stdout: print,
      stderr: print,
    })
  } catch (error) {
    throw Error(clean(output) || String(error))
  }
}

/** Run `script` as `yosys -q -c script sources` does. Returns the files it leaves. */
export function runTcl(
  run: RunYosys,
  script: string,
  sources: string[],
  env: Record<string, string>,
  files: Tree,
  log: (text: string) => void,
): Tree {
  let root: Root
  let output = ''
  let failure: unknown
  let pending = new Uint8Array()
  const print = (bytes: Uint8Array | null) => {
    output = (output + decoder.decode(bytes ?? undefined, { stream: !!bytes })).slice(-65536)
  }
  const tcl = new Tcl({
    env,
    read: (path) => decoder.decode(root.traverse(path.slice(1)).data),
    write: (path, text) => {
      root.traverse(path.slice(1), { create: 'file' }).data = encoder.encode(text)
    },
    remove: (path) => root.traverse(path.slice(1), { remove: true }),
    print: log,
  })
  const steps = tcl.source(script)
  try {
    return run(['-q', ...sources, '-'], files, {
      synchronously: true,
      environment: (environment) => (root = environment.root),
      stdout: print,
      stderr: print,
      stdin(length) {
        try {
          if (!pending.length) {
            const { value, done } = steps.next()
            if (done) return null
            pending = line(value)
          }
        } catch (error) {
          failure = error
          throw error
        }
        const bytes = pending.slice(0, length)
        pending = pending.slice(length)
        return bytes
      },
    })
  } catch (error) {
    if (failure) throw failure
    throw Error(clean(output) || String(error))
  }
}
