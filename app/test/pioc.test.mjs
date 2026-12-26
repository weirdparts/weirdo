import test from 'node:test'
import assert from 'node:assert/strict'
import { closest, comparePins } from '../src/pioc/compare.ts'
import { notes } from '../src/pioc/clocks.ts'
import { help, ownNames, suggestions } from '../src/pioc/instructions.ts'
import { hasProgram } from '../src/pioc/program.ts'
import { parse } from '../src/simulation/vcd.ts'
import { levelsAt, simulate } from './program.mjs'

test('clocks are short beside the lines', () => {
  const timing = {
    clockHz: 48e6,
    clocks: {
      3: [[1, 1]],
      4: [[48, 48]],
      5: [
        [1, 1],
        [35, 35],
      ],
      6: [[2, null]],
      7: [[0, null]],
    },
    turns: { 6: [[242, 480]] },
    rules: {
      1: [
        [14, 14],
        [35, 35],
      ],
    },
  }
  const shown = notes(timing).map(({ line, kind, text }) => [line, kind, text])
  assert.deepEqual(shown, [
    [3, 'line', '1 clk'],
    [4, 'line', '48 clk, 1 µs'],
    [5, 'line', '1 or 35 clk'],
    [6, 'turn', 'each turn 242 to 480 clk, 5.04 µs to 10 µs'],
    [1, 'rule', '✓ 292 ns or 729 ns'],
  ])
})

const source = 'COUNT EQU SFR_DATA_REG5\nloop: BS SFR_PORT_IO, SB_PORT_OUT0\nnext\n JMP loop\n'
test('assembly has help for instructions, registers and its own names', () => {
  assert.match(help('decsz', source), /DECSZ f, d[^]*2 when it skips/)
  assert.match(help('SFR_PORT_IO', source), /levels of the pins/)
  assert.match(help('SFR_DATA_REG31', source), /host share/)
  assert.equal(help('SFR_DATA_REG32', source), undefined)
  assert.match(help('count', source), /COUNT EQU SFR_DATA_REG5/)
  assert.deepEqual([...ownNames(source).keys()], ['COUNT', 'LOOP', 'NEXT'])
})
test('assembly completes what fits the operand', () => {
  const names = (before) => suggestions(before, source).map(({ name }) => name)
  assert(names('  ').includes('BTSS'))
  assert(names('loop: ').includes('BTSS'))
  assert.deepEqual(names('  JMP '), ['loop', 'next'])
  assert(names('  WAITB ').every((name) => name.startsWith('WB_')))
  assert(names('  BS SFR_PORT_IO, ').includes('SB_PORT_OUT0'))
  assert(!names('  BS SFR_PORT_IO, ').includes('SB_PORT_DIR0'))
  assert(names('  MOVA ').includes('SFR_DATA_REG31'))
  assert(names('  MOVA ').includes('COUNT'))
  assert.deepEqual(names('  INC COUNT, '), ['A', 'F'])
  assert.deepEqual(names('  NOP ; '), [])
})
test('a program with rules is still one', () => {
  const code = 'timing! { IO0 high: 1 us; }\nfn main() {\n  #[equal_time]\n  if N == 1 {}\n}\n'
  assert(hasProgram('src/a.rs', code))
})

/** What the recorder sees of a program on PC18 and PC19, from a clock on. */
const onBoard = (run, { from = 0, count = 2000, every = 24 } = {}) => ({
  pins: ['PC18', 'PC19'],
  samples: Array.from({ length: count }, (_, n) => levelsAt(run, from + n * every)),
  hz: 48e6,
  every,
})
const io = ['PC18', 'PC19']
const half = (us) => `static mut HALF_US: u16 = ${us};
fn main() {
  IO0.set_output();
  loop {
    IO0.toggle();
    delay_us(HALF_US);
  }
}`
/** Eight bits as short and long pulses for every command. */
const send = `fn main() {
  IO0.set_output();
  loop {
    let mut byte = host::recv();
    for _ in 0..8 {
      IO0.set_high();
      if byte & 1 == 1 { delay_ns(900); } else { delay_ns(300); }
      IO0.set_low();
      delay_ns(900);
      byte >>= 1;
    }
  }
}`

test('a recording finds its place in the simulation', () => {
  const wave = simulate(half(25))
  const { outcome, text, same, waves } = comparePins(
    onBoard(wave, { from: 5003, count: 1700 }),
    io,
    wave,
  )
  assert.equal(outcome, 'same', text)
  assert.equal(same, 1700)
  assert.match(text, /^The board does the same as the simulation. All \d+ changes fit.$/)
  // The board and the simulation change together in the waves.
  const both = parse(new TextEncoder().encode(waves))
  assert.deepEqual(
    both.scopes.map(({ name }) => name),
    ['board', wave.program],
  )
  const [board, simulated] = both.scopes.map(({ signals }) => signals[0])
  assert.ok(board.times.length > 30)
  for (const time of board.times.slice(1, -1))
    assert.ok(
      simulated.times.some((other) => Math.abs(other - time) <= 6e5),
      'at ' + time,
    )
  assert.ok(both.scopes[1].signals.some(({ name, times }) => name === 'line' && times.length > 30))
})

test('a recording that differs says where', () => {
  const slow = comparePins(onBoard(simulate(half(100))), io, simulate(half(25)))
  assert.equal(slow.outcome, 'differs')
  assert.match(slow.text, /IO0 stays (low|high) for about 1\d\d(\.\d+)? µs, and for 25\.\d+ µs in/)
  assert.deepEqual(slow.signals, [{ name: 'board.IO0' }])
  assert.match(slow.waves, / differs \$end/)
  const other = comparePins(onBoard(simulate(send, 'send 0x5a')), io, simulate(send, 'send 0x52'))
  assert.equal(other.outcome, 'differs')
  assert.match(other.text, /^The first \d+ changes fit. Then IO0 /)
})

test('commands can come at other times than in the simulation', () => {
  const board = simulate(send, 'send 0x5a', 'wait 300us', 'send 0xc3', 'wait 100us', 'send 0x5a')
  const steps = ['send 0x5a', 'send 0xc3']
  const found = comparePins(onBoard(board), io, simulate(send, ...steps))
  assert.equal(found.outcome, 'same', found.text)
  assert.match(
    found.text,
    /The time between the sketch's steps differs\. Some pulses are shorter than/,
  )
  const never = comparePins(onBoard(board), io, simulate(send, 'send 0x5a'))
  assert.equal(never.outcome, 'differs')
  const quiet = comparePins(onBoard(simulate(send)), io, board)
  assert.equal(quiet.outcome, 'unknown')
  assert.equal(closest([quiet, never, found]), found)
})

test('a sketch can set variables at other times than in the simulation', () => {
  const found = (board, ...steps) => {
    const run = simulate(half(500), 'set HALF_US ' + board, 'wait 9ms')
    return comparePins(onBoard(run, { from: 7000, every: 100 }), io, simulate(half(500), ...steps))
  }
  const steps = [
    'set HALF_US 300',
    'wait 2ms',
    'set HALF_US 90',
    'wait 1ms',
    'set HALF_US 40',
    'wait 1ms',
  ]
  for (const us of [300, 90, 40]) assert.equal(found(us, ...steps).outcome, 'same')
  assert.equal(found(200, ...steps).outcome, 'differs')
})
