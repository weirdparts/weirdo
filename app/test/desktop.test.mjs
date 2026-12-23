import { test } from 'node:test'
import assert from 'node:assert/strict'
import { reconnect, validUpload } from '../src/desktop/ports.ts'

const chiare = ['COM7', 'Chiare', 'uid1', 0x16d0, 0x1600]
const other = ['COM8', 'Chiare', 'uid2', 0x16d0, 0x1600]
const diretta = ['COM9', 'Diretta', '', 0x16d0, 0x1601]
const board = { product: 'Chiare', vid: 0x16d0, pid: 0x1600 }

test('upload refuses a wrong board even on shared development IDs', () => {
  assert.ok(validUpload(chiare, 'chiare', board))
  assert.ok(validUpload(diretta, 'diretta'))
  assert.ok(validUpload(['COM6', 'Diretta Boot', '', 0x16d0, 0x1601], 'diretta'))
  for (const port of [
    diretta,
    ['COM9', 'Diretta', '', 0x1209, 1],
    ['COM5', 'Aria', '', 0x16d0, 0x1602],
  ]) {
    assert.equal(validUpload(port, 'chiare', board), false)
  }
  assert.equal(validUpload(chiare, 'diretta'), false)
})

test('serial follows one matching UID through renumbering and ID migration', () => {
  const old = ['COM1', 'Chiare', 'uid1', 0x1209, 1]
  assert.equal(reconnect(old, [diretta, other, chiare]), chiare)
  assert.equal(reconnect(old, [other]), undefined)
  assert.equal(reconnect(old, []), undefined)
  assert.equal(reconnect(old, [chiare, ['COM3', ...chiare.slice(1)]]), undefined)
  assert.equal(reconnect(diretta, [['COM2', ...diretta.slice(1)]]), undefined)
  assert.equal(reconnect(diretta, [diretta]), diretta)
})
