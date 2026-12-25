import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { gunzipSync } from 'node:zlib'
import { read, unpack } from '../src/fabric/wasi.ts'
import { checkFiles } from '../src/verilog/check.ts'
import { parse } from '../src/verilog/parse.ts'
import { definition, suggestions } from '../src/verilog/language.ts'
import { addCircuit } from '../src/circuits.ts'
import { testbench } from '../src/simulation/testbench.ts'

const part = `// module fake;
module part #(parameter WIDTH = 4, parameter [3:0] START = $clog2(8)) (
  input wire clk, rst,
  output reg [WIDTH-1:0] q = 0
);
endmodule
`
const top = `\`define LIMIT 9
module top (clk, led);
  input clk;
  output led;
  logic [3:0] value, unused = 4'd1;
  typedef enum logic [1:0] {IDLE, RUN = 2} state_t;
  state_t state;
  always @(posedge clk) begin
    if (value == \`LIMIT) begin state <= RUN; end
  end
  function automatic [3:0] next(input [3:0] from);
    next = from + 1;
  endfunction
  genvar i;
  generate
    for (i = 0; i < 2; i = i + 1) begin : lanes
      part #(.WIDTH(4)) lane (.clk(clk), .rst(1'b0), .q());
    end
  endgenerate
  part counter (.clk(clk), .q(value));
  assign led = value[3];
endmodule
module top_tb;
  reg clk = 0;
  top dut (.clk(clk), .led());
  initial $display("%d", dut.counter.q);
endmodule
`
const files = { 'fabric/part.v': part, 'fabric/top.sv': top }

test('the outline lists what each module declares', () => {
  const [module] = parse(part).modules
  assert.equal(module.name, 'part')
  assert.deepEqual(
    module.items.map((i) => [i.kind, i.name, i.range, i.value]),
    [
      ['parameter', 'WIDTH', undefined, '4'],
      ['parameter', 'START', '[3:0]', '$clog2(8)'],
      ['input', 'clk', undefined, undefined],
      ['input', 'rst', undefined, undefined],
      ['output', 'q', '[WIDTH-1:0]', '0'],
    ],
  )
  const { modules } = parse(top)
  assert.deepEqual(
    modules.map((m) => [m.name, m.line, m.column]),
    [
      ['top', 2, 8],
      ['top_tb', 23, 8],
    ],
  )
  assert.deepEqual(
    modules[0].items.map((i) => [i.kind, i.name, i.of].filter(Boolean).join(' ')),
    [
      'input clk',
      'output led',
      'signal value',
      'signal unused',
      'constant IDLE',
      'constant RUN',
      'type state_t',
      'signal state',
      'function next',
      'signal i',
      'instance lane part',
      'instance counter part',
    ],
  )
})

test('unfinished code still has an outline', () => {
  for (let i = 0; i < top.length; i++) parse(top.slice(0, i))
  const { modules } = parse('module a (input x\nendmodule\nmodule b; wire y; part p (')
  assert.deepEqual(
    modules.map((m) => [m.name, ...m.items.map((i) => i.name)]),
    [
      ['a', 'x'],
      ['b', 'y', 'p'],
    ],
  )
})

function at(path, text, offset = 0) {
  const found = definition(files, path, files[path].indexOf(text) + offset)
  return found && [found.path, found.line, found.column].join(':')
}
test('definitions follow ports, instances, macros and types', () => {
  const top = 'fabric/top.sv'
  assert.equal(at(top, 'part counter'), 'fabric/part.v:2:8')
  assert.equal(at(top, '.q(value)', 1), 'fabric/part.v:4:26')
  assert.equal(at(top, '.q(value)', 3), 'fabric/top.sv:5:15')
  assert.equal(at(top, '.WIDTH', 1), 'fabric/part.v:2:25')
  assert.equal(at(top, '`LIMIT', 1), 'fabric/top.sv:1:9')
  assert.equal(at(top, 'RUN;'), 'fabric/top.sv:6:35')
  assert.equal(at(top, 'dut.counter', 5), 'fabric/top.sv:20:8')
  assert.equal(at(top, 'counter.q', 8), 'fabric/part.v:4:26')
  // Each module has a clk of its own.
  assert.equal(at(top, '.clk(clk), .led', 5), 'fabric/top.sv:24:7')
  assert.equal(at(top, 'posedge clk', 8), 'fabric/top.sv:3:9')
  assert.equal(at(top, "4'd1"), undefined)
})

