// The check for signals that cross clocks, on what the browser's Yosys makes of Verilog.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readdirSync, readFileSync } from 'node:fs'
import { runYosys } from '@yowasp/yosys'
import { runScript } from '../src/fabric/yosys.ts'
import { block, synchronize } from '../src/verilog/blocks.ts'
import { suggestions } from '../src/verilog/language.ts'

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

function report(
  verilog,
  ports = "inputs = { a = 'IO1', b = 'IO5', sck = 'IO26' }\n",
  path = 'fabric/part.v',
  config = base,
) {
  const request = {
    circuit: true,
    base,
    target: 'diretta',
    files: {
      'boards/diretta.toml': board,
      'weird.toml':
        config +
        `\n[env.prototype.fabric.cores.part]\nsource = '${path}'\nmodule = 'part'\noutputs = { out = 'IO7' }\n${ports}`,
      [path]: verilog,
    },
  }
  const { schematic, files } = call(request).circuit
  const folder = runScript(runYosys, schematic, { ...files, 'prims.v': prims })
  const netlist = Buffer.from(folder['schematic.json']).toString()
  return call({ ...request, report: { netlist, mapped: 'null', log: '', layout: '' } })
}
/** The body of a module with a system clock, a clock from a pin and two inputs. */
const check = (body) => {
  const { warnings } = report(
    `module part (input wire clk, a, b, sck, output wire out);\n${body}\nendmodule\n`,
  ).report
  return warnings.map(({ name, clock, block, at, message }) => {
    assert.equal(at.path, 'fabric/part.v')
    return [name, clock, block, at.line, message]
  })
}
const short = (body) => check(body).map(([name, clock, block, line]) => [name, clock, block, line])

test('an input that several registers read is found, with its line', () => {
  const found = check(`  reg [3:0] count = 0;
  always @(posedge clk)
    if (a) count <= count + 1;
  assign out = count[3];`)
  assert.deepEqual(found, [
    [
      'a',
      'clk',
      'sync',
      4,
      '`a` comes from a pin and can change at any time. 4 register bits read it and may not agree. Pass it through a `sync` block first',
    ],
  ])
  const { text } = report(
    `module part (input wire clk, a, b, sck, output reg out = 0, output reg two = 0);
  always @(posedge clk) begin out <= a; two <= !a; end
endmodule
`,
  )
  assert.match(text, /Check these signals\n  fabric\/part\.v:2:\d+: warning: `a` comes from a pin/)
})

test('an input is found when the clock comes from its own pin', () => {
  const lights = base.indexOf('[env.prototype.fabric.cores.lights]')
  assert.ok(lights > 0)
  const { warnings } = report(
    `module part (input wire clk, a, b, sck, output wire out);
  reg [3:0] count = 0;
  always @(posedge clk) if (a) count <= count + 1;
  assign out = count[3];
endmodule
`,
    undefined,
    undefined,
    base.slice(0, lights),
  ).report
  assert.deepEqual(
    warnings.map(({ name, clock, at }) => [name, clock, at.line]),
    [['a', 'clk', 3]],
  )
})

test('inputs that are read safely stay quiet', () => {
  // Two registers, one alone, only wires, or read when the clock's own signal says so.
  assert.deepEqual(
    short(`  reg [1:0] sync = 0;
  reg [3:0] count = 0;
  reg [7:0] word = 0;
  reg once = 0;
  always @(posedge clk) begin
    sync <= {sync[0], a};
    once <= b;
    if (sync[1]) begin
      count <= count + 1;
      word <= {word[6:0], b};
    end
  end
  assign out = count[3] ^ word[7] ^ once ^ b;`),
    [],
  )
  // What comes with its own clock is on time.
  assert.deepEqual(
    short(`  reg [7:0] word = 0, more = 0;
  always @(posedge sck) begin word <= {word[6:0], a}; more <= {more[6:0], a}; end
  assign out = word[7] ^ more[7];`),
    [],
  )
})

