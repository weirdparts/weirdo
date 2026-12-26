import { readFileSync } from 'node:fs'
import { bits, changeAt, parse } from '../src/simulation/vcd.ts'

const cli = new WebAssembly.Instance(new WebAssembly.Module(readFileSync('weirdo-core.wasm')))
  .exports

/** Run a PIOC program with more `sim:` steps. */
export const simulate = (source, ...steps) =>
  run('src/a.rs', steps.map((step) => `// sim: ${step}\n`).join('') + source)

const bundled = '../crates/weird-pioc-programs/asm/'
/** Run one of the programs that come with Weirdo. */
export const simulateBundled = (name, ...steps) =>
  run(
    name,
    steps.map((step) => `; sim: ${step}\n`).join('') + readFileSync(bundled + name, 'utf8'),
    { 'delay.asm': readFileSync(bundled + 'delay.asm', 'utf8') },
  )

function run(path, source, more) {
  const files = { [path]: source, ...more }
  const input = Buffer.from(JSON.stringify({ pioc: { path, line: 1 }, files }))
  const place = cli.input(input.length)
  new Uint8Array(cli.memory.buffer, place, input.length).set(input)
  const size = cli.execute()
  const done = JSON.parse(Buffer.from(cli.memory.buffer, cli.output(), size).toString())
  if (done.error || done.errors.length) throw Error(done.error ?? done.errors.join('\n'))
  return { ...done, waves: parse(new TextEncoder().encode(done.waves)) }
}

/** The levels of IO0 and IO1 at a clock, as two bits. */
export function levelsAt({ waves }, clock) {
  const pins = waves.scopes[0].signals.filter(({ name }) => /^IO/.test(name))
  const at = (clock * 1e12) / 48e6
  return pins.reduce(
    (sum, pin, i) => sum | (+(bits(waves, pin, changeAt(pin, at)) === '1') << i),
    0,
  )
}
