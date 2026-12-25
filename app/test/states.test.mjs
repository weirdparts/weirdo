import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { gunzipSync } from 'node:zlib'
import { runYosys } from '@yowasp/yosys'
import { allMachines } from '../src/circuit/machines.ts'
import { read, unpack } from '../src/fabric/wasi.ts'
import { runScript } from '../src/fabric/yosys.ts'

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
/** The state machines of a module `m` with inputs and outputs on pins. */
function find(verilog, { inputs = [], path = 'fabric/m.v', more = {} } = {}) {
  const pins = ['IO26', 'IO9', 'IO8']
  const connected = inputs.map((name, i) => `${name} = "${pins[i]}"`).join(', ')
  const manifest = `\n[env.prototype.fabric.cores.m]\nsource = "${path}"\nmodule = "m"\noutputs = { out = "IO7" }\ninputs = { ${connected} }\n`
  const files = {
    'weird.toml': base + manifest,
    'boards/diretta.toml': board,
    [path]: verilog,
    ...more,
  }
  const request = { circuit: true, target: 'diretta', base, files }
  const { circuit } = call(request)
  const made = runScript(runYosys, circuit.schematic, { ...circuit.files, 'prims.v': prims })
  const schematic = made['schematic.json']
  const text = typeof schematic === 'string' ? schematic : new TextDecoder().decode(schematic)
  const { report } = call({ ...request, report: { mapped: 'null', netlist: text, log: '' } })
  return allMachines(report, files)
}
/** One line for each move, such as `IDLE -> RUN: start`. */
function told({ machine: { states, moves } }) {
  const name = (value) => states.find((s) => s.value === value)?.name ?? '*'
  return moves.map(
    ({ from, to, when }) =>
      `${name(from)} -> ${name(to)}${when[0] ? ': ' + when.join(' or ') : ''}`,
  )
}

test('a case statement with a reset and an enable', () => {
  const [found, ...rest] = find(
    `module m (input wire clk, input wire rst, input wire start, input wire stop, output wire out);
  localparam WIDTH = 2;
  localparam IDLE = 2'd0, RUN = 2'd1, DONE = 2'd2, LOST = 2'd3;
  reg [WIDTH-1:0] state = IDLE;
  reg [3:0] count = 0;
  wire full = count == 9;
  assign out = state == RUN;
  always @(posedge clk) begin
    if (state == RUN) count <= count + 1;
    else count <= 0;
    if (rst) state <= IDLE;
    else case (state)
      IDLE: if (start && !stop) state <= RUN;
      RUN: if (stop) state <= IDLE;
        else if (full) state <= DONE;
      DONE: state <= IDLE;
      LOST: state <= IDLE;
    endcase
  end
endmodule
`,
    { inputs: ['rst', 'start', 'stop'] },
  )
  assert.deepEqual(rest, [])
  assert.equal(found.name, 'm.state')
  assert.deepEqual(found.machine.states, [
    { value: '00', name: 'IDLE', reached: true },
    { value: '01', name: 'RUN', reached: true },
    { value: '10', name: 'DONE', reached: true },
    { value: '11', name: 'LOST', reached: false },
  ])
  assert.equal(found.machine.start, '00')
  assert.equal(found.machine.at.line, 4)
  assert.deepEqual(told(found), [
    '* -> IDLE: rst',
    'IDLE -> RUN: start && !stop',
    'RUN -> IDLE: stop',
    'RUN -> DONE: !stop && full',
    'DONE -> IDLE',
    'LOST -> IDLE',
  ])
  const move = found.machine.moves.find((m) => m.when[0] === 'stop')
  assert.equal(move.at.line, 14)
})

test('an enumeration, with its next state in its own block', () => {
  const [found] = find(
    `package kinds;
  typedef enum logic [2:0] {RED = 3'b001, GREEN = 3'b010, AMBER = 3'b100} light_t;
endpackage
module m import kinds::*; (input logic clk, input logic rst_n, input logic car, output logic out);
  light_t light, next;
  logic [5:0] timer;
  logic [3:0] cars;
  always_ff @(posedge clk) cars <= {cars[2:0], car};
  always_ff @(posedge clk or negedge rst_n)
    if (!rst_n) light <= RED;
    else light <= next;
  always_ff @(posedge clk) timer <= light == next ? timer + 1'b1 : '0;
  always_comb begin
    next = light;
    unique case (light)
      RED: if (cars != 0 && timer > 20) next = GREEN;
      GREEN: if (cars == 0 || timer == 63) next = AMBER;
      AMBER: if (timer >= 5) next = RED;
      default: next = RED;
    endcase
  end
  assign out = light == GREEN;
endmodule
`,
    { inputs: ['rst_n', 'car'], path: 'fabric/m.sv' },
  )
  assert.equal(found.name, 'm.light')
  assert.equal(found.machine.start, '001')
  assert.deepEqual(
    found.machine.states.map((s) => s.name),
    ['RED', 'GREEN', 'AMBER'],
  )
  assert.deepEqual(told(found).toSorted(), [
    '* -> RED: !rst_n',
    'AMBER -> RED: timer >= 5',
    'GREEN -> AMBER: cars == 0 || timer == 63',
    'RED -> GREEN: cars != 0 && timer > 20',
  ])
})

test('states without names, and a reset without a start value', () => {
  const [plain, ...rest] = find(
    `module m (input wire clk, input wire rst, input wire go, input wire abort, output reg out);
  reg [1:0] step;
  reg [2:0] hot = 3'b001;
  always @(posedge clk)
    if (rst) step <= 1;
    else if (abort) step <= 2;
    else case (step)
      1: step <= go ? 2 : 1;
      2: step <= 3;
      3: if (hot[2] || go) step <= 1;
    endcase
  always @(posedge clk) begin
    if (hot[0] && go) hot <= 3'b010;
    if (hot[1]) hot <= 3'b100;
    if (hot == 3'b100 && !go) hot <= 3'b001;
    out <= step == 3;
  end
endmodule
`,
    { inputs: ['rst', 'go', 'abort'] },
  )
  assert.equal(plain.machine.start, '01')
  assert.deepEqual(told(plain), [
    '* -> 1: rst',
    '* -> 2: abort',
    '1 -> 2: go',
    '2 -> 3',
    '3 -> 1: hot[2] || go',
  ])
  assert.deepEqual(rest, [])
})

test('counters, shift registers and data are not state machines', () => {
  const found = find(
    `module m (input wire clk, input wire a, input wire b, output wire out);
  localparam FIRST = 2, LAST = 9;
  reg [3:0] count = 0, data = 0;
  reg [2:0] sync = 0;
  reg [7:0] noise = 1;
  assign out = count == FIRST ^ data[0] ^ noise[7];
  always @(posedge clk) begin
    if (count == LAST) count <= 0;
    else count <= count + 1;
    sync <= {sync[1:0], a};
    if (sync[2]) data <= {data[2:0], b};
    noise <= {noise[6:0], noise[7] ^ noise[5]};
  end
endmodule
`,
    { inputs: ['a', 'b'] },
  )
  assert.deepEqual(found.map(told), [])
})
