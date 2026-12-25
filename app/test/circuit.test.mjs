import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import {
  columns,
  padsAt,
  partsOf,
  recorded,
  rows,
  slowest,
  split,
  tileAt,
} from '../src/circuit/chip.ts'
import { constant, graph } from '../src/circuit/graph.ts'
import { lineSpare, Spare, spareText } from '../src/circuit/spare.ts'

const port = (name, direction, bits) => ({ name, direction, bits })
const module = (id, rest) => ({ id, name: id, at: null, ports: [], cells: [], nets: [], ...rest })

test('constants read like the Verilog', () => {
  assert.equal(constant([...'0000']), '0')
  assert.equal(constant([...'1100']), '3')
  assert.equal(constant([...'xx']), 'x')
  assert.equal(constant([...'x1']), "2'b1x")
  assert.equal(constant([...'000000000001']), "12'h800")
})

test('a module becomes gates, registers and named wires without its clock', () => {
  const inside = module('part', { ports: [port('in', 'input', [2, 3]), port('q', 'output', [4])] })
  const top = module('top', {
    ports: [port('clk', 'input', [1]), port('led', 'output', [10]), port('spare', 'input', [20])],
    nets: [
      { name: 'clk', bits: [1], at: null },
      { name: 'count', bits: [5, 6, 7], at: null },
    ],
    cells: [
      {
        name: '$dff',
        type: '$dff',
        at: { path: 'fabric/top.v', line: 4, column: 3 },
        ports: [
          port('CLK', 'input', [1]),
          port('D', 'input', [8, 9, '0']),
          port('Q', 'output', [5, 6, 7]),
        ],
      },
      {
        name: '$not',
        type: '$not',
        at: null,
        ports: [port('A', 'input', [5, 6]), port('Y', 'output', [8, 9])],
      },
      {
        name: 'lane',
        type: 'part',
        at: null,
        ports: [port('in', null, [6, 7]), port('q', null, [10])],
      },
    ],
  })
  const { parts, wires } = graph(top, [top, inside])
  const find = (shape) => parts.find((part) => part.shape === shape)
  assert.deepEqual(
    parts.map((part) => part.shape),
    ['port', 'register', 'not', 'box', 'join', 'constant'],
  )
  assert.equal(find('register').title, 'Register, 3 bits')
  assert.equal(find('register').label, 'count')
  assert.equal(find('box').opens, 'part')
  assert.equal(find('port').title, 'Output led')
  // {1'b0, ~count[1:0]}
  assert.equal(find('join').title, 'Join [2] [1:0]')
  const between = (from, to) =>
    wires.find((w) => w.from.startsWith(from.id + '/') && w.to.startsWith(to.id + '/'))
  assert.equal(between(find('register'), find('not')).label, 'count[1:0]')
  assert.equal(between(find('register'), find('box')).label, 'count[2:1]')
  assert.equal(between(find('join'), find('register')).bits, 3)
  const pins = new Set(parts.flatMap((part) => part.pins.map((pin) => pin.id)))
  for (const { from, to } of wires) assert.ok(pins.has(from) && pins.has(to))
})

test('registers show what is active low, and clocks that are also signals are drawn', () => {
  const top = module('top', {
    ports: [port('clk', 'input', [1]), port('slow', 'output', [4])],
    nets: [{ name: 'clk', bits: [1], at: null }],
    cells: [
      {
        name: '$dff',
        type: '$adff',
        at: null,
        parameters: { CLK_POLARITY: false, ARST_POLARITY: false },
        ports: [
          port('CLK', 'input', [1]),
          port('ARST', 'input', [2]),
          port('D', 'input', [3]),
          port('Q', 'output', [4]),
        ],
      },
      {
        name: '$latch',
        type: '$dlatch',
        at: null,
        parameters: { EN_POLARITY: true },
        ports: [port('EN', 'input', [1]), port('D', 'input', [4]), port('Q', 'output', [5])],
      },
      {
        name: '$next',
        type: '$dff',
        at: null,
        parameters: { CLK_POLARITY: true },
        ports: [port('CLK', 'input', [4]), port('D', 'input', [5]), port('Q', 'output', [3])],
      },
    ],
  })
  const { parts, wires } = graph(top, [top])
  const [falling, latch, rising] = parts.filter((part) => part.shape === 'register')
  assert.equal(falling.edge, 'falling')
  assert.match(falling.title, /on the falling edge$/)
  assert.deepEqual(
    falling.pins.map(({ label, low }) => [label, !!low]),
    [
      ['', false],
      ['arst', true],
      [undefined, false],
    ],
  )
  assert.equal(latch.edge, undefined)
  assert.deepEqual(latch.pins[1].label, 'en')
  assert.equal(rising.edge, 'rising')
  const into = (id) => wires.find((wire) => wire.to === id)?.from
  // The clock opens the latch, and the divided clock leaves the module.
  assert.equal(into(latch.pins[1].id), 'in clk/0')
  assert.equal(into('out slow/0'), falling.pins.at(-1).id)
})

const cell = (signal, rest) => ({ x: 1, y: 1, z: 0, kind: 'logic', signal, helps: null, ...rest })

