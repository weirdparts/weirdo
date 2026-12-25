import { after, before, test } from 'node:test'
import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join, resolve } from 'node:path'
import { gunzipSync } from 'node:zlib'
import { loadPyodide } from 'pyodide'
import { read, unpack } from '../src/fabric/wasi.ts'
import { simulate } from '../src/simulation/icarus.ts'
import { runPython, startPython } from '../src/simulation/python.ts'
import {
  chooseBench,
  gather,
  matchBenches,
  pythonBenchFor,
  pythonTestbench,
} from '../src/simulation/testbench.ts'
import { definition, suggestions } from '../src/verilog/language.ts'

const open = (path) => unpack(gunzipSync(readFileSync('../toolchains/' + path)))
const icarus = open('icarus/icarus.pack')
const tools = Object.fromEntries(
  ['ivlpp', 'ivl', 'vvp'].map((n) => [n, new WebAssembly.Module(read(icarus, n + '.wasm'))]),
)
const own = (name) => readFileSync('../toolchains/cocotb/' + name, 'utf8')
const weirdo = resolve(
  process.env.WEIRDO ??
    (process.env.CARGO_TARGET_DIR
      ? join(process.env.CARGO_TARGET_DIR, 'debug/weirdo')
      : '../target/debug/weirdo'),
)
let python
let folder
before(async () => {
  python = await startPython(loadPyodide, 'node_modules/pyodide/', open('cocotb/cocotb.pack'), {
    simulator: own('simulator.py'),
    bench: own('weirdo_bench.py'),
  })
  folder = mkdtempSync(join(tmpdir(), 'weirdo-python-'))
})
after(() => rmSync(folder, { recursive: true, force: true }))

function run(files, path) {
  const output = []
  const print = (line) => output.push(line)
  const bench = gather(files, path)
  const host = runPython(python, files, path, bench.top, print)
  const result = simulate(tools, bench, print, '', host)
  return { ...result, output: output.join('\n') }
}
/** The same with `weirdo sim`, where there is a new enough Python. */
const recent = spawnSync('python3', ['-c', 'import sys; sys.exit(sys.version_info < (3, 11))'])
function terminal(files, ...args) {
  rmSync(join(folder, 'fabric'), { recursive: true, force: true })
  const manifest = readFileSync('../web/compiler/diretta/weird.toml', 'utf8')
  for (const [path, text] of Object.entries({ ...files, 'weird.toml': manifest })) {
    mkdirSync(dirname(join(folder, path)), { recursive: true })
    writeFileSync(join(folder, path), text)
  }
  const { stdout, stderr, status } = spawnSync(weirdo, ['sim', ...args], {
    cwd: folder,
    encoding: 'utf8',
  })
  return { output: stdout.trimEnd(), error: stderr, status }
}

const fifo = `module fifo #(parameter DEPTH = 4) (
  input logic clk, input logic rst, input logic push, input logic pop, input logic [7:0] in,
  output logic [7:0] out, output logic full, output logic empty
);
  logic [7:0] mem [DEPTH];
  logic [$clog2(DEPTH):0] used = 0;
  logic [$clog2(DEPTH)-1:0] head = 0, tail = 0;
  assign empty = used == 0;
  assign full = used == DEPTH;
  assign out = mem[tail];
  always_ff @(posedge clk) begin
    if (push && !full) begin mem[head] <= in; head <= head + 1; end
    if (pop && !empty) tail <= tail + 1;
    used <= used + (push && !full) - (pop && !empty);
    if (rst) begin used <= 0; head <= 0; tail <= 0; end
  end
endmodule
`
const helper = `import cocotb
from cocotb.clock import Clock
from cocotb.triggers import FallingEdge


async def start(dut):
    dut.push.value = 0
    dut.pop.value = 0
    dut["in"].value = 0
    cocotb.start_soon(Clock(dut.clk, 50, unit="ns").start())
    dut.rst.value = 1
    await FallingEdge(dut.clk)
    dut.rst.value = 0
`
const bench = `import random

import cocotb
from cocotb.triggers import FallingEdge, ReadOnly, RisingEdge, Timer

from drive import start


@cocotb.test()
async def keeps_the_order(dut):
    """Words come out as they went in."""
    await start(dut)
    model = []
    for _ in range(200):
        push, pop, word = random.random() < 0.5, random.random() < 0.5, random.randrange(256)
        dut.push.value = push
        dut.pop.value = pop
        dut["in"].value = word
        await ReadOnly()
        if model:
            assert dut.out.value == model[0]
        assert dut.empty.value == (not model)
        full = len(model) == 4
        if pop and model:
            model.pop(0)
        if push and not full:
            model.append(word)
        await FallingEdge(dut.clk)
    dut._log.info("%d words, first %s", len(model), dut.mem[0].value)


@cocotb.test()
@cocotb.parametrize(words=[3, 4])
async def is_not_full(dut, words):
    await start(dut)
    dut.push.value = 1
    for _ in range(words):
        await FallingEdge(dut.clk)
    check(dut)


def check(dut):
    assert dut.full.value == 0


@cocotb.test(expect_fail=True)
async def known(dut):
    await Timer(3.5, "ns")
    assert False


@cocotb.test(skip=True)
async def later(dut):
    pass


@cocotb.test(timeout_time=2, timeout_unit="us")
async def waits(dut):
    dut._log.warning("nobody pushes")
    await RisingEdge(dut.push)
`
const files = {
  'fabric/fifo.sv': fifo,
  'fabric/drive.py': helper,
  'fabric/fifo_tb.py': bench,
}

