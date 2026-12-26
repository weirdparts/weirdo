import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { gunzipSync } from 'node:zlib'
import { waves as recorded } from '../src/capture/record.ts'
import { read, unpack } from '../src/fabric/wasi.ts'
import { decode, itemAt, itemText, linesOf, suggest, valueText } from '../src/simulation/decode.ts'
import { simulate } from '../src/simulation/icarus.ts'
import { gather } from '../src/simulation/testbench.ts'
import { parse } from '../src/simulation/vcd.ts'
import { wireDecoders } from '../src/pioc/program.ts'
import { simulateBundled } from './program.mjs'

const pack = unpack(gunzipSync(await readFile('../toolchains/icarus/icarus.pack')))
const tools = Object.fromEntries(
  ['ivlpp', 'ivl', 'vvp'].map((name) => [name, new WebAssembly.Module(read(pack, name + '.wasm'))]),
)
function run(text) {
  const output = []
  const files = { 'fabric/bus_tb.v': '`timescale 1ns/1ps\n' + text }
  const { stopped, waves } = simulate(tools, gather(files, 'fabric/bus_tb.v'), (line) =>
    output.push(line),
  )
  assert.equal(stopped, undefined, output.join('\n'))
  return parse(waves)
}
const signals = (waves) => new Map(linesOf(waves.scopes).map((signal) => [signal.path, signal]))
/** Decode with what the names suggest. */
function bus(waves, selected, change) {
  const lines = linesOf(waves.scopes)
  const settings = { ...suggest(waves, lines, selected, []), ...change }
  return { settings, ...decode(waves, signals(waves), { id: 1, ...settings }) }
}
const texts = ({ items }, radix = 'Hex') => items.map((item) => itemText(item, radix))

const send = `
  task send(input [7:0] value);
    integer i;
    begin
      tx = 0; #BIT;
      for (i = 0; i < 8; i = i + 1) begin tx = value[i]; #BIT; end
      tx = 1; #BIT;
    end
  endtask`

test('a UART is measured and read as text', () => {
  const waves = run(`module bus_tb;
  localparam BIT = 8680.6;
  reg tx = 1, busy = 0;
  ${send}
  initial begin
    #20000; send("H"); send("i"); send("\\n"); #30000; send(8'h80);
    #30000; tx = 0; #200000; tx = 1; #30000 $finish;
  end
endmodule`)
  const { settings, lanes, rate } = bus(waves)
  assert.deepEqual(settings, {
    kind: 'uart',
    data: 'bus_tb.tx',
    baud: 0,
    bits: 8,
    parity: 'none',
  })
  assert.ok(Math.abs(rate - 115200) < 120, String(rate))
  assert.equal(lanes[0].name, 'tx')
  assert.deepEqual(texts(lanes[0], 'ASCII'), ['H', 'i', '\\n', '80', 'break'])
  const [first] = lanes[0].items
  assert.ok(Math.abs(first.from * waves.unit - 20000e6) < 1e6)
  assert.equal(itemAt(lanes[0].items, first.from), 0)
  assert.equal(itemAt(lanes[0].items, first.from - 1), -1)
  // At another speed, the bytes make no sense.
  assert.ok(bus(waves, undefined, { baud: 230400 }).lanes[0].items.some((item) => item.bad))
})

test('the bit of a UART is found when no bit is alone', () => {
  const waves = run(`module bus_tb;
  localparam BIT = 100;
  reg tx = 1;
  ${send}
  initial begin #500; send(8'h66); send(8'h66); #2000 $finish; end
endmodule`)
  const { lanes, rate } = bus(waves)
  assert.equal(Math.round(rate), 1e7)
  assert.deepEqual(texts(lanes[0]), ['66', '66'])
})

test('a UART checks its parity', () => {
  const waves = run(`module bus_tb;
  reg rx = 1;
  integer i;
  task send(input [10:0] frame);
    for (i = 0; i < 11; i = i + 1) begin rx = frame[i]; #100; end
  endtask
  initial begin
    #500 send({1'b1, 1'b0, 8'h55, 1'b0}); send({1'b1, 1'b1, 8'h55, 1'b0});
    #500 $finish;
  end
endmodule`)
  assert.deepEqual(texts(bus(waves, undefined, { parity: 'even' }).lanes[0]), [
    '55',
    '55 wrong parity',
  ])
})

const spi = (mode) => `module bus_tb;
  localparam CPOL = ${mode >> 1}, CPHA = ${mode & 1};
  reg sclk = CPOL, cs_n = 1, mosi = 0;
  reg [7:0] back = 8'ha5;
  reg miso = 1'bz;
  integer i;
  task word(input [7:0] value, input integer count);
    for (i = 7; i > 7 - count; i = i - 1) begin
      if (CPHA) sclk = !CPOL;
      mosi = value[i]; miso = back[i]; #50;
      if (CPHA) sclk = CPOL; else sclk = !CPOL;
      #50;
      if (!CPHA) sclk = CPOL;
    end
  endtask
  initial begin
    #1000 cs_n = 0; #50 word(8'h9f, 8); word(8'h00, 8); #50 cs_n = 1; miso = 1'bz;
    #1000 cs_n = 0; #50 word(8'hf0, 3); #50 cs_n = 1; #1000 $finish;
  end
endmodule`

