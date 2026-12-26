import { test } from 'node:test'
import assert from 'node:assert/strict'
import { Link } from '../src/link.ts'
import { capturedSignals, captureSignals } from '../src/capture/manifest.ts'
import { control, record, recorded, waves } from '../src/capture/record.ts'
import { fits, pinWaves, recordPins, setTool, timing } from '../src/capture/pins.ts'
import { choices, lowest, settable, widthOf } from '../src/capture/signals.ts'
import { bits, changeAt } from '../src/simulation/vcd.ts'
import { pinRecorder } from './pins.mjs'
import { recorder } from './recorder.mjs'

const bytes = (text) => Uint8Array.from(text, (c) => c.charCodeAt(0))
const text = (bytes) => String.fromCharCode(...bytes)

const circuit = {
  key: 0x1234abcd,
  hz: 20_000_000,
  samples: 512,
  signals: [
    { name: 'edges.count[7:0]', width: 8 },
    { name: 'edges.lane.busy', width: 1 },
  ],
  controls: [],
}
/** A counter that steps every four clocks, and a bit that is high for 1000 of 4000 clocks. */
const probes = (clock) => ((clock >> 2) & 255) | ((clock % 4000 >= 3000) << 8)

function connect(board, before = () => '', service = 'recorder') {
  const link = new Link(async (packet) => {
    const answer = board.answer(packet)
    if (answer) setTimeout(() => (output += text(link.receive(bytes(before() + answer)))))
  })
  let output = ''
  return { ask: (request) => link.ask(service, request), link, output: () => output }
}
const never = new AbortController().signal

test('answers are taken out of the program output', async () => {
  const link = new Link(async () => {})
  const sent = () => new Promise(setImmediate)
  const pending = link.ask('recorder', 'r1')
  await sent()
  let output = ''
  for (const part of [
    'Hello\x1b',
    '[1mbold\x1b_',
    'Wr0000000',
    '01\x1b\\',
    '\x1b_Wr1000',
    '000ff\x1b',
    '\\ok',
  ])
    output += text(link.receive(bytes(part)))
  assert.equal(output, 'Hello\x1b[1mboldok')
  // The answer to r0 came late, after another request.
  assert.equal(await pending, 'r1000000ff')
  const other = '\x1b_Gimage\x1b\\ \x1b_WHAT \x1b_W' + 'a'.repeat(80) + 'é'
  assert.equal(text(link.receive(bytes(other + '.'))), other + '.')
  // The debugger in the program uses the same port, one request after another.
  const both = [link.ask('debugger', 'm200000001'), link.ask('recorder', 'r0')]
  await sent()
  assert.equal(text(link.receive(bytes('\x1b_Dm20000000000000ff\x1b\\'))), '')
  await sent()
  link.receive(bytes('\x1b_Wn\x1b\\'))
  assert.deepEqual(await Promise.all(both), ['m20000000000000ff', 'n'])
  const last = link.ask('recorder', 'r0')
  link.close(Error('Serial closed.'))
  await assert.rejects(last, /Serial closed/)
})

test('a capture starts at the trigger and keeps what led to it', async () => {
  const board = recorder({ key: circuit.key, probes })
  const { ask, output } = connect(board, () => 'tick\n')
  const phases = []
  const settings = {
    signals: [],
    trigger: { signal: 'edges.lane.busy', value: 1 },
    every: 2,
    before: 256,
  }
  const { samples, trigger } = await record(ask, circuit, settings, never, (p) => phases.push(p))
  assert.equal(samples.length, 512)
  assert.equal(trigger, 256)
  assert.equal(samples[trigger] >> 8, 1)
  assert.equal(samples[trigger - 1] >> 8, 0)
  // The counter goes on through the place where the memory starts over.
  for (let i = 2; i < 512; i++) assert.equal((samples[i] - samples[i - 2]) & 255, 1)
  assert.equal(new Set(phases).size, 3)
  assert.match(output(), /^(tick\n)+$/)

  const all = waves(circuit.hz, circuit.signals, samples, 2)
  const [edges] = all.scopes
  assert.deepEqual([edges.name, edges.signals[0].name], ['edges', 'count [7:0]'])
  const busy = edges.scopes[0].signals[0]
  assert.equal(busy.path, 'edges.lane.busy')
  assert.equal(all.end, 512 * 2 * 50_000)
  const at = changeAt(busy, 256 * 2 * 50_000)
  assert.equal(busy.times[at], 256 * 2 * 50_000)
  assert.equal(bits(all, busy, at), '1')
  assert.equal(
    parseInt(bits(all, edges.signals[0], changeAt(edges.signals[0], 300 * 100_000)), 2),
    samples[300] & 255,
  )
})

