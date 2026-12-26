import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { gunzipSync } from 'node:zlib'
import { changed } from '../src/coverage/changed.ts'
import { read, unpack } from '../src/fabric/wasi.ts'
import { simulate } from '../src/simulation/icarus.ts'
import { chooseBench, gather, testbench } from '../src/simulation/testbench.ts'
import { bits, changeAt, format, formatTime, parse } from '../src/simulation/vcd.ts'

const pack = unpack(gunzipSync(await readFile('../toolchains/icarus/icarus.pack')))
const tools = Object.fromEntries(
  ['ivlpp', 'ivl', 'vvp'].map((name) => [name, new WebAssembly.Module(read(pack, name + '.wasm'))]),
)
function run(files, bench) {
  const output = []
  const result = simulate(tools, gather(files, bench), (line) => output.push(line))
  return { ...result, output: output.join('\n') }
}
const counter = `module counter #(parameter WIDTH = 4) (input wire clk, input enable, output reg [WIDTH-1:0] q);
  initial q = 0;
  always @(posedge clk) if (enable) q <= q + 1'b1;
endmodule
`

test('a new testbench runs unchanged for each way to declare ports', () => {
  const old = `module old (a, b, y);
  parameter N = 2;
  input [N:0] a, b; // two inputs
  output y;
  assign y = a == b;
endmodule
`
  const modules = { counter, old, 'no-ports': 'module empty; endmodule\n' }
  for (const [name, source] of Object.entries(modules)) {
    const path = 'fabric/' + name.replace('-', '_') + '.v'
    const bench = path.replace('.v', '_tb.v')
    const files = { [path]: source, [bench]: testbench(path, source) }
    const { stopped, output } = run(files, bench)
    assert.equal(stopped, undefined, output)
    assert.match(output, /^Done$/m)
    assert.doesNotMatch(output, /error|warning/)
  }
})

test('a testbench brings in only the files whose modules it uses', () => {
  const files = {
    'fabric/top_tb.v': 'module top_tb; top dut (); endmodule // other',
    'fabric/top.v': 'module top; part a (); endmodule',
    'src/part.v': 'module part; endmodule',
    'fabric/other.v': 'module other; syntax error',
  }
  assert.deepEqual(gather(files, 'fabric/top_tb.v').sources, [
    'fabric/top_tb.v',
    'fabric/top.v',
    'src/part.v',
  ])
  assert.equal(run(files, 'fabric/top_tb.v').stopped, undefined)
  const names = [...Object.keys(files), 'fabric/part_tb.v']
  assert.equal(chooseBench(names, 'fabric/top.v'), 'fabric/top_tb.v')
  assert.equal(chooseBench(names, 'fabric/other.v'), undefined)
  assert.equal(chooseBench(names, 'src/main.rs'), undefined)
  assert.equal(chooseBench(names, 'src/main.rs', 'fabric/part_tb.v'), 'fabric/part_tb.v')
})

test('errors name the project line, and a failed check fails the run', () => {
  const bench = (check) => ({
    'fabric/a_tb.v': `module a_tb;\n  initial begin\n    ${check}\n    $finish;\n  end\nendmodule\n`,
  })
  const at = (check) => run(bench(check), 'fabric/a_tb.v')
  assert.match(at('$display("x" "y");').output, /^fabric\/a_tb\.v:3: error: /m)
  assert.equal(at('missing = 1;').stopped, 'compile')
  assert.match(at('$error("bad %0d", 3);').output, /^fabric\/a_tb\.v:3: error: bad 3$/m)
  assert.match(at('$warning("odd");').output, /^fabric\/a_tb\.v:3: warning: odd$/m)
  assert.equal(at('$fatal(1, "no");').stopped, 'failed')
})

test('waves keep times, unknown bits and shared signals', () => {
  const bench = `\`timescale 1ns / 1ps
module counter_tb;
  reg clk = 0, enable;
  wire [3:0] q;
  real level = 1.5;
  counter dut (clk, enable, q);
  always #0.5 clk = !clk;
  initial begin
    #2 enable = 1;
    #10 level = -2.25;
    $finish;
  end
endmodule
`
  const files = { 'fabric/counter.v': counter, 'fabric/counter_tb.v': bench }
  const { waves: dump } = run(files, 'fabric/counter_tb.v')
  for (const bytes of [dump, dump.slice(0, -3)]) {
    const waves = parse(bytes)
    assert.equal(formatTime(waves.end, waves.unit), '12 ns')
    const [top] = waves.scopes
    assert.equal(top.name, 'counter_tb')
    const signal = (scope, name) => scope.signals.find((s) => s.path.endsWith('.' + name))
    const value = (s, time) => bits(waves, s, changeAt(s, time))
    const inside = signal(top.scopes[0], 'q')
    assert.equal(signal(top.scopes[0], 'clk').times, signal(top, 'clk').times)
    assert.equal(value(inside, 0), '0000')
    assert.equal(value(inside, 5000), '0011')
    assert.equal(value(signal(top, 'enable'), 1999), 'x')
    assert.equal(value(signal(top, 'enable'), 2000), '1')
    assert.equal(value(signal(top, 'level'), 0), '1.5')
  }
})

