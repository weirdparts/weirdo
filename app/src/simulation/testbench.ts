import type { Files } from '../workspace'
import type { Bench } from './icarus'
import { isBench, isPython, isUnit, isVhdl, stem } from '../verilog/files.ts'
import { parseFile, type Item } from '../verilog/parse.ts'
import { dependencies } from '../verilog/uses.ts'
import { context } from '../verilog/vhdl.ts'

export const benchFor = (path: string) => path.replace(/\.(s?v|vhdl?)$/, '_tb.$1')
export const pythonBenchFor = (path: string) => `fabric/${stem(path)}_tb.py`

/** The module that a file is named after, or its last one. */
function main(path: string, text: string) {
  const found = parseFile(path, text).modules.filter((m) => m.kind === 'module')
  const name = stem(path).toLowerCase()
  return found.find((m) => m.name.toLowerCase() === name) ?? found.at(-1)
}

/** Whether `bench` is for `path`. Python and VHDL can be for a file of another kind or folder. */
const tests = (bench: string, path: string) =>
  bench === benchFor(path) ||
  ((isPython(bench) || isVhdl(bench) || isVhdl(path)) && stem(bench) === stem(path) + '_tb')

/** The testbench to run from `path`: itself, its own, or the project's only one. */
export function chooseBench(files: string[], path?: string, last?: string) {
  const all = files.filter(isBench)
  if (path && all.includes(path)) return path
  if (path && isUnit(path))
    return all.find((file) => file === benchFor(path)) ?? all.find((file) => tests(file, path))
  if (last && all.includes(last)) return last
  return all.length === 1 ? all[0] : undefined
}

/** The testbenches that `weirdo sim` runs: all, or those for a file or its name. */
export function matchBenches(files: string[], name?: string) {
  const all = files.filter(isBench).sort()
  if (!name) {
    if (!all.length)
      throw Error('This project has no testbench. Add one, such as fabric/blinker_tb.v.')
    return all
  }
  const short = (path: string) => stem(path).replace(/_tb$/, '')
  const found = all.filter((file) =>
    name.includes('/') ? file === name || tests(file, name) : short(file) === short(name),
  )
  if (found.length > 1) throw Error(`${name} could be ${found.join(' or ')}. Give its path.`)
  if (!found.length)
    throw Error(`No testbench ${name}. Their names end in _tb.v, _tb.sv, _tb.vhd or _tb.py.`)
  return found
}

/** The circuit that a Python testbench is named after. */
export function tested(files: Files, bench: string) {
  const name = stem(bench).replace(/_tb$/, '')
  const circuits = Object.keys(files).filter((path) => isUnit(path) && !isBench(path))
  const path =
    circuits.find((path) => stem(path) === name) ??
    circuits.find((path) => main(path, files[path])?.name === name)
  const module = path ? main(path, files[path]) : undefined
  return path && module ? { path, module } : undefined
}

export function gather(files: Files, bench: string): Bench {
  if (isPython(bench)) {
    const found = tested(files, bench)
    if (!found) {
      const circuit = `fabric/${stem(bench).replace(/_tb$/, '')}.sv`
      throw Error(`${bench} tests the circuit that has its name. Add ${circuit}.`)
    }
    const { path, module } = found
    return { files, sources: dependencies(files, path), top: module.name, python: bench }
  }
  const top = main(bench, files[bench])?.name
  if (!top) throw Error('Add a module to ' + bench + '.')
  return { files, sources: dependencies(files, bench), top }
}

function inspect(path: string, source: string) {
  const module = main(path, source)
  if (!module) throw Error(`Add ${isVhdl(path) ? 'an entity' : 'a module'} to ${path}.`)
  const { name, items } = module
  const ports = items.filter((i) => /put$|^inout$/.test(i.kind))
  const clk = ports.find((p) => p.kind === 'input' && /^(clk|clock)$/i.test(p.name))
  const has = (port: string) =>
    ports.some((p) => p.name === port || (isVhdl(path) && p.name.toLowerCase() === port))
  const bus = clk && ['bus_we', 'bus_addr', 'bus_wdata', 'bus_rdata'].every(has)
  return { name, items, ports, clk, bus }
}

