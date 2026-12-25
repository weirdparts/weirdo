import { test } from 'node:test'
import assert from 'node:assert/strict'
import { partsOf, recorded, routeTo, slowest, split } from '../src/circuit/chip.ts'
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

const cell = (signal, rest) => ({ x: 1, y: 1, z: 0, kind: 'logic', signal, helps: null, ...rest })

test('the parts of a circuit get colors with the largest first', () => {
  assert.deepEqual(split('part.half.count[3]'), { inside: 'part.half', name: 'count', bit: 3 })
  const two = partsOf([
    cell('lamp.on'),
    cell('part.count[0]'),
    cell(null, { helps: 'part.half.count[1]' }),
    cell('bus_ready'),
    cell('IO7 part.out', { kind: 'pin' }),
  ])
  assert.deepEqual(two.parts, [
    { name: 'part', cells: 2 },
    { name: 'lamp', cells: 1 },
    { name: 'processor bus', cells: 1 },
  ])
  assert.deepEqual(two.of, [1, 0, 0, 2, -1])
  // A circuit alone is shown by its modules, and only the largest get a color.
  const one = partsOf(['a', 'a', 'b', 'c', 'd', 'e'].map((name) => cell(`part.${name}.count`)))
  assert.deepEqual(one.of, [0, 0, 1, 2, 3, -1])
  assert.equal(one.others, 1)
})

test('the slowest path and the way to one end of a wire', () => {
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
  const route = [
    [1, 1, 5, 1],
    [5, 1, 5, 4],
    [5, 1, 9, 1],
  ]
  assert.deepEqual(routeTo(route, { x: 1, y: 1 }, { x: 5, y: 4 }), route.slice(0, 2))
  assert.deepEqual(routeTo(route, { x: 1, y: 1 }, { x: 7, y: 7 }), [])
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
