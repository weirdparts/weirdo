import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { gunzipSync } from 'node:zlib'
import { runYosys } from '@yowasp/yosys'
import { isRegister, portBits } from '../src/circuit/evaluate.ts'
import { read, unpack } from '../src/fabric/wasi.ts'
import { runScript } from '../src/fabric/yosys.ts'
import { explain, netlist } from '../src/moment/explain.ts'
import { circuitLookup, instances, lookup, ticks, viewed } from '../src/moment/scopes.ts'
import { Moment, firstSignal } from '../src/moment/store.ts'
import { lineValues } from '../src/moment/values.ts'
import { simulate } from '../src/simulation/icarus.ts'
import { gather } from '../src/simulation/testbench.ts'
import { parse } from '../src/simulation/vcd.ts'

const pack = unpack(gunzipSync(readFileSync('../toolchains/icarus/icarus.pack')))
const tools = Object.fromEntries(
  ['ivlpp', 'ivl', 'vvp'].map((name) => [name, new WebAssembly.Module(read(pack, name + '.wasm'))]),
)
const data = unpack(gunzipSync(readFileSync('../web/compiler/pack/fabric-data.pack')))
const prims = new TextDecoder().decode(read(data, 'synth/prims.v'))
const core = new WebAssembly.Instance(new WebAssembly.Module(readFileSync('weirdo-core.wasm')))
  .exports
function call(input) {
  const bytes = Buffer.from(JSON.stringify(input))
  const at = core.input(bytes.length)
  new Uint8Array(core.memory.buffer, at, bytes.length).set(bytes)
  const size = core.execute()
  const result = JSON.parse(Buffer.from(core.memory.buffer, core.output(), size).toString())
  assert.equal(result.error, undefined)
  return result
}
await runYosys(['-V'], {}, { stdout: null, stderr: null, fetchProgress: () => {} })

const folder = '../web/compiler/diretta/'
const base = readFileSync(folder + 'weird.toml', 'utf8')
const board = readFileSync(folder + 'boards/diretta.toml', 'utf8')
/** Simulate a circuit with its testbench, and read its netlist as the Circuit tab does. */
function run(manifest, verilog, bench) {
  const files = { 'weird.toml': base + manifest, 'boards/diretta.toml': board, ...verilog }
  const result = simulate(tools, gather(files, bench), () => {})
  assert.equal(result.stopped, undefined)
  const waves = parse(result.waves)
  const request = { circuit: true, target: 'diretta', base, files }
  const { circuit } = call(request)
  const made = runScript(runYosys, circuit.schematic, { ...circuit.files, 'prims.v': prims })
  const schematic = made['schematic.json']
  const text = typeof schematic === 'string' ? schematic : new TextDecoder().decode(schematic)
  const { report } = call({ ...request, report: { mapped: 'null', netlist: text, log: '' } })
  return { files, waves, report, all: instances(waves, files), ticks: ticks(waves) }
}

const chaser = `module timer #(parameter LIMIT = 9) (
  input wire clk,
  input wire enable,
  output reg [3:0] count = 0,
  output wire done
);
  assign done = count == LIMIT;
  always @(posedge clk)
    if (enable) begin
      if (done) count <= 0;
      else count <= count + 1;
    end
endmodule
module chaser (
  input wire clk,
  input wire button,
  output wire out
);
  reg [3:0] leds = 1;
  wire tick;
  reg back = 0;
  assign out = leds[3];
  timer #(.LIMIT(4)) fast (.clk(clk), .enable(!button), .count(), .done(tick));
  timer slow (.clk(clk), .enable(tick), .count(), .done());
  always @(posedge clk)
    if (tick) begin
      if (back) leds <= leds >> 1;
      else leds <= leds << 1;
      if (leds == 4'b0100 && !back) back <= 1;
      if (leds == 4'b0010 && back) back <= 0;
    end
endmodule
`
const chaserBench = `module chaser_tb;
  reg clk = 0, button = 0;
  wire out;
  chaser dut (.clk(clk), .button(button), .out(out));
  always #25 clk = !clk;
  initial begin
    #1200 button = 1;
    #300 button = 0;
    #3000 $finish;
  end
endmodule
`
const made = run(
  '\n[env.prototype.fabric.cores.chaser]\nsource = "fabric/chaser.v"\nmodule = "chaser"\noutputs = { out = "IO7" }\ninputs = { button = "IO26" }\n',
  { 'fabric/chaser.v': chaser, 'fabric/chaser_tb.v': chaserBench },
  'fabric/chaser_tb.v',
)
const why = (path, time) => {
  const found = explain(made.waves, made.all, made.report, path, time)
  return found && { ...found, causes: found.causes.map((c) => c.name + '=' + c.value) }
}

/** Every register's next value must follow from the netlist, as in the simulation. */
function follows({ waves, report, all, ticks }) {
  let checked = 0
  for (const instance of all.values()) {
    const module = report.modules.find((m) => m.name === instance.module)
    if (!module) continue
    const circuit = netlist(report, module)
    for (const time of ticks) {
      const before = circuit.at(lookup(waves, instance, time - 1, module))
      const after = circuit.at(lookup(waves, instance, time, module))
      for (const cell of module.cells) {
        if (!isRegister(cell.type) || cell.type !== '$dff') continue
        const [d, q] = [portBits(cell, 'D'), portBits(cell, 'Q')]
        assert.equal(before.read(d), after.read(q), `${instance.path} ${cell.name} at ${time}`)
        checked++
      }
    }
  }
  return checked
}