test('a capture without a trigger fills the memory once', async () => {
  const board = recorder({ key: circuit.key, probes })
  const { samples, trigger } = await record(
    connect(board).ask,
    circuit,
    { signals: [], every: 1, before: 256 },
    never,
    () => {},
  )
  assert.equal(trigger, 0)
  assert.deepEqual(
    samples,
    Array.from({ length: 512 }, (_, i) => probes(i)),
  )
})

test('a circuit with more signals than fit records the chosen ones', async () => {
  const many = {
    ...circuit,
    signals: [
      { name: 'a.low[7:0]', width: 8 },
      { name: 'a.wide[15:0]', width: 16 },
      { name: 'a.flag', width: 1 },
      { name: 'a.high[8:0]', width: 9 },
    ],
  }
  // As the circuit packs them, the first in the lowest bits.
  const board = recorder({
    key: circuit.key,
    probes(clock, chosen) {
      const values = [clock, 0xbeef, clock >> 5, 0x155]
      return many.signals.reduceRight((sample, { width }, n) => {
        return (chosen >> n) & 1 ? (sample << width) | (values[n] & (2 ** width - 1)) : sample
      }, 0)
    },
  })
  const run = async (signals) => {
    const start = { signal: 'a.flag', value: 1 }
    const settings = { signals, trigger: start, every: 1, before: 256 }
    const { samples, trigger } = await record(connect(board).ask, many, settings, never, () => {})
    const all = waves(many.hz, recorded(many, signals), samples, 1)
    return all.scopes[0].signals.map((signal) => [
      signal.name,
      parseInt(bits(all, signal, changeAt(signal, trigger * 50_000)), 2),
    ])
  }
  assert.deepEqual(await run(['a.high[8:0]', 'a.flag', 'a.low[7:0]']), [
    ['low [7:0]', 32],
    ['flag', 1],
    ['high [8:0]', 0x155],
  ])
  assert.deepEqual(await run(['a.flag', 'a.wide[15:0]']), [
    ['wide [15:0]', 0xbeef],
    ['flag', 1],
  ])
})

test('stopping keeps the samples so far', async () => {
  const stop = new AbortController()
  const board = recorder({ key: circuit.key, probes: () => 7 })
  const settings = {
    signals: [],
    trigger: { signal: 'edges.count[7:0]', value: 9 },
    every: 1,
    before: 32,
  }
  let polls = 0
  const { samples, trigger } = await record(
    connect(board).ask,
    circuit,
    settings,
    stop.signal,
    () => ++polls === 2 && stop.abort(),
  )
  assert.equal(trigger, undefined)
  assert.ok(samples.length > 0 && samples.length < 512)
  assert.ok(samples.every((sample) => sample === 7))
})

test('controls show what the circuit does, and hold what they are set to', async () => {
  const controls = [
    { name: 'a.level[7:0]', width: 8 },
    { name: 'a.mask[31:0]', width: 32 },
    { name: 'a.on', width: 1 },
  ]
  const board = recorder({
    key: circuit.key,
    probes,
    controls: [3, 0xffffffff, 1],
    held: [false, true, false],
  })
  const { ask } = connect(board)
  const stop = new AbortController()
  const changes = new Map()
  const seen = []
  const plan = [
    () => {
      changes.set(0, 9).set(0, 200)
      changes.set(1, undefined)
    },
    () => changes.set(2, 0),
    () => stop.abort(),
  ]
  await control(ask, { ...circuit, controls }, changes, stop.signal, (levels) => {
    seen.push(levels.map(({ value, held }) => (held ? 'set ' : '') + value).join())
    plan.shift()()
  })
  assert.deepEqual(seen, ['3,set 4294967295,1', 'set 200,4294967295,1', 'set 200,4294967295,set 0'])
  // What the circuit does then says nothing about its Verilog.
  const settings = { signals: [], every: 1, before: 0 }
  const taken = (recorder) => record(ask, recorder, settings, never, () => {})
  assert.equal((await taken({ ...circuit, controls })).held, true)
  assert.equal((await taken(circuit)).held, false)
  const other = control(ask, { ...circuit, key: 1, controls }, changes, never, () => {})
  await assert.rejects(other, /another circuit/)
})