test('one bit between two clocks needs two registers and nothing else', () => {
  const crossing = (middle, use = 'sync[1]') =>
    short(`  reg flag = 0, extra = 0;
  reg [1:0] sync = 0;
  reg [3:0] count = 0;
  always @(posedge sck) begin flag <= a; extra <= b; end
  always @(posedge clk) begin
    ${middle}
    if (${use}) count <= count + 1;
  end
  assign out = count[3];`)
  assert.deepEqual(crossing('sync <= {sync[0], flag};'), [])
  assert.deepEqual(crossing('if (count == 9) sync <= 0; else sync <= {sync[0], flag};'), [])
  // With nothing in between, all of the counter reads it.
  assert.deepEqual(crossing('', 'flag'), [['flag', 'clk', 'sync', 8]])
  // One register is not enough.
  assert.deepEqual(crossing('sync[0] <= flag;', 'sync[0]'), [['flag', 'clk', 'sync', 7]])
  // Logic on the way can glitch.
  assert.deepEqual(
    crossing('sync <= {sync[0], flag & extra};').map(([name]) => name),
    ['flag', 'extra'],
  )
})

test('several bits need a handshake, a gray count or a fifo', () => {
  const crossing = (source, sink) =>
    short(`  reg [3:0] count = 0, there = 0, last = 0, data = 0;
  reg request = 0;
  reg [2:0] sync = 0;
  wire [3:0] next = count + 1;
  always @(posedge sck) begin count <= next; ${source} request <= a; end
  always @(posedge clk) begin sync <= {sync[1:0], request}; ${sink} end
  assign out = ^last ^ ^data;`)
  assert.deepEqual(crossing('', 'there <= count; last <= there;'), [
    ['count', 'clk', 'handshake', 7],
  ])
  for (const gray of ['next ^ (next >> 1)', "next ^ {1'b0, next[3:1]}"])
    assert.deepEqual(crossing(`data <= ${gray};`, 'there <= data; last <= there;'), [])
  // Held still until a signal that crossed says so.
  assert.deepEqual(crossing('', 'if (sync[2] ^ sync[1]) last <= count;'), [])
  // The user takes care of it.
  assert.deepEqual(
    short(`  reg [3:0] count = 0;
  (* async_reg = "true" *) reg [3:0] there = 0;
  always @(posedge sck) count <= count + 1;
  always @(posedge clk) there <= count;
  assign out = ^there;`),
    [],
  )
})

test('a crossing in a module inside is found once, by the names there', () => {
  const { warnings } = report(`module half (input wire clk, input wire go, output reg [3:0] n = 0);
  always @(posedge clk)
    if (go)
      n <= n + 1;
endmodule
module part (input wire clk, a, b, sck, output wire out);
  reg start = 0;
  wire [3:0] x, y;
  always @(posedge sck) start <= a;
  half one (.clk(clk), .go(start), .n(x));
  half two (.clk(clk), .go(start), .n(y));
  assign out = ^x ^ ^y;
endmodule
`).report
  assert.equal(warnings.length, 1)
  assert.equal(warnings[0].module, 'half')
  assert.equal(warnings[0].at.line, 3)
  assert.match(
    warnings[0].message,
    /^`go` changes with `sck`, but 4 register bits read it with `clk`/,
  )
})

test('the ready-made blocks stay quiet', () => {
  const folder = '../crates/weirdo-core/src/blocks/'
  const blocks = Object.fromEntries(
    readdirSync(folder).map((name) => [
      name.replace('.sv', ''),
      readFileSync(folder + name, 'utf8'),
    ]),
  )
  assert.equal(Object.keys(blocks).length, 12)
  const uses = `  logic a_here, rst, rise, fall, held, second, seen, r1, v1, r2, v2, r3, v3, r4, got, r5, done, tx, spi_clk, mosi;
  logic [7:0] n = 0, d1, d2, d3, d4, d5;
  logic [3:0] level;
  logic flag = 0;
  always_ff @(posedge sck) begin n <= n + 1; flag <= a; end
  sync u0 (.clk, .in(a), .out(a_here));
  reset_sync u1 (.clk, .reset(b), .rst);
  edge_detect u2 (.clk, .in(a_here), .rise, .fall);
  debounce #(.CLOCKS(50)) u3 (.clk, .in(b), .out(held));
  tick #(.CLOCKS(50)) u4 (.clk, .tick(second));
  pulse_sync u5 (.in_clk(sck), .in(flag), .out_clk(clk), .out(seen));
  handshake u6 (.in_clk(sck), .in_valid(flag), .in_ready(r1), .in_data(n), .out_clk(clk), .out_valid(v1), .out_data(d1));
  async_fifo u7 (.in_clk(sck), .in_valid(flag), .in_ready(r2), .in_data(n), .out_clk(clk), .out_valid(v2), .out_ready(second), .out_data(d2));
  fifo u8 (.clk, .in_valid(v1), .in_ready(r3), .in_data(d1), .out_valid(v3), .out_ready(rise), .out_data(d3), .level);
  uart_tx #(.CLOCKS(20)) u9 (.clk, .valid(v3), .ready(r4), .data(d3), .tx);
  uart_rx #(.CLOCKS(20)) u10 (.clk, .rx(a), .valid(got), .data(d4));
  spi_master u11 (.clk, .valid(got), .ready(r5), .data(d4), .done, .answer(d5), .sck(spi_clk), .mosi, .miso(b));
  logic [7:0] kept = 0;
  always_ff @(posedge clk) if (rst) kept <= 0; else kept <= kept + ^{d5, d2, level, fall, held, seen, done, r3, r4, r5, v2};
  assign out = ^{kept, tx, spi_clk, mosi};`
  const { warnings } = report(
    Object.values(blocks).join('\n') +
      `\nmodule part (input wire clk, a, b, sck, output wire out);\n${uses}\nendmodule\n`,
    undefined,
    'fabric/part.sv',
  ).report
  assert.deepEqual(
    warnings.map(({ message }) => message),
    [],
  )
})