test('values read in each number format', () => {
  assert.equal(format('00101x1zzzz', 'reg', 'Hex'), '1xz')
  assert.equal(format('zzzz', 'wire', 'Unsigned'), 'z')
  assert.equal(format('1111', 'reg', 'Signed'), '-1')
  assert.equal(format('1111', 'reg', 'Unsigned'), '15')
  assert.equal(format('0100000101000010', 'reg', 'ASCII'), 'AB')
  assert.equal(format('1', 'reg', 'Hex'), '1')
  assert.equal(format('000000010000', 'reg', 'Hex'), '10')
  assert.equal(format('00000000', 'reg', 'Hex'), '0')
  assert.equal(format('xxxxxxxx', 'reg', 'Hex'), 'x')
  assert.equal(formatTime(2500000, 1e3), '2.5 µs')
  assert.equal(formatTime(0, 1e6), '0 ns')
})

test('marks tell what ran, and never change what a testbench prints', () => {
  const mark = (id) => `$display("\\001${id}");`
  const files = {
    'fabric/counter.v': counter,
    'fabric/counter_tb.v': `module counter_tb;
  reg clk = 0;
  wire [3:0] q;
  counter dut (clk, 1'b1, q);
  always #5 clk = !clk;
  initial begin
    #1 $write("a");
    #40 $display("b");
    $finish;
  end
endmodule
`,
  }
  const lines = counter.split('\n')
  const marked = {
    'fabric/counter.v': [
      ...lines.slice(0, 2),
      `reg weirdo_cover_0 [0:1]; initial begin wait (weirdo_cover_0[0]); ${mark('ran')} end ` +
        "always @(posedge clk) begin weirdo_cover_0[0] = 1; if (enable) q <= q + 1'b1; end",
      `initial ${mark('here')} endmodule`,
    ].join('\n'),
  }
  const bench = gather(files, 'fabric/counter_tb.v')
  const output = []
  const result = simulate(tools, { ...bench, marked }, (line) => output.push(line))
  assert.deepEqual(result.marks.sort(), ['here', 'ran'])
  const plain = run(files, 'fabric/counter_tb.v')
  assert.equal(output.join('\n'), plain.output)
  assert.match(plain.output, /^ab$/m)
  assert.equal(plain.marks, undefined)
  const waves = parse(result.waves)
  assert.deepEqual(waves.scopes[0], parse(plain.waves).scopes[0])
  const bits = Object.fromEntries(changed(waves).map(({ path, bits }) => [path, bits]))
  assert.equal(bits['counter_tb.dut.q'], '0bbb')
  assert.equal(bits['counter_tb.dut.enable'], '1')

  // Marks that don't compile are left out without a word.
  const broken = []
  const again = simulate(
    tools,
    { ...bench, marked: { 'fabric/counter.v': 'module counter(' } },
    (line) => broken.push(line),
  )
  assert.deepEqual([again.stopped, again.marks], [undefined, undefined])
  assert.equal(broken.join('\n'), plain.output)
})

test('waves from other programs are read', () => {
  const name = 'a_signal_with_a_long_code'
  const waves = parse(
    new TextEncoder().encode(`$date today $end
$version Another program $end
$comment nothing here $end
$timescale 10us
$end
$var wire 1 ! loose $end
$scope module top $end
$var wire 8 # bus[7:0] $end
$var wire 1 $ data [1] $end
$var wire 1 % data [0] $end
$var string 1 & text $end
$var real 64 ' level $end
$var wire 1 ${name} slow $end
$var wire 1 ${name}2 fast $end
$var wire 1 ! loose $end
$var wire 1 ! loose $end
$var std_logic_vector 4 ( vhdl $end
$scope function inner $end
$var wire 1 ! seen $end
$upscope $end
$upscope $end
$scope module top $end
$var wire 1 \\escaped[3:0] odd $end
$upscope $end
$enddefinitions $end
#0
$dumpvars
b101 #
0$
x%
sHello &
r1.5E-3 '
1${name}
0${name}2
bUL-H (
$end
#20
$dumpoff
b1 !
$dumpon
#15
0${name}
#30`),
  )
  assert.equal(waves.unit, 1e10)
  assert.equal(waves.end, 30)
  assert.deepEqual(
    waves.scopes.map(({ name }) => name),
    ['signals', 'top'],
  )
  const [top] = waves.scopes.slice(-1)
  assert.deepEqual(
    top.signals.map(({ path }) => path),
    [
      ...['top.bus', 'top.data', 'top.data[0]', 'top.text', 'top.level', 'top.slow', 'top.fast'],
      ...['top.loose', 'top.vhdl', 'top.odd'],
    ],
  )
  const at = (path, time) => {
    const own = top.signals.find((signal) => signal.path === 'top.' + path)
    return bits(waves, own, changeAt(own, time))
  }
  assert.equal(at('bus', 0), '00000101')
  assert.equal(at('data[0]', 0), 'x')
  assert.equal(at('text', 0), 'Hello')
  assert.equal(at('level', 0), '1.5E-3')
  assert.equal(at('vhdl', 0), 'x0x1')
  assert.equal(at('loose', 19), 'x')
  assert.equal(at('loose', 20), '1')
  assert.equal(at('slow', 19), '1')
  assert.equal(at('slow', 20), '0')
  assert.equal(at('fast', 30), '0')
  assert.equal(top.scopes[0].signals[0].times.length, 1)
  assert.deepEqual(parse(new TextEncoder().encode('not waves')).scopes, [])
})
