// A recording against a simulation. The board is another simulation, some time after its start.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { gunzipSync } from 'node:zlib'
import { runYosys } from '@yowasp/yosys'
import { read, unpack } from '../src/fabric/wasi.ts'
import { runScript } from '../src/fabric/yosys.ts'
import { simulate } from '../src/simulation/icarus.ts'
import { gather } from '../src/simulation/testbench.ts'
import { bits, changeAt, parse } from '../src/simulation/vcd.ts'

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
const prims = readFileSync('../crates/weird-agrv2k/data/synth/prims.v', 'utf8')
const base = readFileSync('../web/compiler/diretta/weird.toml', 'utf8')
const board = readFileSync('../web/compiler/diretta/boards/diretta.toml', 'utf8')
const pack = unpack(gunzipSync(readFileSync('../toolchains/icarus/icarus.pack')))
const tools = Object.fromEntries(
  ['ivlpp', 'ivl', 'vvp'].map((name) => [name, new WebAssembly.Module(read(pack, name + '.wasm'))]),
)
function run(files, bench) {
  const output = []
  let sources = gather(files, bench)
  if (Object.keys(files).some((path) => path.endsWith('.vhd'))) {
    const found = call({ vhdl: { bench }, files })
    sources = { ...found, files: { ...files, ...found.files } }
  }
  const { waves, stopped } = simulate(tools, sources, (line) => output.push(line))
  return { waves, stopped, output }
}

/** Compare `samples` of the circuit in `files`, whose cores and signals `toml` has. */
function compare(files, toml, samples) {
  const project = { 'boards/diretta.toml': board, 'weird.toml': base + toml, ...files }
  const settings = { base, target: 'diretta', files: project }
  let { state, step } = call({ ...settings, compare: { recording: { samples } } })
  let folder = { 'prims.v': prims }
  const titles = []
  while (!step.result) {
    const output = { files: {} }
    if (step.run) {
      titles.push(step.run.title)
      try {
        folder = runScript(runYosys, step.run.script, { ...folder, ...step.run.files })
        for (const name of step.run.read)
          if (folder[name]) output.files[name] = Buffer.from(folder[name]).toString()
      } catch (error) {
        output.error = error.message
      }
    } else {
      const bench = 'fabric/weirdo_board_tb.sv'
      const { waves, output: lines } = run({ ...files, [bench]: step.bench }, bench)
      output.files['simulation.txt'] = lines.join('\n')
      if (waves) output.files['waves.vcd'] = Buffer.from(waves).toString()
    }
    ;({ state, step } = call({ ...settings, compare: { state, output } }))
  }
  return { ...step.result, titles }
}
/** Samples of `taps`, from the highest bit, in a circuit that ran for a while. */
function record(files, cores, taps, drive = '', count = 512) {
  const bench = 'fabric/board_tb.sv'
  const text = `\`timescale 1ns/1ns
module board_tb;
  reg clk = 0;
  integer seed = 7, n;
${cores}
  initial begin
    for (n = 0; n < ${count + 188}; n = n + 1) begin
      ${drive}
      #5 if (n >= 188) $display("sample %b", {${taps}});
      clk = 1;
      #5 clk = 0;
    end
    $finish(0);
  end
endmodule
`
  const { output } = run({ ...files, [bench]: text }, bench)
  const samples = output.flatMap((line) => line.match(/^sample ([01]+)$/)?.[1] ?? [])
  assert.equal(samples.length, count, output.join('\n'))
  return samples.map((bits) => parseInt(bits, 2))
}

