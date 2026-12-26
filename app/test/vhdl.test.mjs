import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { gunzipSync } from 'node:zlib'
import { read, unpack } from '../src/fabric/wasi.ts'
import { addCircuit } from '../src/circuits.ts'
import { listedNames } from '../src/circuit/machines.ts'
import { instances } from '../src/moment/scopes.ts'
import { simulate } from '../src/simulation/icarus.ts'
import { matchBenches, testbench } from '../src/simulation/testbench.ts'
import { bits, parse as waves } from '../src/simulation/vcd.ts'
import { block, synchronize } from '../src/verilog/blocks.ts'
import { checkFiles } from '../src/verilog/check.ts'
import { definition, described, suggestions } from '../src/verilog/language.ts'
import { parseVhdl } from '../src/verilog/vhdl.ts'

const cli = new WebAssembly.Instance(new WebAssembly.Module(readFileSync('weirdo-core.wasm')))
  .exports
function call(input) {
  const bytes = Buffer.from(JSON.stringify(input))
  const ptr = cli.input(bytes.length)
  new Uint8Array(cli.memory.buffer, ptr, bytes.length).set(bytes)
  const size = cli.execute()
  const result = JSON.parse(Buffer.from(cli.memory.buffer, cli.output(), size).toString())
  if (result.error) throw Error(result.error)
  return result
}
const pack = unpack(gunzipSync(readFileSync('../toolchains/icarus/icarus.pack')))
const tools = Object.fromEntries(
  ['ivlpp', 'ivl', 'vvp'].map((name) => [name, new WebAssembly.Module(read(pack, name + '.wasm'))]),
)
/** What `src/simulation/run.ts` does. */
function run(files, bench) {
  const lines = []
  const { files: code, sources, top, log } = call({ vhdl: { bench }, files })
  lines.push(...log)
  if (!sources.length) return { lines }
  const result = simulate(tools, { files: { ...files, ...code }, sources, top }, (line) =>
    lines.push(line),
  )
  return { lines, ...result }
}

const types = `library ieee;
use ieee.numeric_std.all;
package types is
  type mode_t is (off, slow, fast);
  constant LIMIT : natural := 9;
  function next_of(value : unsigned) return unsigned;
end package;
package body types is
  function next_of(value : unsigned) return unsigned is
    variable hidden : natural;
  begin
    if value = LIMIT then
      return value;
    end if;
    return value + 1;
  end function;
end package body;
`
const part = `library ieee;
use ieee.std_logic_1164.all;
use ieee.numeric_std.all;
use work.types.all;

-- entity fake is
entity part is
  generic (WIDTH : positive := 4);
  port (
    Clk, rst : in  std_logic;
    mode     : in  mode_t := off;
    q        : out unsigned(WIDTH - 1 downto 0) := (others => '0')
  );
end entity part;

architecture rtl of part is
  signal state : mode_t := off;
begin
  count : process (clk)
    variable steps : natural range 0 to 15 := 0;
  begin
    if rising_edge(CLK) then
      if RST = '1' then
        Q <= (others => '0');
      elsif state /= off then
        q <= next_of(q);
        steps := steps + 1;
      end if;
      state <= mode;
    end if;
  end process;
end architecture;
`
const top = `library ieee;
use ieee.std_logic_1164.all;
use ieee.numeric_std.all;

entity top is
  port (clk : in std_logic; led : out std_logic);
end;

architecture rtl of top is
  component other
    port (a : in std_logic);
  end component;
  signal value : unsigned(3 downto 0);
begin
  part_1 : entity work.part
    generic map (WIDTH => 4)
    port map (clk => clk, rst => '0', mode => work.types.fast, q => value);
  led <= value(3);
end;
`
const files = {
  'fabric/types.vhd': types,
  'fabric/part.vhd': part,
  'fabric/top.vhd': top,
}