test('a Python testbench runs, and runs the same again and in the terminal', (t) => {
  const { stopped, waves, output } = run(files, 'fabric/fifo_tb.py')
  assert.equal(stopped, undefined, output)
  assert.match(output, /^10\.025 µs {2}\d words, first [01]{8}\n✓ keeps_the_order · 10\.025 µs$/m)
  assert.match(output, /^✓ is_not_full\/words=3 · \d+ ns$/m)
  assert.match(
    output,
    /^✗ is_not_full\/words=4 · \d+ ns\nfabric\/fifo_tb\.py:43: error: assert 1 == 0\n {3}\+ {2}where 1 = fifo\.full\.value$/m,
  )
  assert.match(output, /^ {2}from fabric\/fifo_tb\.py:39$/m)
  assert.match(output, /^✓ known · 3\.5 ns · failed as expected$/m)
  assert.match(output, /^- later · skipped$/m)
  assert.match(output, /^fabric\/fifo_tb\.py:59: warning: nobody pushes$/m)
  assert.match(output, /^fabric\/fifo_tb\.py:57: error: SimTimeoutError: this took longer/m)
  assert.match(output, /^2 of 6 tests failed$/m)
  assert.doesNotMatch(output, /drivers|cocotb|Traceback/)
  assert.ok(waves.length > 10000)
  assert.equal(run(files, 'fabric/fifo_tb.py').output, output)

  if (!existsSync(weirdo) || recent.status) return t.diagnostic('Skipped the terminal')
  const native = terminal(files, 'fifo', '--waves')
  assert.equal(native.output, output)
  assert.equal(native.status, 1)
  assert.match(native.error, /fabric\/fifo_tb\.py failed/)
  assert.ok(existsSync(join(folder, 'target/weirdo/sim/fifo_tb.vcd')))
  assert.ok(!existsSync(join(folder, 'fabric/__pycache__')))
})

test('mistakes name their line, and an edit counts at once', (t) => {
  const start = 'import cocotb\nfrom cocotb.triggers import Timer\n'
  const body = (line) =>
    `${start}\n@cocotb.test()\nasync def works(dut):\n    await Timer(1, "ns")\n    ${line}\n`
  const path = 'fabric/fifo_tb.py'
  const cases = [
    [start + '\ndef x(:\n', /^fabric\/fifo_tb\.py:4: error: invalid syntax$/],
    [start + 'import nothing\n', /^fabric\/fifo_tb\.py:3: error: ModuleNotFoundError: No module/],
    [start, /^fabric\/fifo_tb\.py:1: error: this file has no tests\. Put @cocotb\.test\(\)/],
    [
      body('dut.nothing.value = 1'),
      /^fabric\/fifo_tb\.py:7: error: AttributeError: fifo contains/m,
    ],
    [body('assert dut.empty.value == 0'), /^fabric\/fifo_tb\.py:7: error: assert 1 == 0$/m],
    [body('assert dut.empty.value == 1'), /^✓ works · 1 ns$/],
  ]
  for (const [text, expected] of cases) {
    const all = { ...files, [path]: text }
    const { output } = run(all, path)
    assert.match(output, expected)
    if (!existsSync(weirdo) || recent.status) continue
    const native = terminal(all)
    // The place of an error in a long line depends on the version of Python.
    assert.match(native.output, expected)
    assert.equal(native.status, / error: /.test(output) ? 1 : 0)
  }
})

