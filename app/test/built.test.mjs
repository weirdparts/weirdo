// A testbench on what the browser's FPGA tools make of a circuit.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readdirSync, readFileSync } from 'node:fs'
import { gunzipSync } from 'node:zlib'
import { runYosys } from '@yowasp/yosys'
import { map } from '../src/fabric/engine.ts'
import { Folder, folder, read, unpack } from '../src/fabric/wasi.ts'
import { runScript } from '../src/fabric/yosys.ts'
import { simulate } from '../src/simulation/icarus.ts'
import { gather } from '../src/simulation/testbench.ts'
import { parse } from '../src/simulation/vcd.ts'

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
await runYosys(['-V'], {}, { stdout: null, stderr: null })
const from = '../crates/weird-agrv2k/data/'
const text = (path) => readFileSync(from + path, 'utf8')
const synth = readdirSync(from + 'synth').map((name) => [name, text('synth/' + name)])
const data = new Folder([
  ['synth', folder(Object.fromEntries(synth))],
  ['chipdb', folder({ 'bram9k_bel.csv': text('chipdb/bram9k_bel.csv') })],
])
const prims = text('synth/prims.v')
const pack = unpack(gunzipSync(readFileSync('../toolchains/icarus/icarus.pack')))
const tools = Object.fromEntries(
  ['ivlpp', 'ivl', 'vvp'].map((name) => [name, new WebAssembly.Module(read(pack, name + '.wasm'))]),
)

/** Check the built circuit with the testbench in `files`. */
function check(files, more = {}) {
  const bench = Object.keys(files).find((path) => /_tb\./.test(path))
  let { state, step } = call({ built: {}, target: 'diretta', files: { ...files, ...more } })
  let work = { 'prims.v': prims }
  let before
  while (!step.result) {
    const output = { files: {} }
    if (step.run) {
      try {
        work = runScript(runYosys, step.run.script, { ...work, ...step.run.files })
        for (const name of step.run.read) output.files[name] = Buffer.from(work[name]).toString()
      } catch (error) {
        output.error = error.message
      }
    } else if (step.synthesis) {
      const { source, settings } = step.synthesis
      const engine = { data, yosys: runYosys }
      output.files['mapped.json'] = map(engine, { 'part.il': source }, settings)
    } else {
      const lines = []
      const job = { ...gather({ ...files, ...step.simulate }, bench), compiled: true }
      const { waves, compiled } = simulate(tools, job, (line) => lines.push(line), prims)
      const vcd = waves && Buffer.from(waves).toString()
      output.files['simulation.txt'] = lines.join('\n')
      if (compiled) output.files['design.vvp'] = compiled
      if (vcd && before) Object.assign(output.files, { 'verilog.vcd': before, 'waves.vcd': vcd })
      before ??= vcd
    }
    ;({ state, step } = call({ built: { state, output } }))
  }
  return step.result
}

/** A testbench that changes the inputs `drive` between the edges of a 20 MHz clock. */
const bench = (name, ports, drive) => `\`timescale 1ns/1ns
module ${name}_tb;
  reg clk = 0;
  ${ports}
  always #25 clk = !clk;
  always @(negedge clk) begin ${drive} end
  initial #10000 $finish;
endmodule
`

test('a circuit does the same when it is built', () => {
  const adder = `module adder #(parameter WIDTH = 4) (
  input clk, input signed [WIDTH-1:0] a, input signed [3:0] b,
  output reg signed [WIDTH:0] sum = 0, output reg signed [WIDTH:0] less = 0
);
  always @(posedge clk) begin
    sum <= a + b;
    less <= a - b;
  end
endmodule
`
  const ports = `localparam W = 9;
  reg signed [W-1:0] a = 0;
  reg signed [3:0] b = 0;
  wire signed [W:0] sum, less;
  adder #(.WIDTH(W)) dut (clk, a, b, sum, less);`
  const result = check({
    'fabric/adder.v': adder,
    'fabric/adder_tb.v': bench('adder', ports, 'a = $random; b = $random;'),
  })
  assert.equal(result.text, 'The built circuit does the same for all 10 µs')
  assert.equal(result.outcome, 'same')
  assert.equal(result.waves, null)
  assert.match(result.netlists.adder, /module adder\(/)
})

test('memories keep their values and their first ones', () => {
  const memory = `module memory (
  input clk, input we, input [8:0] at, input [17:0] in,
  output reg [17:0] out = 0, output reg [7:0] first = 0
);
  reg [17:0] words [0:511];
  reg [7:0] table_ [0:1023];
  integer i;
  initial for (i = 0; i < 512; i = i + 1) words[i] = i * 3;
  initial $readmemh("fabric/table.hex", table_);
  always @(posedge clk) begin
    if (we) words[at] <= in;
    out <= words[at];
    first <= table_[{at, 1'b1}];
  end
endmodule
`
  const table = Array.from({ length: 1024 }, (_, i) => ((i * 7) & 255).toString(16)).join('\n')
  const ports = `reg we = 0;
  reg [8:0] at = 0;
  reg [17:0] in = 0;
  wire [17:0] out;
  wire [7:0] first;
  memory dut (clk, we, at, in, out, first);`
  const result = check({
    'fabric/memory.v': memory,
    'fabric/table.hex': table,
    'fabric/memory_tb.v': bench('memory', ports, 'we = $random; at = $random & 31; in = $random;'),
  })
  assert.equal(result.text, 'The built circuit does the same for all 10 µs')
  assert.match(result.netlists.memory, /WEIRDO_RAM/)
})

test('an incomplete sensitivity list shows where the built circuit differs', () => {
  const late = `module late (input go, input stop, output reg out);
  always @(go) out = go & !stop;
endmodule
`
  const tb = `\`timescale 1ns/1ns
module late_tb;
  reg go = 0, stop = 0;
  wire out;
  late dut (.go(go), .stop(stop), .out(out));
  initial begin
    #10 go = 1;
    #10 stop = 1;
    #10 $finish;
  end
endmodule
`
  const result = check({ 'fabric/late.v': late, 'fabric/late_tb.v': tb })
  assert.equal(result.outcome, 'differs')
  assert.equal(result.text, 'The built circuit differs at 20 ns: out is 0, and 1 in the simulation')
  const waves = parse(new TextEncoder().encode(result.waves))
  assert.equal(result.time, 20)
  assert.deepEqual(
    waves.scopes.map((scope) => scope.name),
    ['late_tb', 'built'],
  )
  assert.equal(waves.scopes[1].signals[0].path, 'built.' + result.signals[0].name)
})

test('what can not be checked says why', () => {
  const tb = bench('part', 'wire q; part dut (clk, q);', '')
  const part = (body) => `module part (input clk, output q);\n${body}\nendmodule\n`
  const files = (body) => ({ 'fabric/part.v': part(body), 'fabric/part_tb.v': tb })
  assert.throws(
    () => check(files('  assign q = ;')),
    /the testbench does not run\. fabric\/part\.v:2: error/,
  )
  assert.throws(
    () => check({ 'fabric/alone_tb.v': bench('alone', '', '') }),
    /the testbench uses no module of the circuit/,
  )
  const x = check(files('  reg r; always @(posedge clk) r <= !r; assign q = r;'))
  assert.equal(x.outcome, 'same')
})