test('the outline lists what each entity and package declares', () => {
  const outline = (text) =>
    parseVhdl(text).modules.map(({ kind, name, items }) => [
      kind,
      name,
      items.map((i) => [i.kind, i.name, i.range ?? i.of ?? i.value]),
    ])
  assert.deepEqual(outline(part), [
    [
      'module',
      'part',
      [
        ['parameter', 'WIDTH', '4'],
        ['input', 'Clk', undefined],
        ['input', 'rst', undefined],
        ['input', 'mode', 'off'],
        ['output', 'q', '(WIDTH - 1 downto 0)'],
        ['signal', 'state', 'off'],
        ['signal', 'steps', '0'],
      ],
    ],
  ])
  assert.deepEqual(outline(top)[0][2], [
    ['input', 'clk', undefined],
    ['output', 'led', undefined],
    ['signal', 'value', '(3 downto 0)'],
    ['instance', 'part_1', 'part'],
  ])
  assert.deepEqual(outline(types), [
    [
      'package',
      'types',
      [
        ['type', 'mode_t', undefined],
        ['constant', 'off', undefined],
        ['constant', 'slow', undefined],
        ['constant', 'fast', undefined],
        ['constant', 'LIMIT', '9'],
        ['function', 'next_of', undefined],
      ],
    ],
  ])
  const [module] = parseVhdl(part).modules
  assert.equal(module.items[1].signature, 'Clk : in std_logic')
  assert.equal(module.items[4].signature, "q : out unsigned(WIDTH - 1 downto 0) := (others => '0')")
  assert.equal(module.items[6].signature, 'variable steps : natural range 0 to 15 := 0')
  for (const item of module.items)
    assert.equal(
      part.split('\n')[item.line - 1].slice(item.column - 1, item.column - 1 + item.name.length),
      item.name,
    )
})

test('unfinished VHDL still has an outline', () => {
  for (const text of [part, top, types])
    for (let end = 0; end <= text.length; end++) parseVhdl(text.slice(0, end))
  const cut = part.slice(0, part.indexOf('    variable'))
  assert.equal(parseVhdl(cut).modules[0].items.at(-1).name, 'state')
})

test('definitions follow ports, entities, packages and any capitals', () => {
  const at = (path, text, offset = 0) => {
    const found = definition(files, path, files[path].indexOf(text) + offset)
    return found && [found.path, found.line, found.name]
  }
  assert.deepEqual(at('fabric/part.vhd', "RST = '1'"), ['fabric/part.vhd', 10, 'rst'])
  assert.deepEqual(at('fabric/part.vhd', 'next_of(q)'), ['fabric/types.vhd', 6, 'next_of'])
  assert.deepEqual(at('fabric/part.vhd', 'mode_t'), ['fabric/types.vhd', 4, 'mode_t'])
  assert.deepEqual(at('fabric/top.vhd', 'work.part', 5), ['fabric/part.vhd', 7, 'part'])
  assert.deepEqual(at('fabric/top.vhd', 'rst => '), ['fabric/part.vhd', 10, 'rst'])
  // The signal, not the port with the same name.
  assert.deepEqual(at('fabric/top.vhd', 'clk, rst', 0), ['fabric/top.vhd', 6, 'clk'])
  assert.deepEqual(at('fabric/top.vhd', 'WIDTH =>'), ['fabric/part.vhd', 8, 'WIDTH'])
  assert.equal(at('fabric/part.vhd', 'rising_edge'), undefined)
  const edge = part.indexOf('rising_edge')
  assert.match(described(files, 'fabric/part.vhd', edge), /^function rising_edge/)
  // Verilog that uses it finds it too.
  const mixed = {
    ...files,
    'fabric/v.v': 'module v (input clk);\n  part p (.rst(clk));\nendmodule\n',
  }
  const place = definition(mixed, 'fabric/v.v', mixed['fabric/v.v'].indexOf('part'))
  assert.equal(place.path, 'fabric/part.vhd')
  assert.match(place.signature, /^entity part is\n  generic \(\n    WIDTH : positive := 4\n  \);/)
})