test('another circuit, or none, is refused', async () => {
  const run = (board) =>
    record(connect(board).ask, circuit, { signals: [], every: 1, before: 0 }, never, () => {})
  await assert.rejects(run(recorder({ key: 1, probes })), /another circuit/)
  await assert.rejects(run({ answer: () => '\x1b_Wn\x1b\\' }), /records no signals/)
  await assert.rejects(run({ answer: () => undefined }), /No answer from the board/)
})

test('weird.toml keeps its text around the captured signals', () => {
  const start = '[env.main]\nboard = "x"\n\n# Counts.\n[env.main.fabric.cores.a]\nsource = "a.v"\n'
  const add = (text, signals) => ({
    'weird.toml': text,
    ...captureSignals({ 'weird.toml': text }, 'main', signals),
  })
  const one = add(start, ['a.count[7:0]'])
  assert.equal(
    one['weird.toml'],
    start + '\n[env.main.fabric.capture]\nsignals = ["a.count[7:0]"]\n',
  )
  assert.deepEqual(capturedSignals(one, 'main'), ['a.count[7:0]'])
  assert.deepEqual(capturedSignals(one, 'other'), [])
  assert.equal(add(one['weird.toml'], [])['weird.toml'], start)
  const long =
    '# [env.main.fabric.capture]\n[env.main.fabric.capture] # Mine\nsignals = [\n  "a.x[1:0]", # "a.no"\n  \'a.y\',\n]\n\n# Next\n[env.main.fabric.cores.b]\nmodule = "b"\n'
  assert.deepEqual(capturedSignals({ 'weird.toml': long }, 'main'), ['a.x[1:0]', 'a.y'])
  assert.equal(
    add(long, ['a.z'])['weird.toml'],
    '# [env.main.fabric.capture]\n[env.main.fabric.capture] # Mine\nsignals = ["a.z"]\n\n# Next\n[env.main.fabric.cores.b]\nmodule = "b"\n',
  )
  assert.equal(
    add(long, [])['weird.toml'],
    '# [env.main.fabric.capture]\n\n# Next\n[env.main.fabric.cores.b]\nmodule = "b"\n',
  )
})

test('weird.toml keeps the controls apart from the captured signals', () => {
  const start = '[env.main.fabric.cores.a]\nsource = "a.v"\n'
  const change = (text, names, list) =>
    captureSignals({ 'weird.toml': text }, 'main', names, list)['weird.toml'] ?? text
  const header = start + '\n[env.main.fabric.capture]\n'
  const alone = change(start, ['a.x'], 'controls')
  assert.equal(alone, header + 'controls = ["a.x"]\n')
  const both = change(alone, ['a.y'])
  assert.equal(both, header + 'controls = ["a.x"]\nsignals = ["a.y"]\n')
  assert.deepEqual(capturedSignals({ 'weird.toml': both }, 'main', 'controls'), ['a.x'])
  assert.deepEqual(capturedSignals({ 'weird.toml': both }, 'main'), ['a.y'])
  assert.equal(change(both, []), alone)
  assert.equal(change(both, [], 'controls'), header + 'signals = ["a.y"]\n')
  assert.equal(change(alone, [], 'controls'), start)
})

test('signals are offered by instance, with the bits that fit', () => {
  const at = { path: 'fabric/a.v', line: 1, column: 1 }
  const net = (name, width, range = '') => ({ name, range, bits: Array(width).fill(2), at })
  const cell = (name, type) => ({ name, type, at, ports: [] })
  const module = (id, at, cells, nets) => ({ id, name: id, at, ports: [], cells, nets })
  const modules = [
    module('top', null, [cell('core_a', 'a'), cell('core_lights', 'gpio')], []),
    module(
      'a',
      at,
      [cell('lane', 'lane'), cell('$add$1', '$add')],
      [net('clk', 1), net('count', 24, '[23:0]'), net('gen[0].x', 1)],
    ),
    module('lane', at, [], [net('busy', 1)]),
    module('gpio', null, [], [net('secret', 1)]),
  ]
  const pins = [{ pin: 'IO18', direction: 'output', signal: 'lights.p0', at: null }]
  const groups = choices({ modules, pins })
  assert.deepEqual(
    groups.map((g) => g.signals.map((s) => s.name)),
    [['a.count'], ['a.lane.busy'], ['lights.p0']],
  )
  // A pin that a library core drives can't be set.
  const offered = (direction) =>
    settable({ modules, pins: [{ ...pins[0], direction }] }).map((group) => group.name)
  assert.deepEqual(offered('output'), ['a', 'a.lane'])
  assert.deepEqual(offered('input'), ['a', 'a.lane', 'lights'])
  const [count] = groups[0].signals
  assert.equal(lowest(count, 18), 'a.count[17:0]')
  assert.equal(lowest(count, 1), 'a.count[0]')
  assert.equal(lowest(count, 30), 'a.count[23:0]')
  assert.equal(lowest({ name: 'b', range: '[0:7]', width: 8 }, 2), 'b[6:7]')
  assert.deepEqual(['a.x', 'a.x[3]', 'a.x[7:0]', 'a.x[0:3]'].map(widthOf), [1, 1, 8, 4])
})