/** A Python testbench that drives the inputs of the module in `path`. */
export function pythonTestbench(path: string, source: string, clock = 20) {
  const { ports, clk, bus } = inspect(path, source)
  const words =
    /^(_.*|and|as|assert|async|await|break|class|continue|def|del|elif|except|finally|from|global|import|in|is|lambda|nonlocal|not|or|pass|raise|return|try|while|with|yield)$/
  const signal = ({ name }: Item) => (words.test(name) ? `dut["${name}"]` : 'dut.' + name)
  const inputs = ports.filter((p) => p.kind === 'input' && p !== clk)
  const triggers = clk ? ['ClockCycles', 'FallingEdge', ...(bus ? ['ReadOnly'] : [])] : ['Timer']
  const lines = [
    'import cocotb',
    ...(clk ? ['from cocotb.clock import Clock'] : []),
    'from cocotb.triggers import ' + triggers.join(', '),
    '',
    '',
  ]
  if (clk) {
    lines.push('async def start(dut):')
    lines.push(...inputs.map((p) => `    ${signal(p)}.value = 0`))
    lines.push(
      `    # ${clock} MHz`,
      `    Clock(${signal(clk)}, ${1000 / clock}, unit="ns").start()`,
      `    await FallingEdge(${signal(clk)})`,
      '',
      '',
    )
  }
  if (clk && bus)
    lines.push(
      'async def write(dut, index, value):',
      '    """What the processor does to write a register."""',
      '    dut.bus_addr.value = index',
      '    dut.bus_wdata.value = value',
      '    dut.bus_we.value = 1',
      `    await FallingEdge(${signal(clk)})`,
      '    dut.bus_we.value = 0',
      '',
      '',
      'async def read(dut, index):',
      '    """What the processor does to read a register."""',
      '    dut.bus_addr.value = index',
      '    await ReadOnly()',
      '    value = dut.bus_rdata.value',
      `    await FallingEdge(${signal(clk)})`,
      '    return value',
      '',
      '',
    )
  lines.push('@cocotb.test()', 'async def works(dut):')
  if (clk) lines.push('    await start(dut)')
  else lines.push(...inputs.map((p) => `    ${signal(p)}.value = 0`))
  const output = ports.find((p) => p.kind === 'output')
  lines.push('    # Change the inputs here and check the outputs.')
  lines.push(clk ? `    await ClockCycles(${signal(clk)}, 20)` : '    await Timer(100, unit="ns")')
  if (output) lines.push(`    dut._log.info("${output.name} is %s", ${signal(output)}.value)`)
  lines.push('')
  return lines.join('\n')
}

/** The value that an input of a type in VHDL starts with. */
function zero(type = '') {
  const [name] = type.toLowerCase().split(/\W/)
  if (/^(std_u?logic|bit)$/.test(name)) return "'0'"
  if (/^(std_u?logic_vector|bit_vector|unsigned|signed)$/.test(name)) return "(others => '0')"
  if (/^(integer|natural)$/.test(name)) return '0'
  if (name === 'boolean') return 'false'
}

function vhdlTestbench(path: string, source: string, clock: number) {
  const { name, items, ports, clk, bus } = inspect(path, source)
  const bench = stem(benchFor(path))
  const generics = items.filter((i) => i.kind === 'parameter')
  const map = (word: string, list: Item[]) =>
    list.length
      ? [`    ${word} map (`, list.map((i) => `      ${i.name} => ${i.name}`).join(',\n'), '    )']
      : []
  const libraries = 'library ieee;\nuse ieee.std_logic_1164.all;\nuse ieee.numeric_std.all;'
  const lines = [context(source) ?? libraries, '', `entity ${bench} is`, 'end entity;', '']
  lines.push(`architecture test of ${bench} is`)
  for (const p of generics) lines.push(`  constant ${p.name} : ${p.type} := ${p.value ?? 1};`)
  for (const p of ports) {
    const start = p.kind === 'input' ? zero(p.type) : undefined
    lines.push(`  signal ${p.name} : ${p.type}${start ? ' := ' + start : ''};`)
  }
  lines.push('begin', `  dut : entity work.${name}`, ...map('generic', generics))
  lines.push(...map('port', ports))
  lines.push(lines.pop() + ';', '')
  if (clk) {
    lines.push(`  -- ${clock} MHz`)
    lines.push(`  ${clk.name} <= not ${clk.name} after ${500 / clock} ns;`, '')
  }
  lines.push('  process')
  const typeOf = (port: string) => ports.find((p) => p.name.toLowerCase() === port)?.type ?? ''
  const bits = /^(std_u?logic_vector|unsigned)\b/i
  if (clk && bus && ['bus_addr', 'bus_wdata', 'bus_rdata'].every((p) => bits.test(typeOf(p)))) {
    const from = (value: string, port: string) => {
      const [, type] = typeOf(port).match(bits)!
      const number = `to_unsigned(${value}, ${port}'length)`
      return /^unsigned$/i.test(type) ? number : `${type}(${number})`
    }
    lines.push(
      '    -- What the processor does to write and check a register.',
      '    procedure write(index, value : natural) is',
      '    begin',
      `      wait until falling_edge(${clk.name});`,
      `      bus_addr <= ${from('index', 'bus_addr')};`,
      `      bus_wdata <= ${from('value', 'bus_wdata')};`,
      "      bus_we <= '1';",
      `      wait until falling_edge(${clk.name});`,
      "      bus_we <= '0';",
      '    end procedure;',
      '    procedure check(index, value : natural) is',
      '    begin',
      `      bus_addr <= ${from('index', 'bus_addr')};`,
      '      wait for 1 ns;',
      '      assert unsigned(bus_rdata) = value',
      `        report "register " & integer'image(index) & " is " & to_hstring(bus_rdata) &`,
      `          " in hex, expected " & integer'image(value)`,
      '        severity error;',
      '    end procedure;',
    )
  }
  lines.push('  begin', '    -- Change the inputs here and check the outputs.')
  if (clk)
    lines.push(
      '    for i in 1 to 20 loop',
      `      wait until rising_edge(${clk.name});`,
      '    end loop;',
    )
  else lines.push('    wait for 100 ns;')
  lines.push('    report "Done";', '    std.env.finish;', '  end process;')
  lines.push('end architecture;', '')
  return lines.join('\n')
}

/** A testbench that drives the inputs of the module in `path`. */
export function testbench(path: string, source: string, clock = 20) {
  if (isVhdl(path)) return vhdlTestbench(path, source, clock)
  const { name, items, ports, clk, bus } = inspect(path, source)
  const parameters = items.filter((i) => i.kind === 'parameter')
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
  if (clk && bus) {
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