const syncText = readFileSync('../crates/weirdo-core/src/blocks/sync.sv', 'utf8')
/** The text after the editor's fix for its only warning. */
function fixed(verilog) {
  const { warnings } = report(verilog).report
  assert.equal(warnings.length, 1)
  const [{ at, name }] = warnings
  const changes = synchronize(at.path, verilog, at.line, name)
  return (
    changes &&
    changes
      .toSorted((a, b) => b.from - a.from)
      .reduce(
        (text, { from, to, text: put }) => text.slice(0, from) + put + text.slice(to),
        verilog,
      )
  )
}

test('the fix passes a signal through a sync block', () => {
  const button = `module part (input wire clk, a, b, sck, output wire out);
  reg [3:0] count = 0, more = 0;
  // Counts while the button is down.
  always @(posedge clk)
    if (a) begin
      case (count)
        9: count <= 0;
        default: count <= count + 1;
      endcase
    end else count <= 0;
  always @(posedge clk) if (!a) more <= more + 1;
  assign out = count[3] ^ more[3] ^ a;
endmodule
`
  const text = fixed(button)
  assert.equal(
    text,
    button
      .replace('if (a)', 'if (a_synced)')
      .replace('if (!a)', 'if (!a_synced)')
      .replace(
        '  // Counts',
        '  wire a_synced;\n  sync sync_a (.clk(clk), .in(a), .out(a_synced));\n  // Counts',
      ),
  )
  assert.deepEqual(report(text + syncText, undefined, 'fabric/part.sv').report.warnings, [])

  // Only the registers on that clock change.
  const flag = `module part (input wire clk, a, b, sck, output wire out);
  reg flag = 0;
  reg [3:0] count = 0;
  always @(posedge sck) flag <= a ^ flag;
  always @(posedge clk) if (flag) count <= count + 1;
  assign out = count[3];
endmodule
`
  const next = fixed(flag)
  assert.match(next, /flag <= a \^ flag;\n  wire flag_synced;/)
  assert.match(next, /if \(flag_synced\)/)

  // Several bits need another block.
  assert.equal(
    fixed(`module part (input wire clk, a, b, sck, output wire out);
  reg [3:0] count = 0, there = 0;
  always @(posedge sck) count <= count + 1;
  always @(posedge clk) there <= count;
  assign out = ^there;
endmodule
`),
    undefined,
  )
})

test('completion offers the blocks that a project does not have', () => {
  const sync = block('sync', syncText)
  assert.match(sync.summary, /^[A-Z].*\.$/)
  const text = 'module part (input wire clk);\n  sy\nendmodule\n'
  const offered = (files) =>
    suggestions(files, 'fabric/part.v', text.indexOf('sy') + 2, [sync]).filter(
      ({ name }) => name === 'sync',
    )
  const [found] = offered({ 'fabric/part.v': text })
  assert.equal(found.block, sync)
  assert.match(found.snippet, /^sync .*\.clk\(/s)
  const [own, ...others] = offered({ 'fabric/part.v': text, 'fabric/sync.sv': syncText })
  assert.equal(own.block, undefined)
  assert.deepEqual(others, [])
})
