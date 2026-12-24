import type { Files } from '../workspace'
import type { Bench } from './icarus'

export const isBench = (path: string) => /_tb\.v$/.test(path)
export const isVerilog = (path: string) => /^(src|fabric)\/.*\.v$/.test(path)
export const benchFor = (path: string) => path.replace(/\.v$/, '_tb.v')

const strip = (text: string) => text.replace(/"(?:\\.|[^"\\\n])*"|\/\*[^]*?\*\/|\/\/.*/g, ' ')
const modules = (text: string) =>
  Array.from(strip(text).matchAll(/\bmodule\s+(?:automatic\s+)?([a-zA-Z_]\w*)/g), (m) => m[1])
const stem = (path: string) => path.split('/').at(-1)!.slice(0, -2)
const main = (path: string, text: string) => {
  const found = modules(text)
  return found.find((name) => name.toLowerCase() === stem(path).toLowerCase()) ?? found.at(-1)
}

/** The testbench to run from `path`: itself, its own, or the project's only one. */
export function chooseBench(files: string[], path?: string, last?: string) {
  const all = files.filter((file) => isVerilog(file) && isBench(file))
  if (path && all.includes(path)) return path
  if (path && isVerilog(path)) return all.find((file) => file === benchFor(path))
  if (last && all.includes(last)) return last
  return all.length === 1 ? all[0] : undefined
}

/** The testbench with the files whose modules it uses, directly or not. */
export function gather(files: Files, bench: string): Bench {
  const top = main(bench, files[bench])
  if (!top) throw Error('Add a module to ' + bench + '.')
  const owners = new Map<string, string[]>()
  for (const [path, text] of Object.entries(files))
    if (isVerilog(path) && !isBench(path))
      for (const name of modules(text)) owners.set(name, [...(owners.get(name) ?? []), path])
  const sources = [bench]
  for (const path of sources)
    for (const word of new Set(strip(files[path]).match(/[a-zA-Z_]\w*/g)))
      for (const owner of owners.get(word) ?? []) if (!sources.includes(owner)) sources.push(owner)
  return { files, sources, top }
}

type Port = { name: string; direction: string; range: string }

/** The parameters and ports of the module that `path` is named after. */
function header(path: string, source: string) {
  const text = strip(source)
  const name = main(path, source)
  if (!name) throw Error('Add a module to ' + path + '.')
  const start = text.search(new RegExp('\\bmodule\\s+(automatic\\s+)?' + name + '\\b'))
  const body = text.slice(start, text.indexOf('endmodule', start))
  const semicolon = body.indexOf(';')
  // Ports are declared in the header, or after a header that only names them.
  const ansi = /\b(input|output|inout)\b/.test(body.slice(0, semicolon))
  const parameters = Array.from(
    body
      .slice(0, ansi ? semicolon : undefined)
      .matchAll(
        /\bparameter\b\s*(?:integer|signed|\[[^\]]*\]|\s)*([a-zA-Z_]\w*)\s*=\s*((?:\([^()]*\)|[^,;()])+)/g,
      ),
    (m) => ({ name: m[1], value: m[2].trim() }),
  )
  const ports: Port[] = []
  const declared = ansi ? body.slice(0, semicolon) : body
  for (const [, direction, rest] of declared.matchAll(
    /\b(input|output|inout)\b((?:(?!\b(?:input|output|inout)\b)[^;])*)/g,
  )) {
    const range = rest.match(/^\s*(?:(?:wire|reg|logic|signed)\s*)*(\[[^\]]*\])?/)
    const list = rest.slice(range?.[0].length ?? 0).replace(/=[^,]*/g, '')
    for (const port of list.match(/[a-zA-Z_]\w*/g) ?? [])
      ports.push({ name: port, direction, range: range?.[1]?.replace(/\s+/g, '') ?? '' })
  }
  return { name, parameters, ports }
}

/** A testbench that drives the inputs of the module in `path`. */
export function testbench(path: string, source: string, clock = 20) {
  const { name, parameters, ports } = header(path, source)
  const clk = ports.find((p) => p.direction === 'input' && /^(clk|clock)$/i.test(p.name))
  const has = (port: string) => ports.some((p) => p.name === port)
  const bus = clk && ['bus_we', 'bus_addr', 'bus_wdata', 'bus_rdata'].every(has)
  const range = (port: Port) => (port.range ? port.range + ' ' : '')
  const lines = ['`timescale 1ns / 1ns', '', `module ${stem(benchFor(path))};`]
  for (const p of parameters) lines.push(`  localparam ${p.name} = ${p.value};`)
  for (const p of ports)
    lines.push(
      p.direction === 'input' ? `  reg ${range(p)}${p.name} = 0;` : `  wire ${range(p)}${p.name};`,
    )
  lines.push('')
  const values = parameters.length
    ? ` #(${parameters.map((p) => `.${p.name}(${p.name})`).join(', ')})`
    : ''
  lines.push(`  ${name}${values} dut (`)
  lines.push(ports.map((p) => `    .${p.name}(${p.name})`).join(',\n'), '  );', '')
  if (clk)
    lines.push(`  // ${clock} MHz`, `  always #${500 / clock} ${clk.name} = !${clk.name};`, '')
  if (bus) {
    const index = range(ports.find((p) => p.name === 'bus_addr')!)
    lines.push(
      '  // What the processor does to write and check a register.',
      `  task write(input ${index}index, input [31:0] value);`,
      '    begin',
      `      @(negedge ${clk.name});`,
      '      bus_addr = index;',
      '      bus_wdata = value;',
      '      bus_we = 1;',
      `      @(negedge ${clk.name});`,
      '      bus_we = 0;',
      '    end',
      '  endtask',
      `  task check(input ${index}index, input [31:0] value);`,
      '    begin',
      '      bus_addr = index;',
      '      #1;',
      '      if (bus_rdata !== value)',
      '        $error("register %0d is %0d, expected %0d", index, bus_rdata, value);',
      '    end',
      '  endtask',
      '',
    )
  }
  lines.push('  initial begin', '    // Change the inputs here and check the outputs.')
  lines.push(clk ? `    repeat (20) @(posedge ${clk.name});` : '    #100;')
  lines.push('    $display("Done");', '    $finish;', '  end', 'endmodule', '')
  return lines.join('\n')
}