const machine = {
  'fabric/types.sv': `package types;
  typedef enum logic [1:0] {IDLE, LOAD, SHIFT} state_t;
  typedef struct packed {logic [3:0] left; logic last;} count_t;
endpackage
`,
  'fabric/sender.sv': `module sender import types::*; #(parameter STEP = 1) (
  input logic clk, rst, go,
  output logic out
);
  state_t state = IDLE;
  count_t count;
  logic [7:0] table_ [0:3];
  logic [7:0] data = 8'h5a;
  logic [1:0] index = 0;
  wire [7:0] next;
  initial for (int i = 0; i < 4; i++) table_[i] = i * 37 + 9;
  mixer #(.STEP(STEP)) mix (.clk(clk), .in(data), .out(next));
  always_ff @(posedge clk or posedge rst)
    if (rst) begin
      state <= IDLE;
      index <= 0;
    end else case (state)
      IDLE: if (go) state <= LOAD;
      LOAD: begin
        data <= table_[index];
        count <= {4'd7, 1'b0};
        state <= SHIFT;
      end
      SHIFT: begin
        data <= {data[6:0], data[7]};
        count.left <= count.left - 1;
        count.last <= count.left == 1;
        if (count.last) begin
          table_[index] <= next;
          index <= index + 1;
          state <= IDLE;
        end
      end
      default: state <= IDLE;
    endcase
  assign out = data[7] & (state == SHIFT);
endmodule
`,
  'fabric/mixer.v': `module mixer #(parameter STEP = 1) (input wire clk, input wire [7:0] in, output wire [7:0] out);
  genvar i;
  generate
    for (i = 0; i < 2; i = i + 1) begin : half
      reg [3:0] sum = 0;
      always @(posedge clk) sum <= sum + in[4*i +: 4] + STEP;
    end
  endgenerate
  assign out = {half[1].sum, half[0].sum};
endmodule
`,
}
const cores = (signals) =>
  `
[env.prototype.fabric.cores.one]
source = 'fabric/sender.sv'
module = 'sender'
inputs = { go = 'IO1', rst = 'IO5' }
outputs = { out = 'IO7' }
[env.prototype.fabric.cores.two]
source = 'fabric/sender.sv'
module = 'sender'
params = { step = 3 }
inputs = { go = 'IO8', rst = 'IO9' }
outputs = { out = 'IO10' }
[env.prototype.fabric.capture]
signals = [${signals.map((s) => `'${s}'`)}]
`
const instances = `  reg [1:0] go, rst = 0;
  sender one (.clk(clk), .go(go[0]), .rst(rst[0]), .out());
  sender #(.STEP(3)) two (.clk(clk), .go(go[1]), .rst(rst[1]), .out());`
const drive = 'go = $random(seed) & $random(seed); rst = {2{($random(seed) & 63) == 0}};'
const signals = [
  'one.go',
  'one.rst',
  'one.state[1:0]',
  'one.data[7:0]',
  'two.go',
  'two.rst',
  'two.out',
  'one.mix.out[2:0]',
]
// The last one is highest.
const taps = 'one.mix.out[2:0], two.out, rst[1], go[1], one.data, one.state, rst[0], go[0]'

test('a circuit that did what its Verilog says has a simulation that does the same', () => {
  const samples = record(machine, instances, taps, drive)
  const {
    outcome,
    same,
    signals: found,
    unknown,
    text,
    waves,
  } = compare(machine, cores(signals), samples)
  assert.equal(text, 'Same as the simulation for all 512 clocks')
  assert.deepEqual([outcome, same, found, unknown], ['same', 512, [], []])

  // The waves have the whole circuit beside what the board did.
  const { scopes } = parse(Buffer.from(waves))
  assert.deepEqual(scopes.map(({ name }) => name).sort(), ['board', 'one', 'two'])
  const at = (path, time) => {
    let list = scopes
    const parts = path.split('.')
    for (const part of parts.slice(0, -1)) {
      const scope = list.find(({ name }) => name === part)
      list = scope.scopes
      if (part === parts.at(-2)) {
        const signal = scope.signals.find(({ name }) => name.split(' ')[0] === parts.at(-1))
        return parseInt(bits(parse(Buffer.from(waves)), signal, changeAt(signal, time)), 2)
      }
    }
  }
  const hz = 20e6
  for (const n of [0, 100, 511]) {
    const time = Math.round((n * 1e12) / hz) + 1
    assert.equal(at('one.data', time), (samples[n] >> 4) & 255)
    assert.equal(at('board.one_data', time), (samples[n] >> 4) & 255)
  }
})

test('the first clock where they part is found, with the signal and both values', () => {
  const samples = record(machine, instances, taps, drive)
  // One bit of `data`, once.
  const broken = samples.map((sample, n) => (n === 333 ? sample ^ (1 << 6) : sample))
  const { outcome, same, signals: found, titles } = compare(machine, cores(signals), broken)
  assert.deepEqual([outcome, same], ['differs', 333])
  const board = (broken[333] >> 4) & 255
  assert.deepEqual(found, [{ name: 'one.data[7:0]', board, simulation: board ^ 4 }])
  assert.ok(titles.length < 20, titles.join('\n'))
})

test('inputs that were not captured can be anything', () => {
  const samples = record(machine, instances, 'one.data, one.state', drive)
  const toml = cores(['one.state[1:0]', 'one.data[7:0]'])
  const { text, unknown } = compare(machine, toml, samples)
  assert.equal(text, 'Same as the simulation for all 512 clocks')
  assert.deepEqual(unknown.sort(), ['one.go', 'one.rst'])
  // No input makes the state jump back to 1 from 2.
  const at = samples.findIndex((s, n) => n > 100 && (s & 3) === 2 && (samples[n + 1] & 3) === 2)
  const broken = samples.map((sample, n) => (n === at + 1 ? (sample & ~3) | 1 : sample))
  const { same, signals: found } = compare(machine, toml, broken)
  assert.equal(same, at + 1)
  assert.deepEqual(
    found.map(({ name, board }) => [name, board]),
    [['one.state[1:0]', 1]],
  )
})