test('SPI is read in both directions in each mode', () => {
  for (const mode of [0, 1, 2, 3]) {
    const waves = run(spi(mode))
    const { settings, lanes, rate } = bus(waves)
    assert.equal(settings.kind, 'spi')
    assert.equal(settings.select, 'bus_tb.cs_n')
    assert.equal(settings.mode, mode & 2 ? 3 : 0)
    const own = mode === settings.mode ? lanes : bus(waves, undefined, { mode }).lanes
    assert.deepEqual(
      own.map(({ name }) => name),
      ['mosi', 'miso'],
    )
    assert.deepEqual(texts(own[0]), ['9f', '00', '7 only 3 bits'], 'mode ' + mode)
    assert.deepEqual(texts(own[1]), ['a5', 'a5', '5 only 3 bits'], 'mode ' + mode)
    assert.ok(Math.abs(rate - 1e7) < 1e4)
  }
  // Without a select line, a pause ends a word.
  const { lanes } = bus(run(spi(0)), undefined, { select: '', order: 'lsb' })
  assert.deepEqual(texts(lanes[0]), ['f9', '00'])
})

const i2c = `module bus_tb;
  tri1 scl, sda;
  reg scl_low = 0, sda_low = 0;
  assign scl = scl_low ? 1'b0 : 1'bz;
  assign sda = sda_low ? 1'b0 : 1'bz;
  integer i;
  task start; begin
    sda_low = 0; #2500 scl_low = 0; #2500 sda_low = 1; #2500 scl_low = 1;
  end endtask
  task stop; begin
    #1000 sda_low = 1; #1500 scl_low = 0; #2500 sda_low = 0; #5000;
  end endtask
  task send(input [8:0] frame);
    for (i = 8; i >= 0; i = i - 1) begin
      #1000 sda_low = !frame[i]; #1500 scl_low = 0; #5000 scl_low = 1; #2500;
    end
  endtask
  initial begin
    #10000 start; send({8'ha0, 1'b0}); send({8'h10, 1'b0});
    start; send({8'ha1, 1'b0}); send({8'h3c, 1'b0}); send({8'h7e, 1'b1}); stop;
    start; send({8'h46, 1'b1}); stop; #10000 $finish;
  end
endmodule`

test('I2C shows its addresses, bytes and who did not answer', () => {
  const { settings, lanes, rate } = bus(run(i2c))
  assert.deepEqual(settings, { kind: 'i2c', clock: 'bus_tb.scl', data: 'bus_tb.sda' })
  assert.deepEqual(texts(lanes[0]), [
    'Start',
    '50 write',
    '10',
    'Start',
    '50 read',
    '3c',
    '7e',
    'Stop',
    'Start',
    '23 write, no answer',
    'Stop',
  ])
  assert.deepEqual(lanes[0].items.filter((item) => item.bad).length, 1)
  assert.ok(Math.abs(rate - 1e5) < 1e3)
  for (const [i, { from, to }] of lanes[0].items.entries())
    assert.ok(to > from && (!i || from >= lanes[0].items[i - 1].to - 2500e3), String(i))
})

test('a capture from the board is decoded too', () => {
  // 115,200 baud at 20 MHz, with a sample every microsecond and every two.
  const text = 'It works!'
  const level = (time) => {
    const bit = Math.floor((time - 20.3) / (1e6 / 115200))
    const c = text.charCodeAt(Math.floor(bit / 10))
    if (bit < 0 || Number.isNaN(c)) return 1
    return bit % 10 === 0 ? 0 : bit % 10 === 9 ? 1 : (c >> ((bit % 10) - 1)) & 1
  }
  for (const [every, whole] of [
    [20, 'It wo'],
    [40, text],
  ]) {
    const samples = Array.from({ length: 512 }, (_, n) => level((n * every) / 20))
    const { lanes, rate } = bus(recorded(20e6, [{ name: 'uart.tx', width: 1 }], samples, every))
    assert.equal(texts(lanes[0], 'ASCII').join('').replaceAll('␣', ' '), whole)
    assert.ok(Math.abs(rate / 115200 - 1) < 0.02, String(rate))
  }
})

