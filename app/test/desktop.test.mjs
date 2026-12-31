import { test } from 'node:test'
import assert from 'node:assert/strict'
import { reconnect, validUpload } from '../src/desktop/ports.ts'
import { diagnose } from '../src/desktop/diagnose.ts'
import { parseStatus } from '../src/desktop/gitStatus.ts'
import { diagnosticReader } from '../src/diagnostics.ts'

const logica = ['COM7', 'logica', 'uid1', 0x16d0, 0x1600]
const other = ['COM8', 'logica', 'uid2', 0x16d0, 0x1600]
const diretta = ['COM9', 'diretta', '', 0x16d0, 0x1601]
const board = { product: 'logica', vid: 0x16d0, pid: 0x1600 }

test('upload refuses a wrong board even on shared development IDs', () => {
  assert.ok(validUpload(logica, 'logica', board))
  assert.ok(validUpload(diretta, 'diretta'))
  assert.ok(validUpload(['COM6', 'diretta boot', '', 0x16d0, 0x1601], 'diretta'))
  // Older firmware capitalizes the names.
  assert.ok(validUpload(['COM6', 'Diretta Boot', '', 0x16d0, 0x1601], 'diretta'))
  assert.ok(validUpload(['COM7', 'Logica', 'uid1', 0x16d0, 0x1600], 'logica', board))
  for (const port of [
    diretta,
    ['COM9', 'Diretta', '', 0x1209, 1],
    ['COM5', 'Aria', '', 0x16d0, 0x1602],
  ]) {
    assert.equal(validUpload(port, 'logica', board), false)
  }
  assert.equal(validUpload(logica, 'diretta'), false)
})

test('serial follows one matching UID through renumbering and ID migration', () => {
  const old = ['COM1', ...logica.slice(1)]
  assert.equal(reconnect(old, [diretta, other, logica]), logica)
  assert.equal(reconnect(old, [other]), undefined)
  assert.equal(reconnect(old, []), undefined)
  assert.equal(reconnect(old, [logica, ['COM3', ...logica.slice(1)]]), undefined)
  assert.equal(reconnect(diretta, [['COM2', ...diretta.slice(1)]]), undefined)
  assert.equal(reconnect(diretta, [diretta]), diretta)
  assert.equal(reconnect(['COM9', 'Diretta', '', 0x1209, 1], [diretta]), diretta)
  assert.equal(reconnect(['COM1', 'Logica', 'uid1', 0x1209, 1], [logica]), undefined)
})

test('serial follows Diretta Boot to the application, never back to the loader', () => {
  const boot = ['COM9', 'Diretta Boot', '', 0x16d0, 0x1601]
  assert.equal(reconnect(boot, [boot]), undefined)
  assert.equal(reconnect(boot, [diretta]), diretta)
  assert.equal(reconnect(boot, [['COM4', ...diretta.slice(1)]]), undefined)
  assert.equal(
    reconnect(
      ['COM1', 'Diretta Boot', 'unit', 0x16d0, 0x1601],
      [['COM5', 'Diretta', 'unit', 0x16d0, 0x1601]],
    )?.[0],
    'COM5',
  )
})

test('problems pair Cargo messages with their source and skip notes', () => {
  const reader = diagnosticReader(diagnose)
  for (const line of [
    '   Compiling blink v0.1.0',
    '\x1b[1m\x1b[33mwarning\x1b[0m: unused variable: `x`',
    '  --> src/main.rs:4:9',
    '   |',
    'error[E0425]: cannot find value `led` in this scope',
    '  --> src/pins.rs:12:5',
    'note: a similar name exists',
    '  --> src/main.rs:2:1',
    'src/main.cpp:7:3: warning: unused result',
    'src/main.cpp:8:1: error: expected declaration',
  ])
    reader.read(line)
  assert.deepEqual(
    reader.found.map((d) => [d.path, d.line, d.column, d.message, d.severity ?? 'error']),
    [
      ['src/main.rs', 4, 9, 'unused variable: `x`', 'warning'],
      ['src/pins.rs', 12, 5, 'cannot find value `led` in this scope', 'error'],
      ['src/main.cpp', 7, 3, 'unused result', 'warning'],
      ['src/main.cpp', 8, 1, 'expected declaration', 'error'],
    ],
  )
})

test('source control reads branches, tracking and separate staged and unstaged states', () => {
  const status = parseStatus(
    '## main...origin/main [ahead 1]\0MM src/main.rs\0A  src/new file.rs\0?? notes.md\0',
  )
  assert.equal(status.branch, 'main')
  assert.equal(status.tracking, 'ahead 1')
  assert.deepEqual(status.changes, [
    { index: 'M', tree: 'M', path: 'src/main.rs' },
    { index: 'A', tree: ' ', path: 'src/new file.rs' },
    { index: '?', tree: '?', path: 'notes.md' },
  ])
  assert.equal(parseStatus('## No commits yet on main\0').branch, 'main')
})