test('VHDL compares like Verilog, with its generics', () => {
  const files = {
    'fabric/wheel.vhd': `library ieee;
use ieee.std_logic_1164.all;
use ieee.numeric_std.all;
entity wheel is
  generic (LAST : natural := 9);
  port (Clk, Go : in std_logic; Done : out std_logic);
end entity;
architecture rtl of wheel is
  type mode_t is (idle, turning, resting);
  signal Mode  : mode_t := idle;
  signal count : natural range 0 to 15 := 0;
  signal total : unsigned(5 downto 0) := (others => '0');
begin
  process (Clk) begin
    if rising_edge(Clk) then
      case Mode is
        when idle => if Go = '1' then Mode <= turning; end if;
        when turning =>
          total <= total + 3;
          if count = LAST then Mode <= resting; else count <= count + 1; end if;
        when resting => count <= 0; Mode <= idle;
      end case;
    end if;
  end process;
  Done <= '1' when Mode = resting else '0';
end architecture;
`,
  }
  const toml = `
[env.prototype.fabric.cores.one]
source = 'fabric/wheel.vhd'
module = 'wheel'
params = { last = 5 }
inputs = { go = 'IO1' }
outputs = { done = 'IO7' }
[env.prototype.fabric.capture]
signals = ['one.Go', 'one.Mode[1:0]', 'one.count[3:0]', 'one.total[5:0]', 'one.Done']
`
  const instance = `  reg go = 0;
  wheel #(.LAST(5)) one (.Clk(clk), .Go(go), .Done());`
  const taps = 'one.Done, one.total, one.count, one.Mode, go'
  const samples = record(files, instance, taps, 'go = $random(seed);')
  const { text, same } = compare(files, toml, samples)
  assert.equal(text, 'Same as the simulation for all 512 clocks')
  assert.equal(same, 512)
  const broken = samples.map((sample, n) => (n === 200 ? sample ^ (1 << 3) : sample))
  const { same: until, signals: found } = compare(files, toml, broken)
  assert.equal(until, 200)
  assert.deepEqual(
    found.map(({ name }) => name),
    ['one.count[3:0]'],
  )
})

test('Verilog that simulates differently than it builds is named', () => {
  // The simulator does not see `b` change.
  const files = {
    'fabric/part.v': `module part (input wire clk, a, b, output reg out);
  always @(a) out = a & b;
endmodule
`,
  }
  const toml = `
[env.prototype.fabric.cores.part]
source = 'fabric/part.v'
module = 'part'
inputs = { a = 'IO1', b = 'IO5' }
outputs = { out = 'IO7' }
[env.prototype.fabric.capture]
signals = ['part.a', 'part.b', 'part.out']
`
  const samples = Array.from({ length: 64 }, (_, n) => {
    const [a, b] = [n >> 3, n].map((v) => v & 1)
    return a | (b << 1) | ((a & b) << 2)
  })
  const { outcome, text } = compare(files, toml, samples)
  assert.equal(outcome, 'simulation')
  assert.match(
    text,
    /^Your code simulates differently than it builds\. After \d+ clocks, part\.out/,
  )
})

test('circuits that can not be compared say why', () => {
  const part = (body) => ({
    'fabric/part.v': `module part (input wire clk, a, output wire out);\n${body}\nendmodule\n`,
  })
  const toml = `
[env.prototype.fabric.cores.part]
source = 'fabric/part.v'
module = 'part'
inputs = { a = 'IO1' }
outputs = { out = 'IO7' }
[env.prototype.fabric.capture]
signals = ['part.a', 'part.out']
`
  const two = part(`  reg x = 0, y = 0;
  always @(posedge clk) x <= !x;
  always @(posedge a) y <= x;
  assign out = y;`)
  assert.throws(
    () => compare(two, toml, [0, 0]),
    /only circuits whose registers all change with a rising `clk` can be compared/,
  )
  assert.throws(
    () => compare(part('  assign out = ;'), toml, [0, 0]),
    /fabric\/part\.v:2: error: syntax error/,
  )
  const lights = toml.replace("['part.a', 'part.out']", "['lights.p0']")
  assert.throws(() => compare(part('  assign out = a;'), lights, [0]), /only signals of your own/)
})
