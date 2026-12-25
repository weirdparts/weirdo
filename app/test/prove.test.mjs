// Proofs with the Yosys of the browser, planned by the same code as `weirdo prove`.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { runYosys } from '@yowasp/yosys'
import { runScript } from '../src/fabric/yosys.ts'
import { instances } from '../src/moment/scopes.ts'
import { lineValues } from '../src/moment/values.ts'
import { Proof, provable } from '../src/prove/store.ts'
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
const prims = readFileSync('../crates/weird-agrv2k/data/synth/prims.v', 'utf8')

function prove(files, file) {
  const checks = []
  const problems = []
  let folder = { 'prims.v': prims }
  let { state, step } = call({ prove: { file }, files })
  for (;;) {
    checks.push(...step.checks)
    if (step.problem) problems.push(step.problem)
    if (!step.run) return { checks, problems }
    const { script, files, read } = step.run
    for (const name of read) delete folder[name]
    let output
    try {
      folder = runScript(runYosys, script, { ...folder, ...files })
      const text = (name) => Buffer.from(folder[name]).toString()
      const found = read.filter((name) => folder[name])
      output = { files: Object.fromEntries(found.map((name) => [name, text(name)])) }
    } catch (error) {
      output = { error: error.message }
    }
    ;({ state, step } = call({ prove: { state, output } }))
  }
}
const lines = ({ checks }) => checks.map((check) => check.print)

const guide = readFileSync('../docs/src/content/docs/hal/verilog.md', 'utf8')
const fifo = guide.match(/```systemverilog\n(module fifo[^]*?)```/)[1]

test("the guide's buffer fails as it says, and its fix is proved", () => {
  const files = { 'fabric/fifo.sv': fifo }
  const { checks } = prove(files, 'fifo')
  const printed = [...guide.matchAll(/^fabric\/fifo\.sv:\d+: .*$/gm)].map(([line]) => line)
  assert.deepEqual(
    checks.map((check) => check.print),
    printed,
  )

  // The waves show why at the moment that they open.
  const [{ at, time, trace }] = checks
  const waves = parse(new TextEncoder().encode(trace))
  const all = instances(waves, files)
  const read = (line) =>
    lineValues(at.path, fifo, [line, line], waves, all, { time, before: 0, radix: {} })[0].signals
  assert.deepEqual(
    read(at.line).map(({ name, value }) => [name, value]),
    [['used', '7']],
  )

  const fixed = fifo.replace('if (pop)', 'if (pop && !empty)')
  assert.deepEqual(lines(prove({ 'fabric/fifo.sv': fixed })), [
    'fabric/fifo.sv:23: proved in fifo',
    'fabric/fifo.sv:24: reached at clock 5 in fifo',
  ])
})

test('properties, assumptions and modules of other files are proved', () => {
  const files = {
    'fabric/delay.sv': `module delay (input logic clk, rst, in, output logic out);
  logic held;
  always_ff @(posedge clk) if (rst) {held, out} <= 0; else {held, out} <= {in, held};
  default clocking @(posedge clk); endclocking
  default disable iff (rst);
  assert property (in |-> ##2 out);
  assert property (in |=> out);
  assert property ($rose(out) |-> $past(in, 2));
endmodule
`,
    'fabric/user.v': `module user (input clk, input rst, input go);
  wire out;
  delay delay (.clk(clk), .rst(rst), .in(go), .out(out));
  odd odd (.clk(clk), .n({go, go}));
endmodule
module odd (input clk, input [1:0] n);
\`ifdef FORMAL
  always @(posedge clk) assume (n != 2);
  always @(posedge clk) assert (n != 2);
  always @(posedge clk) assume (n != 3);
\`endif
endmodule
`,
  }
  assert.deepEqual(lines(prove(files, 'delay')), [
    'fabric/delay.sv:6: proved in delay',
    'fabric/delay.sv:7: error: this assertion fails at clock 2 in delay',
    'fabric/delay.sv:8: proved in delay',
  ])
  assert.deepEqual(lines(prove(files, 'user')), ['fabric/user.v:9: proved in odd'])
})

test('mistakes are named at their line', () => {
  const broken = fifo.replace('assign empty = used == 0;', 'assign empty = used = 0;')
  const { checks, problems } = prove({ 'fabric/fifo.sv': broken })
  assert.deepEqual(checks, [])
  assert.match(problems.join(), /^fabric\/fifo\.sv:11: error: syntax error/)
  assert.throws(() => prove({ 'fabric/a.v': 'module a; endmodule' }), /no assertions/)
})

test('results show until the circuit changes', () => {
  const files = { 'fabric/fifo.sv': fifo, 'src/main.rs': '' }
  const proof = new Proof()
  const check = (line, outcome) => ({ at: { path: 'fabric/fifo.sv', line }, outcome })
  proof.start(files)
  proof.show(check(23, 'failed'))
  proof.show(check(23, 'proved'))
  const shown = () => [...proof.marks('fabric/fifo.sv')].map(([line, c]) => [line, c.outcome])
  const all = [[23, 'failed']]
  assert.deepEqual(shown(), all)
  proof.follow({ ...files, 'src/main.rs': 'fn main() {}', 'fabric/fifo_tb.v': '' })
  assert.deepEqual(shown(), all)
  proof.follow({ ...files, 'fabric/fifo.sv': fifo + '\n' })
  assert.deepEqual(shown(), [])
  // The next result of a proof that still runs is about the old code too.
  proof.show(check(25, 'proved'))
  assert.deepEqual(shown(), [])
  proof.follow(files)
  assert.deepEqual(shown(), [...all, [25, 'proved']])
  assert.ok(provable('fabric/fifo.sv', fifo))
  assert.ok(!provable('fabric/fifo_tb.sv', fifo))
})