test('the netlist computes what the simulation did', () => {
  assert.ok(follows(made) > 200)
})

test('a change is explained by the signals that caused it', () => {
  assert.deepEqual(
    [...made.all.keys()],
    ['chaser_tb', 'chaser_tb.dut', 'chaser_tb.dut.fast', 'chaser_tb.dut.slow'],
  )
  const { time, causes, at } = why('chaser_tb.dut.leds', 375)
  assert.equal(time, 225)
  assert.deepEqual(causes, ['tick=1', 'back=0', 'leds=0001'])
  assert.equal(at.path, 'fabric/chaser.v')
  // An else branch, a comparison and wires into and out of an instance.
  assert.deepEqual(why('chaser_tb.dut.back', 800).causes, ['tick=1', 'leds=0100', 'back=0'])
  assert.deepEqual(why('chaser_tb.dut.fast.done', 200).causes, ['count=0100'])
  assert.deepEqual(why('chaser_tb.dut.tick', 375).causes, ['fast.done=0'])
  assert.deepEqual(why('chaser_tb.dut.fast.enable', 1300).causes, ['button=1'])
  assert.deepEqual(why('chaser_tb.out', 800).causes, ['dut.out=1'])
  assert.equal(why('chaser_tb.dut.button', 1300).note, 'The testbench set it.')
  assert.equal(why('chaser_tb.dut.leds', 100).note, 'It starts with this value.')
})

test('the netlist computes arithmetic, shifts, comparisons and resets', () => {
  const math = `module math (input wire clk, output wire out);
  reg [31:0] seed = 32'h2545f491;
  wire [7:0] a = seed[7:0], b = seed[15:8];
  wire signed [7:0] c = seed[23:16], d = seed[31:24];
  reg [15:0] sum = 0, product = 0, less = 0, moved = 0;
  reg signed [11:0] wide = 0;
  reg [7:0] pick = 0, some = 0, gray = 0;
  reg [3:0] held = 0, cleared = 0;
  always @(posedge clk) begin
    seed <= {seed[30:0], seed[31] ^ seed[21] ^ seed[1] ^ seed[0]};
    sum <= a + b - c;
    product <= a * b + c * d;
    less <= {a < b, a <= b, c < d, c >= d, a == b, a != b, c > 0, -c > d, &a, |b, ^c, ~^d, !a, a && b, a || b, ~d[0]};
    moved <= (a << b[2:0]) ^ (b >> a[2:0]) ^ (c >>> d[1:0]) ^ {2{a}};
    wide <= c + d;
    case (seed[1:0])
      0: pick <= a;
      1: pick <= {b[3:0], a[7:4]};
      2: pick <= ~b;
    endcase
    some <= a[b[2:0]] ? a / 3 : b % 5;
    gray <= a ^ (a >> 1);
    if (seed[3]) held <= held + 1;
    if (seed[5:4] == 3) cleared <= 0;
    else if (seed[6]) cleared <= cleared - 1;
  end
  assign out = ^{sum, product, less, moved, wide, pick, some, gray, held, cleared};
endmodule
`
  const bench = `module math_tb;
  reg clk = 0;
  wire out;
  math dut (.clk(clk), .out(out));
  always #25 clk = !clk;
  initial #10000 $finish;
endmodule
`
  const manifest =
    '\n[env.prototype.fabric.cores.math]\nsource = "fabric/math.v"\nmodule = "math"\noutputs = { out = "IO7" }\n'
  const files = { 'fabric/math.v': math, 'fabric/math_tb.v': bench }
  assert.ok(follows(run(manifest, files, 'fabric/math_tb.v')) > 1000)
})

test('the code shows the value of each signal that a line names', () => {
  const { waves, all, ticks } = made
  const moment = new Moment()
  moment.set({ run: { waves, instances: all, ticks }, time: 375, signal: 'chaser_tb.dut.leds' })
  assert.equal(firstSignal(moment.state.run), 'chaser_tb.dut.back')
  const at = (line) =>
    lineValues('fabric/chaser.v', chaser, [line, line], waves, all, {
      ...moment.state,
      before: moment.before(),
    }).flatMap((row) => row.signals.map((s) => s.name + '=' + s.value + (s.changed ? '!' : '')))
  assert.deepEqual(at(27), ['back=0', 'leds=2'])
  // The timer nearest to the selected signal.
  assert.deepEqual(at(10), ['done=0', 'count=3!'])
  moment.set({ signal: 'chaser_tb.dut.slow.count' })
  assert.deepEqual(at(10), ['done=0', 'count=1'])

  moment.step(1)
  assert.equal(moment.state.time, 425)
  moment.set({ time: 430 })
  moment.step(-1)
  assert.equal(moment.state.time, 425)
  moment.step(Infinity)
  assert.equal(moment.state.time, ticks.at(-1))
})

test('the schematic finds its instance and the values between the cores', () => {
  const { waves, all, report } = made
  const way = [{ instance: 'top' }, { instance: 'core_chaser' }]
  assert.equal(viewed(all, way, 'chaser').path, 'chaser_tb.dut')
  assert.equal(viewed(all, [...way, { instance: 'slow' }], 'timer').path, 'chaser_tb.dut.slow')
  const top = report.modules.find((m) => m.id === 'top')
  const read = circuitLookup(waves, all, report, top, 800)
  assert.equal(read('core_chaser.out'), '1')
})