test('pins are recorded around a change', async () => {
  // PA0 is high for 1000 of 4000 clocks from clock 90,000. PC18 is always high, and PB12 follows PA0.
  const pulse = (clock) => clock >= 90_000 && clock % 4000 < 1000
  const levels = (half, clock) =>
    ({ 0: +pulse(clock), 2: pulse(clock) << 12, 5: 1 << 2 })[half] ?? 0xffff
  const pins = {
    on: true,
    names: [
      ['PA0', null],
      ['PB12', 'status led'],
      ['PC18', null],
    ],
  }
  const chosen = ['PA0', 'PB12', 'PC18']
  const run = async (board, settings) => {
    const { ask, output } = connect(board, () => 'x', 'pins')
    const phases = new Set()
    const all = { pins: chosen, length: 0.001, ...settings }
    const taken = await recordPins(ask, all, never, (phase) => phases.add(phase))
    assert.match(output(), /^x+$/)
    return { ...taken, phases: [...phases] }
  }
  const taken = await run(pinRecorder({ levels }), { trigger: { pin: 'PB12', value: 1 } })
  assert.deepEqual([taken.every, taken.samples.length], [72, 668])
  assert.equal(taken.samples[taken.trigger - 1], 4)
  assert.equal(taken.samples[taken.trigger], 7)
  assert.ok(taken.samples.length - taken.trigger > 330)
  assert.equal(taken.phases.at(-1), 'reading')
  const recorded = pinWaves(pins, chosen, taken)
  assert.deepEqual(
    recorded.scopes[0].signals.map(({ name }) => name),
    ['PA0', 'PB12_status_led', 'PC18'],
  )
  const [pa0] = recorded.scopes[0].signals
  const at = changeAt(pa0, (taken.trigger * 72e12) / 48e6)
  assert.equal(bits(recorded, pa0, at), '1')

  const now = await run(pinRecorder({ levels, at: 92_000, capacity: 96 }), { length: 0.01 })
  assert.deepEqual([now.trigger, now.samples.length, now.every], [undefined, 32, 15000])
  await assert.rejects(run(pinRecorder({ levels, busy: true })), /uses timer 2/)
  await assert.rejects(run(pinRecorder({ levels, capacity: 0 })), /no memory/)
  // One that never comes.
  const stop = new AbortController()
  const { ask } = connect(pinRecorder({ levels: () => 0 }), undefined, 'pins')
  const stopped = await recordPins(
    ask,
    { pins: ['PA3'], trigger: { pin: 'PA3', value: 1 }, length: 1 },
    stop.signal,
    () => stop.abort(),
  )
  assert.equal(stopped.trigger, undefined)
  assert.ok(stopped.samples.length > 0 && stopped.samples.every((sample) => !sample))
})

test('pins of three half ports fit in a recording', () => {
  assert.ok(fits(['PA0', 'PA15', 'PA16', 'PB0']))
  assert.ok(!fits(['PA0', 'PA16', 'PB0', 'PC0']))
  // One is read up to 2 million times a second.
  assert.deepEqual(timing(['PA0'], 1e-4), { every: 24, size: 200, hz: 48e6 })
  assert.equal(timing(['PA0'], 1).size, 4096)
})

test('weird.toml keeps its text around the recorder', () => {
  const start =
    '[env.main]\nboard = "x"\nfeatures = []\n\n# The flash.\n[env.main.flash]\nsize = 1\n'
  const files = (text) => ({ 'weird.toml': text })
  const on = setTool(files(start), 'main', 'capture', true)
  assert.equal(on['weird.toml'], start.replace('[]\n', '[]\ncapture = true\n'))
  assert.deepEqual(setTool(on, 'main', 'capture', true), on)
  assert.deepEqual(setTool(on, 'main', 'capture', false), files(start))
  const end = files('[env.main]\nboard = "x"')
  assert.equal(
    setTool(end, 'main', 'capture', true)['weird.toml'],
    '[env.main]\nboard = "x"\ncapture = true\n',
  )
  assert.throws(() => setTool(end, 'other', 'capture', true), /capture = true/)
})
