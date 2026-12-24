import { test } from 'node:test'
import assert from 'node:assert/strict'
import { constant, graph } from '../src/circuit/graph.ts'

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