test('the suggested signals are beside the selected one and not decoded yet', () => {
  const vars = (names) => names.map((name) => `$var wire 1 ${name} ${name} $end`).join('\n')
  const waves = parse(
    new TextEncoder().encode(`$scope module tb $end
$scope module a $end
${vars(['scl_in', 'sda_in', 'tx_o', 'class'])}
$upscope $end
$scope module b $end
${vars(['uart_tx', 'uart_rx', 'reset'])}
$upscope $end
$upscope $end
$enddefinitions $end
#0
`),
  )
  const lines = linesOf(waves.scopes)
  const pick = (...args) => suggest(waves, lines, ...args)
  assert.equal(pick(undefined, []).data, 'tb.a.sda_in')
  assert.equal(pick('tb.b.uart_rx', []).data, 'tb.b.uart_rx')
  assert.equal(pick('tb.b.reset', [], 'uart').data, 'tb.b.uart_tx')
  assert.equal(
    pick('tb.b.reset', [{ kind: 'uart', data: 'tb.b.uart_tx' }], 'uart').data,
    'tb.b.uart_rx',
  )
  assert.deepEqual(pick(undefined, [], 'spi'), {
    kind: 'spi',
    clock: '',
    mosi: '',
    miso: '',
    select: '',
    mode: 0,
    bits: 8,
    order: 'msb',
  })
})

test('values read in each format', () => {
  assert.equal(valueText(10, 8, 'ASCII'), '\\n')
  assert.equal(valueText(1, 8, 'ASCII'), '01')
  assert.equal(valueText(5, 7, 'Hex'), '05')
  assert.equal(valueText(200, 8, 'Signed'), '-56')
  assert.equal(valueText(5, 8, 'Binary'), '00000101')
})

/** What the devices of a PIOC program make the waves show. */
function devices(run) {
  const settings = wireDecoders(run.wires, run.program)
  const found = settings.map((own) => decode(run.waves, signals(run.waves), { id: 1, ...own }))
  return found.map((each) => ({ rate: each.rate, ...each.lanes[0] }))
}
test('addressable LEDs show their colors', () => {
  const send = (count, load) => [
    ...[load, `set R0 ${count}`, 'set R2 56', 'set R5 5', 'set R3 data.high', 'set R4 data.low'],
    ...['send 1', 'expect 0'],
  ]
  const run = simulateBundled('ws2812.asm', 'IO0 leds 2', ...send(6, 'load #ff0000 #0a141e'))
  const [strip] = devices(run)
  assert.deepEqual(texts(strip), ['#ff0000', '#0a141e', '2 LEDs'])
  assert.deepEqual(
    strip.items.map((item) => item.color),
    ['#ff0000', '#0a141e', undefined],
  )
  assert.ok(strip.items.every((item) => !item.bad))
  assert.equal(Math.round(strip.rate / 1000), 857)
  // The last LED doesn't get all of its bits.
  const short = simulateBundled('ws2812.asm', ...send(4, 'load #ff0000 1'))
  const settings = { id: 1, kind: 'leds', data: short.program + '.IO0' }
  const [lane] = decode(short.waves, signals(short.waves), settings).lanes
  assert.deepEqual(
    lane.items.map((item) => [itemText(item, 'Hex'), !!item.bad]),
    [
      ['#ff0000', false],
      ['01 only 8 bits', true],
      ['1 LED', false],
    ],
  )
})
test('a 1-Wire thermometer is read', () => {
  const command = (...bytes) => [
    'set R0 ' + bytes.length,
    ...bytes.map((byte, n) => `set R${n + 1} ${byte}`),
    'send 2',
    'expect 0',
  ]
  const reset = ['send 1', 'expect 0']
  const run = simulateBundled(
    'onewire.asm',
    'IO0 ds18b20 -10.5',
    ...reset,
    ...command(0xcc, 0x44),
    'wait 750ms',
    ...reset,
    ...command(0xcc, 0xbe),
    'set R0 9',
    'send 3',
    'expect 0',
    'send 1',
  )
  const [bus] = devices(run)
  assert.ok(bus.items.every((item) => !item.bad))
  assert.deepEqual(texts(bus), [
    ...['Reset', 'Device', 'cc skip ROM', '44 measure'],
    ...['Reset', 'Device', 'cc skip ROM', 'be read scratchpad'],
    ...['58', 'ff', '4b', '46', '7f', 'ff', '0c', '10', 'f9 -10.5 °C'],
  ])
  // No device answers when there is none.
  const alone = simulateBundled('onewire.asm', 'IO0 up', 'send 1', 'expect 2')
  const settings = { id: 1, kind: 'onewire', data: alone.program + '.IO0' }
  const [lane] = decode(alone.waves, signals(alone.waves), settings).lanes
  assert.deepEqual(texts(lane), ['Reset', 'No device'])
})
test('a remote control is read from a receiver and from the light', () => {
  const receiver = simulateBundled('nec_rx.asm', 'IO0 nec 4 0x45', 'wait 30ms', 'IO0 nec repeat')
  const frame = ['Start', '04 address', '45 command']
  assert.deepEqual(texts(devices(receiver)[0]), [...frame, 'Repeat'])
  const bytes = ['set R0 0x34', 'set R1 0x12', 'set R2 0x45', 'set R3 0xba']
  const sender = simulateBundled('nec_tx.asm', ...bytes, 'send 1', 'expect')
  const settings = { id: 1, kind: 'nec', data: sender.program + '.IO0' }
  const [light] = decode(sender.waves, signals(sender.waves), settings).lanes
  assert.deepEqual(texts(light), ['Start', '1234 address', '45 command'])
})
