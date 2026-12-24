import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { gunzipSync } from 'node:zlib'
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