test('the parts of a circuit get colors with the largest first', () => {
  assert.deepEqual(split('part.half.count[3]'), { inside: 'part.half', name: 'count', bit: 3 })
  const two = partsOf([
    cell('lamp.on'),
    cell('part.count[0]'),
    cell(null, { helps: 'part.half.count[1]' }),
    cell(null, { helps: 'IO7 part.out' }),
    cell('bus_ready'),
    cell('IO7 part.out', { kind: 'pin' }),
  ])
  assert.deepEqual(two.parts, [
    { name: 'part', cells: 3 },
    { name: 'lamp', cells: 1 },
    { name: 'processor bus', cells: 1 },
  ])
  assert.deepEqual(two.of, [1, 0, 0, 0, 2, -1])
  // A circuit alone is shown by its modules, and only the largest get a color.
  const one = partsOf(['a', 'a', 'b', 'c', 'd', 'e'].map((name) => cell(`part.${name}.count`)))
  assert.deepEqual(one.of, [0, 0, 1, 2, 3, -1])
  assert.equal(one.others, 1)
})

test('the chip has the tiles of the vendor data, and their pads', async () => {
  const data = new URL('../../crates/weird-agrv2k/data/chipdb/wires.csv', import.meta.url)
  const own = {
    alta_pllve: 'PLL',
    alta_adc: 'ADC',
    alta_cmp: 'CMP',
    alta_dac: 'DAC',
    // Only a clock of the processor's side.
    alta_mipi_clk: undefined,
  }
  const kinds = {
    LogicTILE: 'logic',
    BramTILE: 'RAM',
    RogicTILE: 'wires',
    IOTILE: 'pins',
    UFMTILE: 'processor',
    ClkdisTILE: 'CLK',
  }
  const tiles = new Map()
  const pads = new Map()
  for (const line of (await readFile(data, 'utf8')).trim().split(/\r?\n/).slice(1)) {
    const [, , , tile, x, y, resource] = line.split(',')
    const at = x + ',' + y
    const part = resource.replace(/\d+$/, '')
    if (part in own) tiles.set(at, own[part])
    else if (!tiles.has(at)) tiles.set(at, kinds[tile])
    if (part === 'alta_io') pads.set(at, (pads.get(at) ?? 0) + 1)
  }
  assert.equal([...tiles.values()].filter((kind) => kind === 'logic').length, 132)
  for (let x = 0; x < columns + 2; x++)
    for (let y = 0; y < rows + 2; y++) {
      const at = x + ',' + y
      assert.equal(tileAt(x, y), tiles.get(at), at)
      assert.equal(padsAt(x, y), pads.get(at) ?? 0, at)
    }
})

test('the slowest path', () => {
  const to = (cell, slack) => ({ cell, ns: 1, slack })
  const chip = {
    cells: [],
    wires: [
      { from: 0, to: [to(1, 2), to(2, 9)] },
      { from: 1, to: [to(3, 2.001), to(4, null)] },
    ],
  }
  const { least, cells, branches } = slowest(chip)
  assert.equal(least, 2)
  assert.deepEqual([...cells], [0, 1, 3])
  assert.deepEqual(branches, [
    { wire: 0, branch: 0 },
    { wire: 1, branch: 0 },
  ])
})

test('a place on the chip finds its bit in the waves', () => {
  const nets = [{ name: 'count', bits: [2, 3, 4], range: '[2:0]', at: null }]
  const report = {
    modules: [
      module('top', { cells: [{ name: 'core_part', type: 'part', at: null, ports: [] }] }),
      module('part', { nets }),
    ],
    chip: { cells: [cell('part.count[2]'), cell('part.count[0]'), cell('part.gone'), cell(null)] },
  }
  const count = { name: 'count[2:0]', path: 'tb.dut.count', width: 3, kind: 'reg' }
  const instances = new Map([
    ['tb', { path: 'tb', module: 'tb', signals: new Map() }],
    ['tb.dut', { path: 'tb.dut', module: 'part', signals: new Map([['count', count]]) }],
  ])
  const found = recorded(report, { instances })
  assert.deepEqual(
    found.map((own) => own?.at),
    [0, 2, undefined, undefined],
  )
})

test('each line that sets a signal shows the time that it has to spare', () => {
  const text = `module part (input wire clk, output wire out);
  reg [3:0] count = 0, total;
  wire late = count <= total;
  always @(posedge clk) begin
    count[2:0] <= count + 1;
    if (count == 3) total <= 0;
  end
  assign out = late;
endmodule
module other (input wire count);
endmodule
`
  const signals = [
    { module: 'part', name: 'count', slack: 3.25 },
    { module: 'part', name: 'total', slack: -1.5 },
    { module: 'part', name: 'late', slack: 30 },
  ]
  const lines = lineSpare('fabric/part.v', text, signals).filter(({ line }) => line > 2)
  assert.deepEqual(lines, [
    { line: 3, name: 'late', ns: 30 },
    { line: 5, name: 'count', ns: 3.25 },
    { line: 6, name: 'total', ns: -1.5 },
  ])
  const spare = new Spare()
  spare.set({ signals, period: 50 })
  // Without being asked, only what has little time left.
  assert.deepEqual(
    spare.lines('fabric/part.v', text).flatMap(({ line }) => (line > 2 ? line : [])),
    [5, 6],
  )
  assert.equal(spareText(3.25), '3.3 ns to spare')
  assert.equal(spareText(-1.5), '1.5 ns too slow')
})
