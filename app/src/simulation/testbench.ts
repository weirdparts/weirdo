import type { Files } from '../workspace'
import type { Bench } from './icarus'
import { isBench, isUnit, stem } from '../verilog/files.ts'
import { parseFile, type Item } from '../verilog/parse.ts'
import { dependencies } from '../verilog/uses.ts'

export const benchFor = (path: string) => path.replace(/\.(s?v)$/, '_tb.$1')

/** The module that a file is named after, or its last one. */
function main(path: string, text: string) {
  const found = parseFile(path, text).modules.filter((m) => m.kind === 'module')
  const name = stem(path).toLowerCase()
  return found.find((m) => m.name.toLowerCase() === name) ?? found.at(-1)
}

/** The testbench to run from `path`: itself, its own, or the project's only one. */
export function chooseBench(files: string[], path?: string, last?: string) {
  const all = files.filter((file) => isUnit(file) && isBench(file))
  if (path && all.includes(path)) return path
  if (path && isUnit(path)) return all.find((file) => file === benchFor(path))
  if (last && all.includes(last)) return last
  return all.length === 1 ? all[0] : undefined
}

/** The testbenches that `weirdo sim` runs: all, or those for a file or its name. */
export function matchBenches(files: string[], name?: string) {
  const all = files.filter((file) => isUnit(file) && isBench(file)).sort()
  if (!name) {
    if (!all.length)
      throw Error('This project has no testbench. Add one, such as fabric/blinker_tb.v.')
    return all
  }
  const short = (path: string) => stem(path).replace(/_tb$/, '')
  const found = all.filter((file) =>
    name.includes('/') ? file === name || file === benchFor(name) : short(file) === short(name),
  )
  if (found.length > 1) throw Error(`${name} could be ${found.join(' or ')}. Give its path.`)
  if (!found.length) throw Error(`No testbench ${name}. Their names end in _tb.v or _tb.sv.`)
  return found
}

export function gather(files: Files, bench: string): Bench {
  const top = main(bench, files[bench])?.name
  if (!top) throw Error('Add a module to ' + bench + '.')
  return { files, sources: dependencies(files, bench), top }
}

/** A testbench that drives the inputs of the module in `path`. */
export function testbench(path: string, source: string, clock = 20) {
  const module = main(path, source)
  if (!module) throw Error('Add a module to ' + path + '.')
  const { name, items } = module
  const parameters = items.filter((i) => i.kind === 'parameter')
  const ports = items.filter((i) => /put$|^inout$/.test(i.kind))
  const clk = ports.find((p) => p.kind === 'input' && /^(clk|clock)$/i.test(p.name))
  const has = (port: string) => ports.some((p) => p.name === port)
  const bus = clk && ['bus_we', 'bus_addr', 'bus_wdata', 'bus_rdata'].every(has)
  const range = (port: Item) => (port.range ? port.range + ' ' : '')
  const lines = ['`timescale 1ns / 1ns', '', `module ${stem(benchFor(path))};`]
  for (const p of parameters) lines.push(`  localparam ${p.name} = ${p.value};`)
  for (const p of ports)
    lines.push(
      p.kind === 'input' ? `  reg ${range(p)}${p.name} = 0;` : `  wire ${range(p)}${p.name};`,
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