test('completion offers unconnected ports and whole instances', () => {
  const complete = (code) => {
    const path = 'fabric/new.v'
    const cursor = code.indexOf('|')
    return suggestions({ ...files, [path]: code.replace('|', '') }, path, cursor)
  }
  assert.deepEqual(
    complete('module a; part p (.clk(x), .|); endmodule').map((s) => s.snippet),
    ['WIDTH(${1:WIDTH})', 'START(${1:START})', 'rst(${1:rst})', 'q(${1:q})'],
  )
  assert.deepEqual(
    complete('module a; part p (); initial x = p.|; endmodule').map((s) => s.name),
    ['WIDTH', 'START', 'clk', 'rst', 'q'],
  )
  const names = complete('module a; wire mine; pa| endmodule')
  assert.equal(names[0].name, 'mine')
  assert.match(names.find((s) => s.name === 'part').snippet, /^part #\(\n {2}\.WIDTH/)
  assert.ok(names.some((s) => s.name === 'always'))
  assert.deepEqual(
    complete('module a; assign x = `L| endmodule').map((s) => s.name),
    ['LIMIT'],
  )
})

const pack = unpack(gunzipSync(await readFile('../toolchains/icarus/icarus.pack')))
const tools = Object.fromEntries(
  ['ivlpp', 'ivl', 'vvp'].map((name) => [name, new WebAssembly.Module(read(pack, name + '.wasm'))]),
)
const library = await readFile('../crates/weird-agrv2k/data/synth/prims.v', 'utf8')
const problems = (files, last = new Map()) =>
  checkFiles(tools, files, last, library).map(
    (d) => `${d.path}:${d.line}:${d.column}: ${d.severity ?? 'error'}: ${d.message}`,
  )
test('errors appear at their names without a build', async () => {
  const floating = 'fabric/top.sv:20:3: warning: Input rst of part is not connected'
  assert.deepEqual(problems(files), [floating])
  assert.deepEqual(
    problems({
      'fabric/part.v': part.replace('endmodule', '  assign rst = missing;\nendmodule'),
      'fabric/top.sv': top.replace('.q(value)', '.nope(value)'),
      'src/bare.v': 'module bare(output q);\n  LUT #(.K(4)) l (.Q(q));\n  other o ();\nendmodule',
    }),
    [
      "fabric/part.v:6:16: error: Unable to bind wire/reg/memory `missing' in `part'",
      "fabric/top.sv:20:29: error: port `nope' is not a port of counter.",
      'src/bare.v:3:3: error: Unknown module type: other',
    ],
  )
  // Yosys reads .v files as Verilog-2005 too.
  assert.deepEqual(
    problems({
      'src/a.v': 'module a(input clk);\n  reg bit;\n  logic x;\nendmodule',
      'src/b.v': 'module b(input clk);\n  reg x\nendmodule',
      'src/c.sv': 'package p;\n  typedef logic [3:0] word;\nendpackage',
      'src/d.sv': 'module d(input clk, output p::word q);\n  assign q = 1;\nendmodule',
    }),
    [
      'src/a.v:3:3: error: syntax error. SystemVerilog needs a .sv file',
      'src/b.v:3:1: error: syntax error',
    ],
  )
})

test('only the files that changed are checked again', () => {
  const last = new Map()
  problems(files, last)
  const before = new Map(last)
  problems({ ...files, 'fabric/new.v': 'module x; endmodule' }, last)
  assert.equal(last.get('fabric/top.sv'), before.get('fabric/top.sv'))
  problems({ ...files, 'fabric/part.v': part + '\n' }, last)
  assert.notEqual(last.get('fabric/top.sv'), before.get('fabric/top.sv'))
  assert.ok(!last.has('fabric/new.v'))
})

test('headers are followed, checked and open at their name', () => {
  const files = {
    'fabric/a.v': '`include "sizes.vh"\nmodule a (output [`WIDTH-1:0] out);\nendmodule\n',
    'fabric/sizes.vh': '`define WIDTH 4\n',
  }
  const at = (text) => definition(files, 'fabric/a.v', files['fabric/a.v'].indexOf(text) + 2)
  assert.equal(at('sizes').path, 'fabric/sizes.vh')
  assert.equal(at('`WIDTH').path, 'fabric/sizes.vh')
  const last = new Map()
  assert.deepEqual(checkFiles(tools, files, last), [])
  const [problem] = checkFiles(tools, { ...files, 'fabric/sizes.vh': '`define WIDTH )\n' }, last)
  assert.equal(problem.path, 'fabric/a.v')
})

test('new files have the style of the formatter', async () => {
  const cli = new WebAssembly.Instance(new WebAssembly.Module(await readFile('weirdo-core.wasm')))
    .exports
  const format = (text) => {
    const bytes = Buffer.from(JSON.stringify({ format: text }))
    const at = cli.input(bytes.length)
    new Uint8Array(cli.memory.buffer, at, bytes.length).set(bytes)
    const size = cli.execute()
    return JSON.parse(Buffer.from(cli.memory.buffer, cli.output(), size).toString()).text
  }
  for (const path of ['fabric/a.v', 'fabric/a.vh', 'fabric/a_pkg.sv', 'fabric/parts/a.sv']) {
    const text = addCircuit({ 'weird.toml': '' }, 'main', path)[path]
    assert.equal(format(text), text, path)
  }
  const part =
    'module part(input clk, input [7:0] data, input rst_n, output [3:0] out);\nendmodule\n'
  const bench = testbench('fabric/part.sv', part)
  assert.equal(format(bench), bench)
})