test('a new Python testbench runs unchanged for each way to declare ports', () => {
  const modules = {
    'fabric/counter.v': `module counter #(parameter WIDTH = 4) (input clk, input enable, output reg [WIDTH-1:0] q);
  initial q = 0;
  always @(posedge clk) if (enable) q <= q + 1'b1;
endmodule
`,
    'src/gate.v':
      'module gate (a, in, y);\n  input a, in;\n  output y;\n  assign y = a & in;\nendmodule\n',
    'fabric/core.sv': `module core (input logic bus_clk, input logic clk, input logic bus_we, input logic [1:0] bus_addr,
  input logic [31:0] bus_wdata, output logic [31:0] bus_rdata);
  logic [31:0] value = 0;
  assign bus_rdata = value;
  always_ff @(posedge clk) if (bus_we) value <= bus_wdata;
endmodule
`,
  }
  for (const [path, source] of Object.entries(modules)) {
    const bench = pythonBenchFor(path)
    const { stopped, output } = run(
      { [path]: source, [bench]: pythonTestbench(path, source) },
      bench,
    )
    assert.equal(stopped, undefined, output)
    assert.match(output, /^✓ works · /m)
    assert.doesNotMatch(output, /error|warning/)
  }
})

test('the examples in the guides pass', () => {
  const guide = readFileSync('../docs/src/content/docs/hal/verilog.md', 'utf8')
  const blocks = (text, language) =>
    Array.from(text.matchAll(/```(\w+)[^\n]*\n([^]*?)```/g))
      .filter((m) => m[1] === language)
      .map((m) => m[2])
  const edges = blocks(guide, 'verilog').find((text) => /^module edges\b/m.test(text))
  const path = 'fabric/edges.v'
  const start = pythonTestbench(path, edges)
  const example = blocks(guide, 'python').find((text) => text.includes('counts_pulses'))
  const text = start.slice(0, start.indexOf('@cocotb.test()')) + example
  assert.match(
    run({ [path]: edges, 'fabric/edges_tb.py': text }, 'fabric/edges_tb.py').output,
    /^✓ counts_pulses · /,
  )
  const page = readFileSync('../docs/src/content/docs/ide/build.mdx', 'utf8')
  const [tries] = blocks(page, 'python')
  const other = fifo.replace('[7:0] in,', '[7:0] data,').replace('<= in;', '<= data;')
  assert.match(
    run({ 'fabric/fifo.sv': other, 'fabric/fifo_tb.py': tries }, 'fabric/fifo_tb.py').output,
    /^✓ keeps_the_order · 50\.\d+ µs$/,
  )
})

test('a Python testbench belongs to the circuit that has its name', () => {
  const names = [...Object.keys(files), 'src/gate.v', 'fabric/gate_tb.py']
  assert.equal(chooseBench(names, 'fabric/fifo.sv'), 'fabric/fifo_tb.py')
  assert.equal(chooseBench(names, 'src/gate.v'), 'fabric/gate_tb.py')
  assert.equal(chooseBench([...names, 'src/gate_tb.v'], 'src/gate.v'), 'src/gate_tb.v')
  assert.equal(chooseBench(names, 'fabric/drive.py', 'fabric/fifo_tb.py'), 'fabric/fifo_tb.py')
  assert.deepEqual(matchBenches(names, 'gate'), ['fabric/gate_tb.py'])
  assert.deepEqual(matchBenches(names, 'src/gate.v'), ['fabric/gate_tb.py'])
  const other = { 'fabric/parts.v': 'module fifo; endmodule', 'fabric/fifo_tb.py': '' }
  assert.equal(gather(other, 'fabric/fifo_tb.py').top, 'fifo')
  assert.throws(() => gather({ 'fabric/x_tb.py': '' }, 'fabric/x_tb.py'), /Add fabric\/x\.sv/)
})

test('the editor knows the signals of the circuit in Python', () => {
  const all = {
    'fabric/top.sv':
      'module top(input clk);\n  wire [3:0] level;\n  fifo buffer(.clk);\nendmodule\n',
    'fabric/fifo.sv': fifo,
    'fabric/top_tb.py': 'async def x(dut):\n    dut.buffer.used\n    dut.level.\n    other.\n',
  }
  const path = 'fabric/top_tb.py'
  const after = (text) => all[path].indexOf(text) + text.length
  const names = (text) => suggestions(all, path, after(text)).map((s) => s.name)
  assert.deepEqual(names('dut.'), ['clk', 'level', 'buffer'])
  assert.ok(names('dut.buffer.us').includes('used'))
  assert.deepEqual(names('dut.level.'), ['value'])
  assert.deepEqual(names('other.'), [])
  const found = definition(all, path, after('dut.buffer.us'))
  assert.deepEqual([found.path, found.line], ['fabric/fifo.sv', 6])
  assert.equal(definition(all, path, after('async')), undefined)
})