test('completion offers unconnected ports, whole instances and what the libraries have', () => {
  const at = (path, text, before, after = '') => {
    const cut = files[path].indexOf(text)
    const code = files[path].slice(0, cut) + before + after + files[path].slice(cut)
    return suggestions({ ...files, [path]: code }, path, cut + before.length, [
      block('sync', readFileSync('../crates/weirdo-core/src/blocks/sync.sv', 'utf8')),
    ])
  }
  const named = (list, name) => list.find((s) => s.name === name)
  const ports = at('fabric/top.vhd', "rst => '0', ", '')
  assert.deepEqual(
    ports.map((s) => s.name),
    ['rst'],
  )
  const more = at('fabric/top.vhd', "rst => '0', mode => work.types.fast, ", 're')
  assert.ok(named(more, 'rst'))
  const start = at('fabric/top.vhd', '  led <= value', '  ')
  assert.equal(
    named(start, 'part').snippet,
    `\${1:part_1} : entity work.part
  generic map (
    WIDTH => \${2:4}
  )
  port map (
    Clk => \${3:Clk},
    rst => \${4:rst},
    mode => \${5:mode},
    q => \${6:q}
  );`,
  )
  assert.ok(named(start, 'sync').block)
  assert.match(named(start, 'sync').snippet, /port map \(\n {4}\$\{3:clk\}/)
  assert.ok(named(start, 'process').snippet)
  const inside = at('fabric/part.vhd', 'state <= mode', 'x := ')
  for (const name of ['steps', 'LIMIT', 'fast', 'to_unsigned', 'elsif'])
    assert.ok(named(inside, name), name)
  assert.equal(named(inside, 'process').snippet, undefined)
})

test('a new circuit and its testbench run as they are', () => {
  const manifest = '[env.dev]\nboard = "diretta"\n'
  const made = addCircuit({ 'weird.toml': manifest }, 'dev', 'fabric/blinker.vhd')
  assert.match(made['weird.toml'], /module = "blinker"\noutputs = { q = "IO18" }/)
  const project = { ...made, 'fabric/blinker_tb.vhd': '' }
  const bench = 'fabric/blinker_tb.vhd'
  project[bench] = testbench('fabric/blinker.vhd', project['fabric/blinker.vhd'])
  assert.match(project[bench], /clk <= not clk after 25 ns;/)
  const { lines, stopped, waves: dump } = run(project, bench)
  assert.deepEqual(lines, ['Done'])
  assert.equal(stopped, undefined)
  assert.ok(dump.length)
  assert.deepEqual(call({ vhdl: {}, files: project }).problems, [])
  for (const path of ['fabric/a_pkg.vhd', 'fabric/parts/a.vhd'])
    assert.deepEqual(call({ vhdl: {}, files: addCircuit({}, 'dev', path) }).problems, [])
})

test('a testbench has the generics and types of what it tests', () => {
  const bench = 'fabric/part_tb.vhd'
  const code = testbench('fabric/part.vhd', part)
  assert.match(code, /^library ieee;[^]*use work\.types\.all;\n\nentity part_tb/)
  assert.match(code, /constant WIDTH : positive := 4;/)
  const { lines, waves: dump } = run({ ...files, [bench]: code }, bench)
  assert.deepEqual(lines, ['Done'])
  const recorded = waves(dump)
  const all = instances(recorded, files)
  assert.equal(all.get('part_tb.dut')?.module, undefined)
  const project = { ...files, [bench]: code }
  const found = instances(recorded, project)
  assert.equal(found.get('part_tb.dut').module, 'part')
  const names = listedNames(project, found)
  const state = found.get('part_tb.dut').signals.get('state')
  assert.equal(names.get(state.path).get(bits(recorded, state, 0)), 'off')
})

test('a testbench can write and check registers', () => {
  const code = `library ieee;
use ieee.std_logic_1164.all;
use ieee.numeric_std.all;
entity store is
  port (
    Clk, bus_we : in  std_logic;
    bus_addr    : in  unsigned(1 downto 0);
    bus_wdata   : in  std_logic_vector(31 downto 0);
    bus_rdata   : out std_logic_vector(31 downto 0)
  );
end entity;
architecture rtl of store is
  type table_t is array (0 to 3) of std_logic_vector(31 downto 0);
  signal table : table_t := (others => x"00000007");
begin
  table(to_integer(bus_addr)) <= bus_wdata when rising_edge(Clk) and bus_we = '1';
  bus_rdata <= table(to_integer(bus_addr));
end architecture;
`
  const path = 'fabric/store_tb.vhd'
  const bench = testbench('fabric/store.vhd', code).replace(
    /( +)-- Change the inputs[^]*?end loop;/,
    '$1write(2, 42);\n$1check(1, 7);\n$1check(2, 42);\n$1check(2, 43);',
  )
  const { lines } = run({ 'fabric/store.vhd': code, [path]: bench }, path)
  const line = bench.split('\n').findIndex((text) => text.includes('assert')) + 1
  assert.equal(lines[0], `${path}:${line}: error: register 2 is 0000002A in hex, expected 43`)
  assert.equal(lines.at(-1), 'Done')
})

test('a testbench of one kind is found for a circuit of the other', () => {
  const names = ['fabric/a.vhd', 'fabric/a_tb.sv', 'fabric/b.v', 'fabric/b_tb.vhd', 'fabric/b_tb.v']
  assert.deepEqual(matchBenches(names, 'fabric/a.vhd'), ['fabric/a_tb.sv'])
  assert.deepEqual(matchBenches(names, 'a'), ['fabric/a_tb.sv'])
  assert.throws(() => matchBenches(names, 'c'), /_tb\.vhd/)
})

test('mistakes have their places, also where Verilog uses the VHDL', () => {
  const broken = part.replace('q <= next_of(q);', 'q <= next_off(q);')
  const project = { ...files, 'fabric/part.vhd': broken }
  const { problems } = call({ vhdl: {}, files: project })
  assert.deepEqual(
    problems.map(({ path, line, column }) => [path, line, column]),
    [['fabric/part.vhd', 26, 14]],
  )
  const { lines } = run(project, 'fabric/top_tb.vhd'.replace('top_tb', 'top'))
  assert.match(lines[0], /^fabric\/part\.vhd:26: error: /)
  // `rst` isn't connected, and `led` doesn't exist.
  const verilog = 'module v (input clk);\n  part p (.Clk(clk), .led(clk));\nendmodule\n'
  const mixed = { ...files, 'fabric/v.v': verilog }
  const { files: code } = call({ vhdl: {}, files: mixed })
  const found = checkFiles(tools, code, new Map())
  assert.deepEqual(
    found.map((d) => [d.path, d.line]),
    [['fabric/v.v', 2]],
  )
})

test('a pin goes through a `sync` block', () => {
  const code = part.replace('rst : in', 'rst, go : in').replace("RST = '1'", "go = '1'")
  const changes = synchronize('fabric/part.vhd', code, 23, 'go')
  let out = code
  for (const { from, to, text } of [...changes].reverse())
    out = out.slice(0, from) + text + out.slice(to)
  assert.match(
    out,
    /  signal go_synced : std_logic;\nbegin\n  sync_go : entity work\.sync port map \(Clk, go, go_synced\);\n\n  count : process/,
  )
  assert.match(out, /if go_synced = '1' then/)
  const sync = readFileSync('../crates/weirdo-core/src/blocks/sync.sv', 'utf8')
  const project = { ...files, 'fabric/part.vhd': out, 'fabric/sync.sv': sync }
  const { problems } = call({ vhdl: {}, files: project })
  // `top` doesn't connect the new port.
  assert.deepEqual(
    problems.map((p) => p.path),
    ['fabric/top.vhd'],
  )
})
