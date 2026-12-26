import assert from 'node:assert/strict'
import test from 'node:test'
import { Link } from '../src/link.ts'
import { encode, hash, Live, mismatch, valueOf } from '../src/pioc/live.ts'
import { liveBoard } from './live.mjs'

const half = { name: 'HALF_US', kind: 'u16', index: 0, bytes: 2, start: [244, 1], written: false }
const count = { name: 'COUNT', kind: 'u8', index: 2, bytes: 1, start: [0], written: true }
const color = {
  name: 'color',
  number: 1,
  index: 27,
  arguments: ['red', 'green', 'blue'].map((name) => ({ name, kind: 'u8', bytes: 1 })),
  returns: 'u16',
}
const wave = (code, shared = [half, count], commands = [], queues = []) => ({
  name: 'wave',
  path: 'src/wave.rs',
  lines: [1, 9],
  code,
  shared,
  commands,
  queues,
})
const words = (n) => Array.from({ length: n }, (_, i) => 0x1000 + i)

function connect(board, known = []) {
  const link = new Link(async (text) => {
    const answer = board.answer(text)
    // The program's own output comes in between.
    link.receive(new TextEncoder().encode('hi' + answer))
  })
  const kept = []
  const live = new Live(
    (request) => link.ask('live', request),
    known,
    (all) => kept.push(all),
  )
  return { live, kept }
}

test('a changed program replaces the one on the board', async () => {
  const board = liveBoard({
    run: (_, registers) => registers.splice(0, 3, 244, 1, 0),
  })
  const first = wave(words(30))
  first.code.forEach((word, n) => (board.memory[n] = word))
  board.registers.splice(0, 3, 100, 0, 9)
  const { live, kept } = connect(board)
  live.update({ programs: [first], broken: {} })
  await live.watch()
  await live.identify()
  assert.equal(live.read().program.name, 'wave')
  assert.equal(live.read().code, 'same')
  assert.deepEqual([live.read().running, ...live.read().levels], [true, 1, 0])

  const next = wave([...words(14), 7])
  live.update({ programs: [next], broken: {} })
  assert.equal(live.read().code, 'changed')
  await live.load()
  assert.deepEqual(board.memory.slice(0, 15), next.code)
  assert.equal(live.read().code, 'same')
  // The sketch set HALF_US. The program counts from the start again.
  assert.deepEqual(board.registers.slice(0, 3), [100, 0, 0])
  assert.equal(board.running, true)

  // Another page finds the program that this one loaded.
  const other = connect(board, kept.at(-1)).live
  other.update({ programs: [wave([1, 2])], broken: {} })
  await other.identify()
  assert.equal(other.read().code, 'changed')

  // With another start value, that one counts.
  live.update({
    programs: [wave([1, 2], [{ ...half, start: [50, 0] }, count])],
    broken: {},
  })
  await live.watch()
  await live.load()
  assert.deepEqual(board.registers.slice(0, 2), [244, 1])

  await live.write(half, encode(half, '513'))
  assert.deepEqual(board.registers.slice(0, 2), [1, 2])
  await live.send(41)
  assert.deepEqual(live.read().log[0], { sent: '41', reply: '42' })
  board.registers[30] = 4
  board.registers[31] = 2
  await live.call(color, ['1', ' 2', '0x3'])
  assert.equal(board.commands.at(-1), 1)
  assert.deepEqual(board.registers.slice(26, 30), [0, 1, 2, 3])
  assert.deepEqual(live.read().log[0], { sent: 'color(1, 2, 0x3)', reply: '516' })
  assert.equal(live.call(color, ['1', '2', '256']), undefined)
  await live.call({ ...color, index: 29, returns: 'bool' }, ['1', '2', '3'])
  assert.equal(live.read().log[0].reply, 'true')
})

test('a program that the sketch cannot use stays off the board', async () => {
  const board = liveBoard()
  const first = wave([5, 6])
  board.memory.splice(0, 2, 5, 6)
  const { live } = connect(board)
  live.update({ programs: [first], broken: {} })
  await live.identify()
  const tries = [
    [[half], /uses COUNT, which is gone/],
    [[half, { ...count, kind: 'bool' }], /knows COUNT as u8, and it's bool now/],
    [
      [
        { ...count, index: 0 },
        { ...half, index: 1 },
      ],
      /HALF_US moved/,
    ],
  ]
  for (const [shared, why] of tries) {
    live.update({ programs: [wave([9], shared)], broken: {} })
    assert.match(live.read().problem, why)
    await live.load()
  }
  live.update({ programs: [], broken: { 'src/wave.rs': 'src/wave.rs:1:1: no' } })
  assert.equal(live.read().code, 'broken')
  assert.equal(board.loads, 0)
  // A new variable after the others is no problem.
  const now = (...parts) => wave([], ...parts)
  assert.equal(mismatch(now([half]), now([half, count])), undefined)
  // Commands and queues have places too.
  const queue = { ...half, name: 'IN', kind: 'Queue<4>', bytes: 6 }
  const other = { ...color, name: 'off', number: 2, arguments: [], returns: '()' }
  const sketch = now([], [color], [queue])
  assert.equal(mismatch(sketch, now([count], [color, other], [queue])), undefined)
  for (const [next, why] of [
    [now([], [color], [{ ...queue, kind: 'Queue<8>' }]), /knows IN as Queue<4>, and it's Queue<8>/],
    [now([], [other], [queue]), /calls color, which is gone/],
    [now([], [other, { ...color, number: 2 }], [queue]), /color has another place/],
    [
      now([], [{ ...color, returns: '()' }], [queue]),
      /knows color\(u8, u8, u8\) -> u16, and it's color\(u8, u8, u8\) now/,
    ],
  ])
    assert.match(mismatch(sketch, next), why)

  const stranger = connect(liveBoard({ memory: [1, 2, 3] })).live
  stranger.update({ programs: [first], broken: {} })
  await stranger.identify()
  assert.equal(stranger.read().code, 'missing')
  const unused = connect(liveBoard({ used: false })).live
  await unused.identify()
  assert.equal(unused.read().used, false)
})

test('values go to and from the registers', () => {
  assert.equal(hash([0x1234, 0xffff]), 0xafe51a94)
  const list = { ...count, kind: '[u8; 3]', bytes: 3 }
  const flag = { ...count, kind: 'bool' }
  assert.equal(valueOf(half, [1, 2]), '513')
  assert.equal(valueOf(list, [0, 0, 7, 8, 9]), '7, 8, 9')
  assert.equal(valueOf(flag, [0, 0, 1]), 'true')
  assert.deepEqual(encode(list, '1, 2 0x10'), [1, 2, 16])
  assert.deepEqual(encode(flag, 'true'), [1])
  for (const [variable, text] of [
    [half, '65536'],
    [half, '-1'],
    [half, ''],
    [count, '1.5'],
    [list, '1 2'],
    [flag, 'yes'],
  ])
    assert.equal(encode(variable, text), undefined, text)
})
