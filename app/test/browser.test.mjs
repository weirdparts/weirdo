import { testbench } from '../src/simulation/testbench.ts'
import { recorder } from './recorder.mjs'
import { pinRecorder } from './pins.mjs'
import { levelsAt, simulate } from './program.mjs'
import { processor } from './processor.mjs'
import { liveBoard } from './live.mjs'
import { crc32 } from 'node:zlib'
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { chromium } from 'playwright-core'
import { preview } from 'vite'
import { createHash } from 'node:crypto'
import { createServer } from 'node:http'
import { extname } from 'node:path'

async function start(t) {
  const server = await preview({ preview: { host: '127.0.0.1', port: 0 } })

  const browser = await chromium.launch({ channel: process.env.CHROME_CHANNEL || 'chrome' })
  t.after(async () => {
    await browser.close()
    await server.close()
  })
  const p = await (await browser.newContext()).newPage()
  const errors = []
  p.on('pageerror', (e) => errors.push(e.message))
  t.after(() => assert.deepEqual(errors, []))
  p.setDefaultTimeout(12000)
  // Synthetic Logica ROM. Never request a real device, even if one is attached.
  await p.addInitScript(() => {
    const calls = (window.commands = [])
    const usb = new EventTarget()
    usb.requestDevice = async () => ({
      vendorId: 0x1a86,
      productId: 0x55e0,
      configuration: { configurationValue: 1 },
      async open() {},
      async close() {},
      async claimInterface() {},
      async transferOut(_, bytes) {
        calls.push(bytes[0])
        return { status: 'ok', bytesWritten: bytes.length }
      },
      async transferIn() {
        const op = calls.at(-1)
        const answer = {
          0xa1: [0x56, 0x23],
          0xa3: [182, 0],
          0xa7: [
            31, 0, 165, 90, 231, 24, 0, 255, 0, 255, 255, 255, 255, 255, 0, 2, 9, 0, 1, 0, 2, 0, 3,
            0, 6, 0,
          ],
        }[op] ?? [0, 0]
        return {
          status: 'ok',
          data: new DataView(Uint8Array.of(op, 0, answer.length, 0, ...answer).buffer),
        }
      },
    })
    Object.defineProperty(navigator, 'usb', { value: usb, configurable: true })
  })
  await p.goto(server.resolvedUrls.local[0])
  await button(p, 'Logica Arduino').click()
  await p.waitForSelector('.view-lines')
  await p.waitForFunction(() => navigator.serviceWorker.controller !== null)
  await button(p, 'Download offline tools').click()
  await p.getByText('Offline ready', { exact: true }).waitFor({ timeout: 60000 })
  await p.context().setOffline(true)
  await p.reload()
  await p.waitForSelector('.view-lines')
  return p
}

const button = (p, name) => p.getByRole('button', { name, exact: true })
const wave = (p, path) => p.getByRole('option').and(p.getByTitle(path, { exact: true }))
async function source(p, code, { paste = false } = {}) {
  const rev = await p.locator('footer').getAttribute('data-revision')
  await p.locator('.monaco-editor [role=textbox]').first().focus()
  await p.keyboard.press('ControlOrMeta+a')
  if (paste) {
    // Paste large buffers as one editor transaction without using the system clipboard.
    await p.evaluate((text) => {
      const clipboardData = new DataTransfer()
      clipboardData.setData('text/plain', text)
      document.activeElement.dispatchEvent(
        new ClipboardEvent('paste', { clipboardData, bubbles: true, cancelable: true }),
      )
    }, code)
  } else await p.keyboard.insertText(code)
  await p.waitForFunction((rev) => document.querySelector('footer').dataset.revision !== rev, rev)
  await p
    .locator('footer')
    .getByText('Saved in browser', { exact: true })
    .waitFor()
    .catch(async (e) => {
      const status = await p.locator('footer [role=status]').textContent()
      const revision = await p.locator('footer').getAttribute('data-revision')
      throw Error(`${e.message}\nSave status: ${status}, revision ${rev} → ${revision}`)
    })
}
async function build(p) {
  await button(p, 'Build').click()
  await p
    .locator('.output')
    .getByText(/Verified |Build stopped/)
    .first()
    .waitFor()
  const log = await p.locator('.output').innerText()
  return log
}
async function artifact(p, label) {
  const wait = p.waitForEvent('download')
  await button(p, label).click()
  return readFile(await (await wait).path())
}

test('production IDE builds edited RISC-V firmware offline and guards USB writes', async (t) => {
  const p = await start(t)
  const starter = await readFile('../web/tutorial/logica.cpp', 'utf8')
  const flash = button(p, 'Flash…')
  assert.ok(await flash.isDisabled())
  const first = await build(p)
  assert.match(first, /Verified /)
  const original = await artifact(p, 'Binary')
  const code = starter.replace('D1 on', 'POC42')
  await source(p, code)
  assert.ok(await flash.isDisabled())
  await p.reload()
  await p.waitForSelector('.view-lines')
  const next = await build(p)
  assert.match(next, /Verified /)
  const elf = await artifact(p, 'ELF')
  assert.equal(elf.subarray(0, 5).toString('hex'), '7f454c4601')
  assert.equal(elf.readUInt16LE(18), 243)
  assert.equal(elf.readUInt32LE(24), 0)
  const edited = await artifact(p, 'Binary')
  assert.ok(edited.length <= 61440 && edited.includes('POC42'))
  assert.ok(!original.includes('POC42'))
  t.diagnostic(
    'Edited image ' +
      edited.length +
      ' bytes, SHA-256 ' +
      createHash('sha256').update(edited).digest('hex'),
  )
  await flash.click()
  await button(p, 'Use BOOT').click()
  const replace = button(p, 'Replace program on Logica')
  await replace.waitFor()
  assert.deepEqual(await p.evaluate(() => window.commands), [0xa1, 0xa7])
  await button(p, 'Cancel').click()
  assert.deepEqual(await p.evaluate(() => window.commands), [0xa1, 0xa7])
  await button(p, 'Use BOOT').click()
  await replace.click()
  await p.getByText(/Verified. Reconnect/).waitFor()
  const ops = await p.evaluate(() => window.commands)
  assert.equal(ops.filter((c) => c === 0xa4).length, 1)
  assert.ok(ops.includes(0xa5) && ops.includes(0xa6) && ops.at(-1) === 0xa2)
  // Cross the old custom-board limit with data in flash, leaving SRAM free.
  const tableSketch = (bytes) => `const unsigned char table[${bytes}] = {1};
    void setup() { asm volatile("" : : "r"(table)); } void loop() {}`
  await source(p, tableSketch(32000))
  assert.match(await build(p), /Verified /)
  const large = await artifact(p, 'Binary')
  assert.ok(large.length > 28672 && large.length <= 61440)
  await source(p, tableSketch(62000))
  assert.match(await build(p), /Build stopped/)
  assert.ok(await flash.isDisabled())
  await source(p, 'void setup() { broken; }\nvoid loop() {}')
  assert.match(await build(p), /error:.*broken/)
  assert.ok(await flash.isDisabled())
  await p.getByTitle('Maximize panel').click()
  await p.keyboard.press('F8')
  await p.locator('.panels .selected').filter({ hasText: 'Problems' }).waitFor()
  await p.locator('.position').filter({ hasText: 'Ln 1, Col 16' }).waitFor()
  await p.locator('.console .failure').first().click()
  await source(p, 'void setup() { analogRead(1); }\nvoid loop() {}')
  assert.match(await build(p), /unavailable in the Logica browser SDK/)
  assert.ok(await flash.isDisabled())
  await button(p, 'Terminal').click()
  await p.waitForSelector('.console canvas')
  await p.keyboard.type('weirdo build')
  await p.keyboard.press('Enter')
  await terminalOutput(p, 'Build stopped')
  assert.match(await p.getByRole('log').textContent(), /unavailable in the Logica browser SDK/)
  assert.equal(await p.locator('.panels .selected').innerText(), 'Terminal')
})

test('folder saves retain external edits, with offline draft and ZIP recovery', async (t) => {
  const p = await start(t)
  // A real browser filesystem behind a deterministic test picker.
  await p.evaluate(async () => {
    const root = await navigator.storage.getDirectory()
    const folder = await root.getDirectoryHandle('sketch', { create: true })
    window.showDirectoryPicker = async () => folder
    window.disk = async () => (await folder.getDirectoryHandle('src')).getFileHandle('main.cpp')
  })
  await p.locator('.name').click()
  await button(p, 'Save in new folder').click()
  await p
    .getByText(/Saved to sketch/)
    .first()
    .waitFor()
  assert.ok(
    (await p.evaluate(async () => (await (await window.disk()).getFile()).text())).includes(
      'void setup',
    ),
  )
  await p.evaluate(async () => {
    const writer = await (await window.disk()).createWritable()
    await writer.write('external change')
    await writer.close()
  })
  await source(p, 'void setup() {}\nvoid loop() {}')
  await button(p, 'Save to folder').click()
  await p.getByText(/changed on disk/).waitFor()
  assert.equal(
    await p.evaluate(async () => (await (await window.disk()).getFile()).text()),
    'external change',
  )
  await p.locator('.name').click()
  const zip = await artifact(p, 'Export ZIP')
  const { unzipSync, strFromU8 } = await import('fflate')
  assert.match(strFromU8(unzipSync(zip)['src/main.cpp']), /void setup\(\) \{\}/)
})

test('additional C++ file links and survives switching projects', async (t) => {
  const p = await start(t)
  await source(p, 'extern int led(); void setup() { pinMode(led(), OUTPUT); } void loop() {}')
  await p.locator('[title="New source file"]').click()
  await p.getByLabel('Filename').fill('pins.cpp')
  await p.getByLabel('Filename').press('Enter')
  await p.locator('.tabs .active').filter({ hasText: 'pins.cpp' }).waitFor()
  await source(p, 'int led() { return WEIRD_PIN_STATUS_LED; }')
  const log = await build(p)
  assert.match(log, /Compiling src\/pins.cpp/)
  assert.match(log, /Verified /)
  await p.locator('.name').click()
  await button(p, 'New Logica project').click()
  await p.getByLabel('Project name').fill('test-next')
  await button(p, 'Create').click()
  await p.locator('.name').filter({ hasText: 'test-next' }).waitFor()
  assert.equal(await p.locator('.tree').getByText('pins.cpp').count(), 0)
  await p.locator('.name').click()
  await p.locator('.menu button').filter({ hasText: 'logica-blink' }).click()
  await p.locator('.tree').getByText('pins.cpp').waitFor()
})

test('Diretta builds offline and flashes the confirmed program and FPGA pair over serial', async (t) => {
  const p = await start(t)
  await p.locator('.name').click()
  await button(p, 'New Diretta project').click()
  await button(p, 'Create').click()
  await p.getByText('Ready to build for Diretta').waitFor()
  await p.reload()
  await p.waitForSelector('.view-lines')
  assert.match(await build(p), /Linking Diretta · RV32IMAC/)
  const original = await artifact(p, 'Binary')
  const circuit = await artifact(p, 'FPGA circuit')
  assert.equal(circuit.length, 99944)
  const starter = await readFile('../web/compiler/diretta/src/main.cpp', 'utf8')
  const edited = starter.replace('Hello from Diretta', 'Diretta offline 42')
  await source(p, edited)
  assert.match(await build(p), /Verified /)
  const image = await artifact(p, 'Binary')
  const elf = await artifact(p, 'ELF')
  assert.equal(elf.readUInt16LE(18), 243)
  assert.equal(elf.readUInt32LE(24), 0x8001d000)
  assert.ok(image.length <= 36 * 1024 && image.includes('Diretta offline 42'))
  assert.ok(!original.equals(image))
  assert.deepEqual(await artifact(p, 'FPGA circuit'), circuit)
  const { packets, correctChip } = await mockDiretta(p)
  const flash = button(p, 'Flash…')
  const replace = button(p, 'Replace program and FPGA circuit on Diretta')
  const boot = button(p, 'Connect Diretta')
  await flash.click()
  assert.equal(await button(p, 'Select Diretta Boot').count(), 0)
  await boot.click()
  assert.equal(await p.evaluate(() => window.pickers), 1)
  await p.getByText(/Invalid response/).waitFor()
  assert.equal(await replace.count(), 0)
  assert.deepEqual(await p.evaluate(() => window.rates), [1200, 115200])
  correctChip()
  await p.evaluate(() => {
    window.changePort = true
  })
  await boot.click()
  await p.getByText(/Click Connect Diretta again/).waitFor()
  assert.equal(await replace.count(), 0)
  assert.equal(await p.evaluate(() => window.pickers), 2)
  assert.equal(packets.length, 1)
  await boot.click()
  await replace.waitFor()
  await button(p, 'Cancel').click()
  await boot.click()
  await replace.waitFor()
  await source(p, edited + '\n')
  assert.ok(await flash.isDisabled())
  assert.equal(await replace.count(), 0)
  assert.deepEqual(
    packets.map((p) => p.op),
    [0, 0, 0],
  )
  await source(p, edited)
  assert.match(await build(p), /Verified /)
  await flash.click()
  await boot.click()
  const before = await p.evaluate(() => {
    window.allowReuse = true
    return window.pickers
  })
  assert.ok(await p.getByLabel('Open serial after upload').isChecked())
  await replace.click()
  await p.getByText(/Verified. Listening at 115200/).waitFor()
  assert.equal(await p.evaluate(() => window.pickers), before)
  assert.deepEqual(
    packets.slice(0, 6).map((p) => p.op),
    [0, 0, 0, 0, 0, 2],
  )
  assert.deepEqual(
    Buffer.concat(packets.filter((p) => p.op === 3).map((p) => p.data)),
    Buffer.concat([image, circuit]),
  )
  assert.equal(packets.at(-1).op, 4)
  await button(p, 'Close serial').click()
  await p.evaluate(() => {
    window.rates = []
  })
  await button(p, 'Open serial').click()
  await button(p, 'Close serial').click()
  assert.deepEqual(await p.evaluate(() => window.rates), [115200])
  assert.equal(await p.evaluate(() => window.pickers), before)
  await source(
    p,
    'volatile unsigned char large[40000] = {1}; void setup(){large[0]++;} void loop(){}',
  )
  assert.match(await build(p), /Build stopped/)
  assert.ok(await flash.isDisabled())
})

test('opening a local Diretta folder checks both profile files before switching boards', async (t) => {
  const p = await start(t)
  await p.evaluate(async () => {
    const root = await navigator.storage.getDirectory()
    const folder = await root.getDirectoryHandle('my-diretta', { create: true })
    window.showDirectoryPicker = async () => folder
    window.writeConfig = async (text) => {
      const boards = await folder.getDirectoryHandle('boards')
      const file = await boards.getFileHandle('diretta.toml')
      const writer = await file.createWritable()
      await writer.write(text)
      await writer.close()
    }
  })
  await p.locator('.name').click()
  await button(p, 'New Diretta project').click()
  await button(p, 'Create').click()
  await p.getByText('Ready to build for Diretta').waitFor()
  await p.locator('.name').click()
  await button(p, 'Save in new folder').click()
  await p.locator('footer').filter({ hasText: 'Saved to my-diretta' }).waitFor()
  await p.locator('.name').click()
  if (process.env.VITE_DESKTOP_DOWNLOADS) {
    await p.locator('.desktop-transfer summary').click()
    await p
      .locator('.desktop-transfer')
      .getByText(/choose my-diretta/)
      .waitFor()
  }
  await p.locator('.menu button').filter({ hasText: 'logica-blink' }).click()
  await p.getByText('Ready to build for Logica').waitFor()
  const open = async () => {
    await p.locator('.name').click()
    await button(p, 'Open folder').click()
  }
  await p.evaluate(
    (text) => window.writeConfig(text),
    await readFile('../web/compiler/logica/boards/logica.toml', 'utf8'),
  )
  await open()
  await p.getByText(/configuration must match the Diretta starter/).waitFor()
  await p.getByText('Ready to build for Logica').waitFor()
  await p.evaluate(
    (text) => window.writeConfig(text),
    await readFile('../web/compiler/diretta/boards/diretta.toml', 'utf8'),
  )
  await open()
  await p.getByText('Ready to build for Diretta').waitFor()
  assert.match(await build(p), /Linking Diretta · RV32IMAC/)
  assert.equal((await artifact(p, 'FPGA circuit')).length, 99944)
})

async function terminal(p) {
  await button(p, 'Terminal').click()
  await p.waitForSelector('.console canvas')
  await terminalOutput(p, 'Type weirdo')
}
async function terminalOutput(p, text) {
  const output = p.getByRole('log', { name: 'Terminal output' })
  await output
    .filter({ hasText: text })
    .waitFor({ state: 'attached' })
    .catch(async (e) => {
      throw Error(e.message + '\n' + (await output.textContent()))
    })
  return output.textContent()
}
async function enter(p, text = '') {
  if (text) await p.keyboard.type(text)
  await p.keyboard.press('Enter')
}
test('Ghostty edits, searches and completes commands and remembers history per project', async (t) => {
  const p = await start(t)
  const press = (key) => p.keyboard.press(key)
  await terminal(p)
  await enter(p, 'weirdo')
  await terminalOutput(p, 'Usage: weirdo')
  await press('ArrowUp')
  await enter(p, ' --version')
  await terminalOutput(p, /weirdo [0-9.]+ \(browser\)/)
  await p.keyboard.type('weirdo board lis')
  await press('ArrowUp')
  await press('ArrowDown')
  await enter(p, 't')
  await terminalOutput(p, 'diretta  AG32VF303KCU6')
  await p.keyboard.type('cd sr')
  await press('Tab')
  await enter(p)
  await p.keyboard.type('cat ma')
  await press('Tab')
  await enter(p)
  await terminalOutput(p, 'void setup()')
  await p.keyboard.type('xpen main.cp')
  await press('Home')
  await press('Delete')
  await p.keyboard.type('o')
  await press('End')
  await enter(p, 'p')
  await terminalOutput(p, '~/src ❯ open main.cpp')
  await p.keyboard.type('pd')
  await press('ArrowLeft')
  await enter(p, 'w')
  await terminalOutput(p, '❯ pwd\n/src')
  await enter(p, 'open ../weird.toml')
  await p.locator('.tabs .active').filter({ hasText: 'weird.toml' }).waitFor()
  await enter(p, 'ls')
  await terminalOutput(p, '❯ ls\nmain.cpp')
  await button(p, 'Output').click()
  await button(p, 'Terminal').click()
  await press('Control+l')
  await p.keyboard.type('weirdo boa')
  await press('ArrowRight')
  await enter(p)
  await terminalOutput(p, '❯ weirdo board list')
  await press('Control+r')
  await enter(p, 'version')
  await terminalOutput(p, /weirdo [0-9.]+ \(browser\)/)
  await p.keyboard.type('discard')
  await press('Control+c')
  await p.evaluate(() => {
    const clipboardData = new DataTransfer()
    clipboardData.setData('text/plain', 'weirdo\ninfo\n')
    document.activeElement.dispatchEvent(
      new ClipboardEvent('paste', { clipboardData, bubbles: true, cancelable: true }),
    )
  })
  await press('Control+c')
  await enter(p, 'weirdo erase')
  await terminalOutput(p, 'requires --yes')
  assert.deepEqual(await p.evaluate(() => window.commands), [])
  await p.reload()
  await terminal(p)
  await press('ArrowUp')
  await enter(p)
  await terminalOutput(p, 'weirdo erase requires')
  await enter(p, 'weirdo init "My new sketch" --board diretta --runtime arduino')
  await p.getByText('Ready to build for Diretta').waitFor()
  await terminal(p)
  await enter(p, 'history')
  assert.doesNotMatch(await terminalOutput(p, '1  history'), /erase|version/)
  await enter(p, 'weirdo board check boards/diretta.toml')
  await terminalOutput(p, 'Valid: diretta')
})

test('terminal sync, cancellation, build, review and identification use the offline IDE', async (t) => {
  const p = await start(t)
  await terminal(p)
  await enter(p, 'weirdo info --help')
  await terminalOutput(p, 'Usage: weirdo info')
  await enter(p, 'weirdo --board diretta flash')
  await terminalOutput(p, 'This project targets Logica')
  assert.deepEqual(await p.evaluate(() => window.commands), [])
  await enter(p, 'weirdo info')
  await terminalOutput(p, 'CH32X035G8U6 verified.')
  assert.deepEqual(await p.evaluate(() => window.commands), [0xa1, 0xa7])
  await enter(p, 'weirdo sync')
  await terminalOutput(p, 'browser compiler ready.')
  await p.keyboard.type('weirdo bu')
  await p.keyboard.press('Tab')
  await enter(p)
  await p.keyboard.press('Control+c')
  await terminalOutput(p, 'Build canceled')
  assert.ok(await button(p, 'Flash…').isDisabled())
  await enter(p, 'weirdo --env prototype build')
  await terminalOutput(p, '✓ Verified')
  assert.equal(await p.locator('.panels .selected').innerText(), 'Terminal')
  await enter(p, 'weirdo flash')
  await button(p, 'Use BOOT').waitFor()
  assert.deepEqual(await p.evaluate(() => window.commands), [0xa1, 0xa7])
})

async function mockLogicaPort(p) {
  await p.evaluate(() => {
    window.events = []
    const serial = new EventTarget()
    const port = new EventTarget()
    port.getInfo = () => ({ usbVendorId: 0x16d0, usbProductId: 0x1600 })
    port.open = async ({ baudRate }) => {
      window.events.push(baudRate)
      let reader
      port.readable = new ReadableStream({
        start(c) {
          reader = c
        },
      })
      port.writable = new WritableStream({
        write(data) {
          reader.enqueue(data)
        },
      })
    }
    port.setSignals = async () => {}
    port.close = async () => {
      window.events.push('closed')
    }
    serial.getPorts = async () => [port]
    window.picks = 0
    serial.requestPort = async () => {
      window.picks++
      return port
    }
    Object.defineProperty(navigator, 'serial', { value: serial })
  })
}

test('Logica resumes the selected serial port after WCH verification', async (t) => {
  const p = await start(t)
  await mockLogicaPort(p)
  assert.match(await build(p), /Verified/)
  await button(p, 'Flash…').click()
  await button(p, 'Connect Logica').click()
  await button(p, 'Start loader').click()
  await button(p, 'Replace program on Logica').click()
  await p.getByText(/Verified. Listening at 115200/).waitFor()
  assert.deepEqual(await p.evaluate(() => window.events), [1200, 'closed', 115200])
  assert.equal(await p.evaluate(() => window.picks), 1)
  await button(p, 'Close serial').click()
})

test('terminal monitor uses one serial reader and releases it on interrupt', async (t) => {
  const p = await start(t)
  await mockLogicaPort(p)
  await terminal(p)
  await enter(p, 'weirdo ports')
  await terminalOutput(p, '16d0:1600')
  const log = p.waitForEvent('download')
  await enter(p, 'weirdo monitor --log capture.txt')
  await terminalOutput(p, 'Connected at 115200')
  await p.keyboard.type('loopback')
  await terminalOutput(p, 'loopback')
  await p.keyboard.press('Control+c')
  await terminalOutput(p, 'Serial closed.')
  assert.equal((await readFile(await (await log).path())).toString(), 'loopback')
  assert.deepEqual(await p.evaluate(() => window.events), [115200, 'closed'])
  await p.keyboard.press('Control+l')
  await enter(p, 'history')
  assert.doesNotMatch(await terminalOutput(p, '3  history'), /loopback/)
  await enter(p, 'weirdo monitor --baud=1200')
  await terminalOutput(p, '1200 baud restarts')
  await enter(p, 'weirdo monitor --baud 9600 --seconds 1 --no-input')
  await terminalOutput(p, 'Receive only.')
  await p.keyboard.type('suppressed')
  assert.doesNotMatch(await terminalOutput(p, 'Serial closed.'), /suppressed/)
  assert.deepEqual(await p.evaluate(() => window.events), [115200, 'closed', 9600, 'closed'])
})

test('offline add, lock, tree and remove control which library sources are linked', async (t) => {
  const p = await start(t)
  const { zipSync, strToU8 } = await import('fflate')
  const { gzipSync } = await import('node:zlib')
  const archive = zipSync({
    'Blink-1.0.0/library.properties': strToU8('name=Blink\nversion=1.0.0\n'),
    'Blink-1.0.0/src/Blink.h': strToU8('void blink();'),
    'Blink-1.0.0/src/Blink.cpp': strToU8('#include "Blink.h"\nvoid blink(){delay(100);}'),
  })
  const url = 'https://downloads.arduino.cc/libraries/Blink.zip'
  const index = gzipSync(
    JSON.stringify({
      libraries: [
        {
          name: 'Blink',
          version: '1.0.0',
          url,
          checksum: 'SHA-256:' + createHash('sha256').update(archive).digest('hex'),
        },
      ],
    }),
  )
  await p.evaluate(
    async ({ index, url, archive }) => {
      const cache = await caches.open('weirdo-arduino-archives-v1')
      await cache.put(
        'https://downloads.arduino.cc/libraries/library_index.json.gz',
        new Response(new Uint8Array(index)),
      )
      await cache.put(url, new Response(new Uint8Array(archive)))
    },
    { index: [...index], url, archive: [...archive] },
  )
  await source(p, '#include <Blink.h>\nvoid setup(){} void loop(){blink();}')
  await terminal(p)
  await p.locator('.tree').getByText('weird.toml').click()
  await source(
    p,
    '# keep my project notes\n' + (await readFile('../web/compiler/logica/weird.toml', 'utf8')),
  )
  await button(p, 'Terminal').click()
  await enter(p, 'weirdo add Blink@1.0.0 --offline')
  await terminalOutput(p, '1 Arduino librar')
  await enter(p, 'cat weird.toml')
  await terminalOutput(p, '# keep my project notes')
  await terminalOutput(p, 'libraries/Blink')
  await enter(p, 'weirdo tree --locked')
  await terminalOutput(p, 'Blink 1.0.0 (editable path)')
  await enter(p, 'weirdo cache prune')
  await terminalOutput(p, 'Removed cached library downloads')
  await p.reload()
  await terminal(p)
  await enter(p, 'weirdo build')
  await terminalOutput(p, 'Compiling libraries/Blink/src/Blink.cpp')
  await terminalOutput(p, '✓ Verified')
  await enter(p, 'weirdo remove Blink')
  await terminalOutput(p, '0 Arduino libraries')
  assert.ok(await button(p, 'Flash…').isDisabled())
  await enter(p, 'weirdo build')
  await terminalOutput(p, 'Build stopped')
  await terminalOutput(p, 'Blink.h: No such file')
})

test('a PIOC program runs in the simulator with its steps', async (t) => {
  const p = await start(t)
  assert.equal(await button(p, 'Simulate').count(), 0)
  const create = async (name, text) => {
    await p.getByTitle('New source file').click()
    await p.getByLabel('Filename').fill(name)
    await p.getByLabel('Filename').press('Enter')
    await source(p, text, { paste: true })
  }
  const program = `; Answers each command with the command plus one.
COUNT   EQU   SFR_DATA_REG0
; sim: wait 20us
; sim: send 41
; sim: expect 42
        BS    SFR_PORT_DIR, SB_PORT_DIR0
LOOP:   WAITB WB_DATA_MW_SR_1
        MOVL  1 << SB_PORT_OUT0
        XOR   SFR_PORT_IO, F
        INC   COUNT, F
        MOV   SFR_CTRL_WR, A
        ADDL  1
        MOVA  SFR_CTRL_RD
        BS    SFR_SYS_CFG, SB_INT_REQ
        WAITB WB_DATA_SW_MR_0
        BC    SFR_SYS_CFG, SB_INT_REQ
        JMP   LOOP
`
  await create('echo.asm', program)
  await button(p, 'Simulate').click()
  const output = p.locator('.output')
  await output.getByText('✓ Simulated in').waitFor()
  await output.getByText('IO0 changes 1 time').waitFor()
  const signals = p.getByRole('listbox', { name: 'Signals' })
  const value = (path) => signals.getByTitle(path, { exact: true }).locator('code').innerText()
  await signals.getByTitle('echo.shared.COUNT', { exact: true }).click()
  await p.keyboard.press('ArrowRight')
  await p.keyboard.press('ArrowRight')
  assert.equal(await value('echo.shared.COUNT'), '1')
  assert.equal(await value('echo.host.command'), '41')
  assert.equal(await value('echo.function'), 'LOOP')
  await p.keyboard.press('F9')
  if (process.env.SHOT) await p.waitForTimeout(300)
  if (process.env.SHOT) await p.screenshot({ path: process.env.SHOT })

  // The code shows the line that runs, and steps through it.
  await p.getByRole('button', { name: 'echo.asm', exact: true }).last().click()
  const running = p.locator('.view-overlays .debug-line.next')
  await running.waitFor()
  await p.locator('.line-value-name').getByText('COUNT').first().waitFor()
  await p.keyboard.press('F10')
  if (process.env.SHOT) await p.waitForTimeout(300)
  if (process.env.SHOT) await p.screenshot({ path: process.env.SHOT.replace('.png', '-code.png') })

  // It follows edits, and a step that finds something else is a problem.
  await source(p, program.replace('ADDL  1', 'ADDL  2'), { paste: true })
  await button(p, /^Failed in \d+ ms$/).waitFor()
  await p.getByRole('button', { name: /^Problems/ }).click()
  await p.getByText('the reply is 43, expected 42').waitFor()
  await source(p, program.replace('ADDL  1', 'ADDLW 1'), { paste: true })
  await button(p, 'Check the code').waitFor()
  await source(p, program, { paste: true })
  await button(p, /^Passed in \d+ ms$/).waitFor()

  await terminal(p)
  await enter(p, 'weirdo pioc sim src/echo.asm --waves')
  await terminalOutput(p, 'echo ran for 1 ms')
  await button(p, 'echo waves').waitFor()
})

test('browser PIOC assembly creates a real header and binary for disassembly', async (t) => {
  const p = await start(t)
  await p.getByTitle('New source file').click()
  await p.getByLabel('Filename').fill('led.asm')
  await p.getByLabel('Filename').press('Enter')
  await source(p, 'loop: BS SFR_PORT_IO, 0\n JMP loop\n')
  await terminal(p)
  await enter(p, 'weirdo pioc asm src/led.asm -o src/led.h')
  await terminalOutput(p, 'Wrote src/led.h')
  await enter(p, 'cat src/led.h')
  await terminalOutput(p, '#define LED_LOOP 0x1')
  const pending = p.waitForEvent('download')
  await enter(p, 'weirdo pioc asm src/led.asm --format bin -o led.bin')
  const binary = await readFile(await (await pending).path())
  assert.equal(binary.toString('hex'), '00000b480160')
  await enter(p, 'weirdo pioc disasm led.bin')
  await terminalOutput(p, '001  480B')
  await selectFile(p, binary, 'read.bin')
  await enter(p, 'weirdo pioc disasm read.bin')
  await terminalOutput(p, /Select read.bin to inspect it[\s\S]*002  6001  JMP/)
  await selectFile(p, await readFile('../web/compiler/diretta/boards/diretta.toml'), 'custom.toml')
  await enter(p, 'weirdo board check custom.toml')
  await terminalOutput(p, 'Valid: diretta / ag32vf303kcu6')
  await enter(p, 'weirdo pioc asm src/led.asm -o weird.toml')
  await terminalOutput(p, 'weird.toml already exists')
})

test('terminal checks the loader, keeps inspection read-only and requires erase confirmation', async (t) => {
  const p = await start(t)
  await terminal(p)
  const ops = () => p.evaluate(() => window.commands)
  await enter(p, 'weirdo erase')
  await terminalOutput(p, 'requires --yes')
  await enter(p, 'weirdo erase --yes --all')
  await terminalOutput(p, 'Full SWD erase')
  await enter(p, 'weirdo option-bytes --reset-pin gpio --write')
  await terminalOutput(p, 'read-only inspection')
  assert.deepEqual(await ops(), [])
  await enter(p, 'weirdo info flash')
  await terminalOutput(p, 'Application: 61440 bytes. Data: 2048 bytes.')
  await enter(p, 'weirdo option-bytes')
  await terminalOutput(p, 'a5 5a e7 18')
  assert.deepEqual(await ops(), [0xa1, 0xa7, 0xa1, 0xa7])
  p.once('dialog', (d) => d.dismiss())
  await enter(p, 'weirdo erase --yes')
  await terminalOutput(p, 'Erase canceled')
  assert.equal((await ops()).includes(0xa4), false)
  p.once('dialog', (d) => d.accept())
  await enter(p, 'weirdo erase --yes')
  await terminalOutput(p, 'Logica erased.')
  assert.deepEqual((await ops()).slice(-6), [0xa1, 0xa7, 0xa1, 0xa7, 0xa4, 0xa2])
})

async function mockDiretta(p) {
  const packets = []
  let wrongChip = true
  await p.exposeFunction('acknowledge', (bytes) => {
    const packet = Buffer.from(bytes)
    assert.equal(packet.toString('ascii', 0, 4), 'DUB1')
    assert.equal(packet.readUInt32LE(packet.length - 4), crc32(packet.subarray(0, -4)))
    packets.push({ op: packet[14], data: packet.subarray(16, -4) })
    const ack = Buffer.alloc(20)
    ack.write('DUR1')
    ack.writeUInt32LE(packet.readUInt32LE(4), 4)
    ack.writeUInt32LE(wrongChip ? 1 : 0x40200001, 8)
    ack.writeUInt32LE(crc32(ack.subarray(0, 16)), 16)
    return Array.from(ack)
  })
  await p.evaluate(() => {
    window.rates = []
    window.pickers = 0
    let reply
    const port = Object.assign(new EventTarget(), {
      async open({ baudRate }) {
        window.rates.push(baudRate)
        if (window.changePort && baudRate === 115200) {
          window.changePort = false
          throw new DOMException('Port changed', 'NetworkError')
        }
      },
      async setSignals() {},
      async close() {},
      readable: {
        getReader: () => ({
          async read() {
            if (window.monitorOnly)
              return new Promise((resolve) => {
                this.done = resolve
              })
            return { value: new Uint8Array(reply), done: false }
          },
          cancel() {
            this.done?.({ done: true })
          },
          releaseLock() {},
        }),
      },
      writable: {
        getWriter: () => ({
          async write(bytes) {
            reply = await window.acknowledge(Array.from(bytes))
          },
          abort() {},
          releaseLock() {},
        }),
      },
    })
    Object.defineProperty(navigator, 'serial', {
      value: {
        getPorts: async () => {
          if (!window.allowReuse) return []
          window.monitorOnly = true
          return [port]
        },
        requestPort: async () => {
          window.pickers++
          return port
        },
      },
    })
    Object.defineProperty(navigator, 'usb', { value: undefined })
  })
  return {
    packets,
    correctChip() {
      wrongChip = false
    },
  }
}

async function selectFile(p, bytes, name = 'test.elf') {
  await p.evaluate(
    ({ data, name }) => {
      window.showOpenFilePicker = async () => [
        { getFile: async () => new File([Uint8Array.from(data)], name) },
      ]
    },
    { data: Array.from(bytes), name },
  )
}

const noUsb = (p) => p.getByRole('dialog', { name: 'This program has no USB' })

test('an imported Logica program without USB warns before the upload until turned off', async (t) => {
  const p = await start(t)
  assert.match(await build(p), /Verified /)
  const elf = await artifact(p, 'ELF')
  // Without the name of its buffers, the program looks like one that never starts USB.
  const name = elf.indexOf('weird_hal_wch3usb3DMA')
  assert.ok(name > 0)
  elf.write('x', name)
  const load = async () => {
    await selectFile(p, elf)
    await terminal(p)
    await enter(p, 'weirdo flash test.elf')
    await p.getByText('test.elf · Flash', { exact: true }).waitFor()
  }
  await load()
  const replace = button(p, 'Replace program on Logica')
  const review = async () => {
    await button(p, 'Flash…').click()
    await button(p, 'Use BOOT').click()
    await replace.click()
  }
  const uploads = () =>
    p.evaluate(() => window.commands.filter((command) => command === 0xa4).length)
  await review()
  await noUsb(p)
    .getByText(/hold BOOT while plugging in/)
    .waitFor()
  await noUsb(p).getByRole('button', { name: 'Cancel' }).click()
  assert.equal(await uploads(), 0)
  await replace.click()
  await noUsb(p).getByLabel('Don’t remind me again').check()
  await noUsb(p).getByRole('button', { name: 'Flash anyway' }).click()
  await p.getByText(/This program has no USB, so the board disconnects/).waitFor()
  assert.equal(await uploads(), 1)

  // The choice stays after a reload, and Settings turns the warning on again.
  await p.reload()
  await p.waitForSelector('.view-lines')
  await load()
  await review()
  await p.getByText(/This program has no USB, so the board disconnects/).waitFor()
  assert.equal(await noUsb(p).count(), 0)
  await p.getByTitle('Settings', { exact: true }).click()
  const warn = p.getByLabel('Warn before flashing a program without USB')
  assert.ok(!(await warn.isChecked()))
  await warn.check()
  await review()
  await noUsb(p).waitFor()
})

test('a Diretta circuit without USB warns before the upload', async (t) => {
  const p = await start(t)
  await p.context().setOffline(false)
  await circuit(p)
  const manifest = await readFile('../web/compiler/diretta/weird.toml', 'utf8')
  const usb = '[env.prototype.fabric.cores.usb]\ncore = "usb0"\n'
  assert.ok(manifest.includes(usb))
  await source(p, 'void setup() { pinMode(18, OUTPUT); }\nvoid loop() { digitalWrite(18, HIGH); }')
  await p.locator('.tree').getByText('weird.toml', { exact: true }).click()
  await source(p, manifest.replace(usb, ''), { paste: true })
  const log = await buildCircuit(p)
  assert.match(log, /✓ Verified /, log)
  const { packets, correctChip } = await mockDiretta(p)
  correctChip()
  await button(p, 'Flash…').click()
  await button(p, 'Connect Diretta').click()
  await button(p, 'Replace program and FPGA circuit on Diretta').click()
  await noUsb(p)
    .getByText(/double-tap RESET/)
    .waitFor()
  assert.ok(packets.every((packet) => packet.op === 0))
  await noUsb(p).getByRole('button', { name: 'Flash anyway' }).click()
  await p.getByText(/Double-tap RESET to upload again/).waitFor()
  assert.equal(packets.at(-1).op, 4)
})

test('offline flash checks a selected ELF before offering a loader and clears stale builds', async (t) => {
  const p = await start(t)
  assert.match(await build(p), /Verified/)
  const elf = await artifact(p, 'ELF')
  await selectFile(p, elf)
  await terminal(p)
  await enter(p, 'weirdo flash test.elf')
  await p.getByText('test.elf · Flash', { exact: true }).waitFor()
  assert.deepEqual(await p.evaluate(() => window.commands), [])
  await selectFile(p, [0, 1, 2, 3])
  await terminal(p)
  await enter(p, 'weirdo flash test.elf')
  await terminalOutput(p, 'Build stopped')
  assert.ok(await button(p, 'Flash…').isDisabled())
  assert.deepEqual(await p.evaluate(() => window.commands), [])
})

for (const packed of [false, true]) {
  const path = packed ? process.env.WEIRDO_TEST_PYTHON_ELF : process.env.WEIRDO_TEST_RAM_ELF
  test(
    packed
      ? 'Diretta flash sends both native Python slots and skips the loader record'
      : 'Diretta run uses RAM and the exact desktop program with the bundled fabric',
    { skip: !path },
    async (t) => {
      const p = await start(t)
      await p.locator('.name').click()
      await button(p, 'New Diretta project').click()
      // The bundled CLI's RAM starter has USB only. Its ELF must be checked
      // against the Rust circuit, not the Arduino circuit with extra GPIO.
      if (!packed) await p.getByRole('radio', { name: 'Rust', exact: true }).check()
      p.setDefaultTimeout(40000)
      await button(p, 'Create').click()
      await p.getByText('Ready to build for Diretta').waitFor()
      await p.reload()
      await p.waitForSelector('.view-lines')
      const { packets, correctChip } = await mockDiretta(p)
      correctChip()
      await selectFile(p, await readFile(path))
      await terminal(p)
      await enter(p, packed ? 'weirdo run test.elf' : 'weirdo flash test.elf')
      await terminalOutput(p, 'Build stopped')
      await enter(p, packed ? 'weirdo flash test.elf' : 'weirdo run test.elf')
      await p.getByText(packed ? /test.elf · Flash · MicroPython/ : /test.elf · RAM/).waitFor()
      assert.deepEqual(packets, [])
      await button(p, 'Connect Diretta').click()
      if (packed) await p.getByLabel('Open serial after upload').uncheck()
      await button(p, packed ? 'Install MicroPython on Diretta' : 'Run in RAM on Diretta').click()
      await p.getByText(/Verified. Click Open serial/).waitFor()
      assert.deepEqual(
        packets.slice(0, 3).map((p) => p.op),
        [0, 0, packed ? 2 : 1],
      )
      const pack = JSON.parse(await readFile('../web/compiler/pack/diretta-rust.json', 'utf8'))
      assert.deepEqual(
        Buffer.concat(packets.filter((p) => p.op === 3).map((p) => p.data)),
        Buffer.concat([
          await readFile(path + '.bin'),
          packed ? await readFile(path + '-vm.bin') : Buffer.from(pack['fabric.bin'], 'base64'),
        ]),
      )
      assert.equal(packets.at(-1).op, 4)
    },
  )
}

test('Diretta erase needs a known chip and confirmation on the same connection', async (t) => {
  const p = await start(t)
  await p.locator('.name').click()
  await button(p, 'New Diretta project').click()
  await button(p, 'Create').click()
  await p.getByText('Ready to build for Diretta').waitFor()
  await p.reload()
  await p.waitForSelector('.view-lines')
  const { packets, correctChip } = await mockDiretta(p)
  await terminal(p)
  await enter(p, 'weirdo erase --yes')
  await terminalOutput(p, 'Invalid response')
  correctChip()
  p.once('dialog', (d) => d.dismiss())
  await enter(p, 'weirdo erase --yes')
  await terminalOutput(p, 'Erase canceled')
  assert.deepEqual(
    packets.map((p) => p.op),
    [0, 0],
  )
  p.once('dialog', (d) => d.accept())
  await enter(p, 'weirdo erase --yes')
  await terminalOutput(p, 'Erased the saved program and circuit')
  assert.deepEqual(
    packets.map((p) => p.op),
    [0, 0, 0, 5],
  )
})

test('offline Diretta MicroPython builds changed source and imported modules into both flash slots', async (t) => {
  const p = await start(t)
  await terminal(p)
  await enter(p, 'weirdo init nope --board logica --runtime micropython')
  await terminalOutput(p, 'MicroPython on Diretta')
  await enter(p, 'weirdo init py --board diretta --runtime micropython')
  await p.getByText('Ready to build for Diretta').waitFor()
  await p.waitForSelector('.view-lines')
  assert.match(await build(p), /Checked both MicroPython slots/)
  const starter = await artifact(p, 'Binary')
  assert.ok(starter.includes('from machine import Pin'))
  await source(p, 'import helper\nprint("hello from python")\n')
  await p.getByTitle('New source file').click()
  await p.getByLabel('Filename').fill('helper.py')
  await p.getByLabel('Filename').press('Enter')
  await source(p, 'print(42)\n')
  await p.reload()
  await p.waitForSelector('.view-lines')
  await terminal(p)
  await enter(p, 'weirdo sync --locked --offline')
  await terminalOutput(p, 'browser compiler ready.')
  await enter(p, 'weirdo build')
  await terminalOutput(p, '✓ Verified')
  await button(p, 'Output').click()
  const binary = await artifact(p, 'Binary')
  const vm = await artifact(p, 'MicroPython VM')
  assert.equal(binary.length, 36864)
  assert.equal(vm.length, 99944)
  assert.ok(binary.includes('helper.py\0main.py\0\0'))
  assert.ok(binary.includes('print(42)\n\0import helper\nprint("hello from python")\n\0'))
  assert.ok(!binary.includes('from machine import Pin'))
  const elf = await artifact(p, 'ELF')
  if (process.env.WEIRDO_TEST_PYTHON_VM) {
    const { execFileSync } = await import('node:child_process')
    execFileSync(process.env.WEIRDO_TEST_PYTHON_VM, ['../web/compiler/test_vm.py'], {
      input: elf,
      stdio: ['pipe', 'inherit', 'inherit'],
    })
  }
  await source(p, '#' + 'x'.repeat(37000), { paste: true })
  assert.match(await build(p), /exceed the application slot/)
  assert.ok(await button(p, 'Flash…').isDisabled())
  assert.deepEqual(await p.evaluate(() => window.commands), [])
})

test('runtime picker keeps the original draft and exports editable Rust starters offline', async (t) => {
  const { unzipSync, strFromU8 } = await import('fflate')
  const p = await start(t)
  await source(p, '// original Arduino sketch\nvoid setup() {} void loop() {}')
  await button(p, 'Choose runtime for Logica').click()
  const radio = (name) => p.getByRole('radio', { name, exact: true })
  assert.equal(await radio('Arduino').isChecked(), true)
  assert.equal(await radio('MicroPython').count(), 0)
  await p.getByLabel('Project name').fill('my-async-app')
  await radio('Embassy').check()
  await button(p, 'Create').click()
  await p.getByText('Ready to build for Logica').waitFor()
  assert.equal(await button(p, 'Build').count(), 1)
  await source(p, '// my async application')
  await p.reload()
  await p.getByText('Ready to build for Logica').waitFor()
  await p.locator('.name').click()
  const files = unzipSync(await artifact(p, 'Export ZIP'))
  assert.equal(strFromU8(files['src/main.rs']), '// my async application')
  assert.match(strFromU8(files['weird.toml']), /executor = "embassy"/)
  for (const path of [
    'Cargo.toml',
    'vendor/weird-hal/Cargo.toml',
    'boards/logica.toml',
    'build.rs',
    '.cargo/config.toml',
  ])
    assert.ok(files[path]?.length, path)
  await terminal(p)
  await enter(p, 'weirdo build')
  await terminalOutput(p, 'Missing main entry')
  await p.locator('.name').click()
  await button(p, 'New Diretta project').click()
  await radio('MicroPython').waitFor()
  await radio('Rust').check()
  await button(p, 'Create').click()
  await p.getByText('Ready to build for Diretta').waitFor()
  await p.locator('.name').click()
  const rust = unzipSync(await artifact(p, 'Export ZIP'))
  assert.match(strFromU8(rust['weird.toml']), /executor = "none"/)
  assert.ok(rust['src/main.rs'].length)
  await button(p, 'Choose runtime for Diretta').click()
  assert.ok(await radio('Rust').isChecked())
  await radio('MicroPython').check()
  await button(p, 'Create').click()
  await p.getByText('Ready to build for Diretta').waitFor()
  await p.locator('.tabs .active').filter({ hasText: 'main.py' }).waitFor()
  await p.locator('.name').click()
  await p.locator('.menu button').filter({ hasText: 'logica-blink' }).click()
  await p.getByText('Ready to build for Logica').waitFor()
  await p.locator('.name').click()
  const original = unzipSync(await artifact(p, 'Export ZIP'))
  assert.match(strFromU8(original['src/main.cpp']), /original Arduino sketch/)
})

test('terminal Rust projects save and reopen with their SDK and extra modules', async (t) => {
  const p = await start(t)
  await terminal(p)
  await enter(p, 'weirdo init clock --board logica --runtime rust')
  await p.locator('.tabs .active').filter({ hasText: 'main.rs' }).waitFor()
  await p.locator('[title="New source file"]').click()
  await p.getByLabel('Filename').press('Enter')
  await p.locator('.tabs .active').filter({ hasText: 'helpers.rs' }).waitFor()
  await source(p, 'pub const PERIOD: u32 = 250;')
  await p.evaluate(async () => {
    const root = await navigator.storage.getDirectory()
    const dir = await root.getDirectoryHandle('clock', { create: true })
    window.showDirectoryPicker = async () => dir
  })
  await p.locator('.name').click()
  await button(p, 'Save in new folder').click()
  await p
    .getByText(/Saved to clock/)
    .first()
    .waitFor({ timeout: 30000 })
  await p.locator('.name').click()
  await button(p, 'New Logica project').click()
  await button(p, 'Create').click()
  await p.getByText('Ready to build for Logica').waitFor()
  await p.locator('.name').click()
  await button(p, 'Open folder').click()
  await p.getByText('Ready to build for Logica').waitFor({ timeout: 30000 })
  await p.locator('.tree').getByText('helpers.rs').click()
  await p.locator('.tabs .active').filter({ hasText: 'helpers.rs' }).waitFor()
  await p
    .locator('.view-lines')
    .getByText(/PERIOD/)
    .first()
    .waitFor()
  await button(p, 'Build').click()
  await button(p, 'Cancel').click()
  await p
    .locator('.output')
    .getByText(/Build canceled/)
    .waitFor()
  assert.ok(await button(p, 'Flash…').isDisabled())
  assert.match(await build(p), /Verified /)

  // A local build script must never run in the browser or be silently ignored.
  await p.evaluate(async () => {
    const folder = await window.showDirectoryPicker()
    const script = await folder.getFileHandle('build.rs')
    const file = await script.createWritable()
    await file.write('fn main() { panic!("local build script"); }')
    await file.close()
  })
  await p.locator('.name').click()
  await button(p, 'New Logica project').click()
  await button(p, 'Create').click()
  await p.locator('.tabs .active').filter({ hasText: 'main.cpp' }).waitFor()
  await p.locator('.name').click()
  await button(p, 'Open folder').click()
  await p
    .locator('.output')
    .getByText(/Experimental browser SDK/)
    .waitFor({ timeout: 30000 })
  assert.match(await build(p), /build.rs differs from the browser SDK/)
  assert.ok(await button(p, 'Flash…').isDisabled())
  assert.deepEqual(await p.evaluate(() => window.commands), [])
})

test('workbench creates files inline, reuses previews and keeps unfinished project setup', async (t) => {
  const p = await start(t)
  const tree = p.locator('.tree')
  const tabs = p.locator('.tabs')
  const input = p.getByRole('textbox', { name: 'Filename' })
  await p.getByTitle('New source file', { exact: true }).click()
  assert.equal(await p.getByRole('dialog').count(), 0)
  await input.fill('main.cpp')
  await input.press('Enter')
  await tree.getByRole('alert').waitFor()
  await input.press('Escape')
  assert.equal(await input.count(), 0)
  await p.getByTitle('New source file', { exact: true }).click()
  await input.fill('other.cpp')
  await input.press('Enter')
  await tabs.locator('.active').filter({ hasText: 'other.cpp' }).waitFor()
  await p.getByTitle('Close src/other.cpp').click()
  await tree.getByText('weird.toml').click()
  await tabs.locator('.preview').filter({ hasText: 'weird.toml' }).waitFor()
  await tree.getByText('other.cpp').click()
  assert.equal(await tabs.getByText('weird.toml').count(), 0)
  await source(p, '// keep this file')
  assert.equal(await tabs.locator('.preview').count(), 0)
  await tree.getByText('weird.toml').dblclick()
  assert.equal(await tabs.locator('.preview').count(), 0)
  await button(p, 'Choose runtime for Logica').click()
  await p.getByLabel('Project name').fill('save-my-setup')
  await p.locator('.board-options label').filter({ hasText: 'Diretta' }).click()
  await p.getByRole('radio', { name: 'MicroPython' }).check()
  assert.equal(await p.getByRole('dialog').count(), 0)
  await tabs.getByText('other.cpp').click()
  await p.locator('.view-lines').getByText(/keep/).first().waitFor()
  await tabs.getByText('New project').click()
  assert.equal(await p.getByLabel('Project name').inputValue(), 'save-my-setup')
  assert.ok(await p.getByRole('radio', { name: 'MicroPython' }).isChecked())
  await button(p, 'Cancel').click()
  await tabs.locator('.active').filter({ hasText: 'other.cpp' }).waitFor()
  await p.getByText('Ready to build for Logica').waitFor()
  await tabs.getByText('other.cpp').dragTo(tabs.getByText('main.cpp'))
  await p.reload()
  await tabs.locator('.active').filter({ hasText: 'other.cpp' }).waitFor()
  assert.equal(await tabs.locator('div button:first-child').first().innerText(), 'other.cpp')
  await p.getByTitle('Close src/other.cpp').click()
  await p.keyboard.press('F1')
  await p.getByRole('combobox').fill('>reopen')
  await p.keyboard.press('Enter')
  await tabs.locator('.active').filter({ hasText: 'other.cpp' }).waitFor()
})

test('workbench file and command pickers, project search and terminal restore focus', async (t) => {
  const p = await start(t)
  const press = (key) => p.keyboard.press(key)
  const quick = p.getByRole('combobox')
  await press('ControlOrMeta+p')
  await quick.fill('mncpp:8:4')
  await press('Enter')
  await p.locator('.position').filter({ hasText: 'Ln 8, Col 4' }).waitFor()
  await press('Control+g')
  await quick.fill(':10')
  await press('Enter')
  await p.locator('.position').filter({ hasText: 'Ln 10, Col 1' }).waitFor()
  await press('ControlOrMeta+Shift+f')
  const input = p.getByLabel('Search project')
  assert.ok(await input.evaluate((el) => document.activeElement === el))
  await p.keyboard.type('led_builtin')
  await p.locator('.search-pane mark').first().waitFor()
  await p.getByTitle('Match case').click()
  await p
    .locator('.search-pane')
    .getByText(/0 matches/)
    .waitFor()
  await input.fill('LED_BUILTIN')
  await p.locator('.search-pane mark').first().click()
  await p.locator('.position').filter({ hasText: 'Ln 10, Col 24' }).waitFor()
  await press('F1')
  await quick.fill('>show terminal')
  await press('Enter')
  await terminalOutput(p, 'Type weirdo')
  await p.keyboard.type('pw')
  await press('F1')
  await quick.waitFor()
  await press('Escape')
  await enter(p, 'd')
  await terminalOutput(p, '❯ pwd\n/')
  await press('Control+Backquote')
  await p.locator('.console').waitFor({ state: 'hidden' })
  await press('Control+Backquote')
  await p.locator('.terminal-host').waitFor()
  await terminalOutput(p, '❯ pwd\n/')
  await p.locator('.terminal-host :focus').waitFor()
  await press('F1')
  await quick.fill('>toggle side')
  await press('Enter')
  await p.locator('aside').waitFor({ state: 'hidden' })
  await press('ControlOrMeta+Shift+e')
  await p.locator('.tree').waitFor()
})

test('workbench remembers resized panes, toggles the panel and fits narrow screens', async (t) => {
  const p = await start(t)
  const width = () => p.locator('aside').evaluate((el) => el.offsetWidth)
  const height = () => p.locator('.console').evaluate((el) => el.offsetHeight)
  const w = await width()
  const h = await height()
  await p.getByRole('separator', { name: 'Explorer width' }).press('ArrowRight')
  await p.getByRole('separator', { name: 'Panel height' }).press('ArrowUp')
  assert.equal(await width(), w + 16)
  assert.equal(await height(), h + 16)
  await p.reload()
  await p.waitForSelector('.view-lines')
  assert.equal(await width(), w + 16)
  assert.equal(await height(), h + 16)
  await p.getByTitle('Maximize panel').click()
  assert.ok((await height()) > h + 100)
  await p.getByTitle('Restore panel').click()
  await p.getByTitle('Close panel').click()
  await p.locator('.console').waitFor({ state: 'hidden' })
  await p.keyboard.press('ControlOrMeta+j')
  await p.locator('.console').waitFor()
  await p.setViewportSize({ width: 390, height: 760 })
  await p.locator('aside').waitFor({ state: 'hidden' })
  await p.getByTitle('Close panel').click()
  await p.getByTitle('Open panel').click()
  await p.getByTitle('Toggle explorer').click()
  await button(p, 'Search').click()
  await p.getByLabel('Search project').waitFor()
  await p.getByTitle('Close side bar').click()
  await p.locator('.name').click()
  await button(p, 'New Diretta project').click()
  await p.getByRole('radio', { name: 'MicroPython' }).check()
  assert.equal(
    await p.locator('.new-project').evaluate((el) => el.scrollWidth <= el.clientWidth),
    true,
  )
  assert.equal(await p.locator('header').evaluate((el) => el.scrollWidth <= el.clientWidth), true)
})

test('multi-cursor and line commands edit and undo within the same model', async (t) => {
  const { unzipSync, strFromU8 } = await import('fflate')
  const p = await start(t)
  const exportCode = async () => {
    await p.locator('.name').click()
    return strFromU8(unzipSync(await artifact(p, 'Export ZIP'))['src/main.cpp'])
  }
  await source(p, 'int x;\nint x;')
  await p.reload()
  await p.waitForSelector('.view-lines')
  const cursor = p.locator('.monaco-editor [role=textbox]').first()
  await p.keyboard.press('Control+g')
  await p.getByRole('combobox').fill(':1:2')
  await p.keyboard.press('Enter')
  await p.locator('.position').filter({ hasText: 'Ln 1, Col 2' }).waitFor()
  await p.keyboard.press('ControlOrMeta+d')
  await p.keyboard.press('ControlOrMeta+d')
  await p.keyboard.type('long')
  const after = await exportCode()
  assert.equal(after, 'long x;\nlong x;')
  await cursor.focus()
  await p.keyboard.press('ControlOrMeta+z')
  assert.equal(await exportCode(), 'int x;\nint x;')
  await source(p, '// first\n// second')
  await p.keyboard.press('Alt+ArrowUp')
  assert.equal(await exportCode(), '// second\n// first')
})

test('editable TOML validates offline, protects uploads, survives broken drafts and builds after repair', async (t) => {
  const p = await start(t)
  const { unzipSync, strFromU8 } = await import('fflate')
  const project = await readFile('../web/compiler/logica/weird.toml', 'utf8')
  const original = await readFile('../web/compiler/logica/boards/logica.toml', 'utf8')
  const profile =
    '# bench setup\n' + project.replaceAll('prototype', 'lab').replace('features = []', '')
  const board = '# matches the hardware\n' + original.replaceAll('5840', '0x16d0')
  const tree = p.locator('.tree')
  await tree.getByText('weird.toml').click()
  await source(p, profile)
  await tree.getByText('boards', { exact: true }).click()
  await tree.getByText('logica.toml').click()
  await source(p, board)
  assert.match(await build(p), /Verified /)
  assert.equal(await button(p, 'Flash…').isDisabled(), false)
  await source(p, board.replace('115200', '9600'))
  assert.ok(await button(p, 'Flash…').isDisabled())
  await button(p, 'Build').click()
  const problems = p.locator('.console .failure')
  await problems.filter({ hasText: 'console.baud' }).click()
  await p.locator('.position').filter({ hasText: 'Ln 13, Col 8' }).waitFor()
  await terminal(p)
  await enter(p, 'weirdo flash')
  await terminalOutput(p, 'console.baud')
  assert.deepEqual(await p.evaluate(() => window.commands), [])
  await source(p, board)
  await tree.getByText('weird.toml').click()
  await source(p, 'schema = 1\n[env.invalid')
  await p.reload()
  await button(p, 'Show problems').click()
  await p.locator('.problems section').filter({ hasText: 'weird.toml' }).waitFor()
  await problems.filter({ hasText: '2:' }).waitFor()
  await p.locator('.name').click()
  const draft = unzipSync(await artifact(p, 'Export ZIP'))
  assert.equal(strFromU8(draft['weird.toml']), 'schema = 1\n[env.invalid')
  assert.equal(strFromU8(draft['boards/logica.toml']), board)
  await source(p, profile)
  await p.getByText('No compiler errors').waitFor()
  assert.match(await build(p), /Verified /)
})

test('offline folder repair and renamed environment round trip', async (t) => {
  const p = await start(t)
  const board = await readFile('../web/compiler/logica/boards/logica.toml', 'utf8')
  const manifest =
    (await readFile('../web/compiler/logica/weird.toml', 'utf8')).replaceAll('prototype', 'daily') +
    '\n# preserve this when editing the board\n'
  await p.evaluate(
    async ({ board }) => {
      const root = await navigator.storage.getDirectory()
      const folder = await root.getDirectoryHandle('repair', { create: true })
      window.showDirectoryPicker = async () => folder
      for (const [path, content] of Object.entries({
        'weird.toml': 'bad = [',
        'boards/logica.toml': board,
        'src/main.cpp': 'void setup(){} void loop(){}',
      })) {
        const parts = path.split('/')
        const dir =
          parts.length > 1 ? await folder.getDirectoryHandle(parts[0], { create: true }) : folder
        const writer = await (
          await dir.getFileHandle(parts.at(-1), { create: true })
        ).createWritable()
        await writer.write(content)
        await writer.close()
      }
    },
    { board },
  )
  await p.locator('.name').click()
  await button(p, 'Open folder').click()
  await p.locator('.name').filter({ hasText: 'repair' }).waitFor()
  await button(p, 'Show problems').click()
  await p.locator('.console .failure').first().click()
  await source(p, manifest)
  await p.getByText('No compiler errors').waitFor()
  await button(p, 'Save to folder').click()
  await p.locator('footer').filter({ hasText: 'Saved to repair' }).waitFor()
  assert.equal(
    await p.evaluate(async () =>
      (
        await (await (await window.showDirectoryPicker()).getFileHandle('weird.toml')).getFile()
      ).text(),
    ),
    manifest,
  )
  await p.locator('.name').click()
  await button(p, 'Open folder').click()
  await p.getByText('Ready to build for Logica').waitFor()
  await terminal(p)
  await enter(p, 'weirdo --env daily build')
  await terminalOutput(p, '✓ Verified')
})

test('Rust and Embassy compile edited modules offline for both CPU and memory profiles', async (t) => {
  const p = await start(t)
  p.setDefaultTimeout(35000)
  assert.equal(await p.evaluate(() => crossOriginIsolated), true)
  const starters = JSON.parse(await readFile('rust-starters.json', 'utf8'))
  for (const target of ['diretta', 'logica'])
    for (const runtime of ['rust', 'embassy']) {
      const board = target === 'diretta' ? 'Diretta' : 'Logica'
      const ram = target === 'diretta' && runtime === 'rust'
      await p.locator('.name').click()
      await button(p, 'New ' + board + ' project').click()
      await p
        .getByRole('radio', { name: runtime === 'rust' ? 'Rust' : 'Embassy', exact: true })
        .check()
      await button(p, 'Create').click()
      await p
        .locator('.output')
        .getByText(/Experimental browser SDK/)
        .waitFor()
      const log = await build(p)
      assert.match(log, /Verified /, log)
      assert.match(log, ram ? /riscv32imac-unknown-none-elf/ : /riscv32imc-unknown-none-elf/)
      assert.ok(await button(p, ram ? 'Run…' : 'Flash…').isEnabled())
      const before = await artifact(p, 'Binary')
      const elf = await artifact(p, 'ELF')
      t.diagnostic(
        `${target} ${runtime} · ${before.length} bytes · ${createHash('sha256').update(before).digest('hex')}`,
      )
      assert.equal(elf.readUInt16LE(18), 243)
      assert.ok(elf.includes(Buffer.from('browser_main')))
      if (runtime === 'embassy') assert.ok(elf.includes(Buffer.from('browser_spawn')))
      if (target === 'diretta' && runtime === 'embassy' && process.env.WEIRDO_TEST_RUST_VM) {
        const { execFileSync } = await import('node:child_process')
        execFileSync(process.env.WEIRDO_TEST_RUST_VM, ['../web/compiler/test_rust.py'], {
          input: elf,
          stdio: ['pipe', 'inherit', 'inherit'],
        })
      }
      if (target === 'logica') assert.ok(elf.includes(Buffer.from('__weird_ch32_usb_recovery')))
      if (ram) assert.ok(before.length <= 8192)
      if (target === 'logica') {
        const doc = runtime === 'rust' ? 'logica' : 'embassy'
        const guide = await readFile('../docs/src/content/docs/hal/' + doc + '.md', 'utf8')
        const lesson = guide.split('```rust\n')[1].split('```')[0]
        assert.match(lesson, /board::pin!/)
        await source(p, lesson)
        const built = await build(p)
        assert.match(built, /Verified /, built)
        assert.ok((await artifact(p, 'ELF')).includes(Buffer.from('browser_led')))
      }
      const main = starters[target][runtime]['src/main.rs']
      await p.getByTitle('New source file', { exact: true }).click()
      await p.getByLabel('Filename').press('Enter')
      await p.locator('.tabs .active').filter({ hasText: 'helpers.rs' }).waitFor()
      await source(p, 'pub fn marker() { core::hint::black_box(0x724f5354u32); }')
      await p.locator('.tabs').getByText('main.rs').click()
      const code =
        main.replace(/(fn main\([^)]*\) -> ! \{)/, '$1\n    helpers::marker();') +
        '\nmod helpers;\n'
      await source(p, code)
      assert.ok(await button(p, ram ? 'Run…' : 'Flash…').isDisabled())
      if (target === 'diretta' && runtime === 'embassy') {
        await terminal(p)
        await enter(p, 'weirdo build')
        await terminalOutput(p, '✓ Verified')
        await button(p, 'Output').click()
      } else assert.match(await build(p), /Verified /)
      assert.notDeepEqual(await artifact(p, 'Binary'), before)
      if (target === 'diretta' && runtime === 'embassy') {
        await selectFile(p, elf)
        await terminal(p)
        await enter(p, 'weirdo flash test.elf')
        await p.getByText(/test\.elf · Flash · Bundled FPGA circuit/).waitFor()
      }
      await p.locator('.tree').getByText('helpers.rs').click()
      await p.locator('.tabs .active').filter({ hasText: 'helpers.rs' }).waitFor()
      await source(p, '// invalid type\npub fn marker() { let _: u32 = "wrong"; }')
      assert.match(await build(p), /src\/helpers.rs:2:\d+: error: mismatched types/)
      assert.ok(await button(p, ram ? 'Run…' : 'Flash…').isDisabled())
      assert.deepEqual(await p.evaluate(() => window.commands), [])
    }
})

test('another tab cannot start a second loader session during confirmation', async (t) => {
  const first = await start(t)
  const second = await first.context().newPage()
  await second.addInitScript(() => {
    window.requests = 0
    Object.defineProperty(navigator, 'usb', {
      value: {
        requestDevice: async () => {
          window.requests++
          throw Error('picker opened')
        },
      },
    })
  })
  await second.goto(first.url())
  for (const page of [first, second]) {
    await page.waitForSelector('.view-lines')
    assert.match(await build(page), /Verified /)
    await button(page, 'Flash…').click()
    await button(page, 'Use BOOT').click()
    if (page === first) await button(first, 'Replace program on Logica').waitFor()
  }
  await second.getByText(/Another tab is using the loader/).waitFor()
  assert.equal(await second.evaluate(() => window.requests), 0)
  await button(first, 'Cancel').click()
  await second.waitForFunction(
    async () => !(await navigator.locks.query()).held.some((l) => l.name === 'weirdo-loader'),
  )
  await button(second, 'Use BOOT').click()
  await second.getByText(/picker opened/).waitFor()
  assert.equal(await second.evaluate(() => window.requests), 1)
})

test('Diretta bare Rust can build for flash and switch back to RAM', async (t) => {
  const p = await start(t)
  p.setDefaultTimeout(40000)
  await p.locator('.name').click()
  await button(p, 'New Diretta project').click()
  await p.getByRole('radio', { name: 'Rust', exact: true }).check()
  await p.getByRole('checkbox', { name: /Build for flash/ }).check()
  await button(p, 'Create').click()
  await p
    .locator('.output')
    .getByText(/Experimental browser SDK/)
    .waitFor()
  const files = JSON.parse(await readFile('rust-starters.json', 'utf8')).diretta.rust
  const code = files['src/main.rs']
    .replace(
      'let _ = board::init();',
      'let mut usb = board::init().fabric.usb;\n    let mut buf=[0u8; 64];',
    )
    .replace(
      'core::hint::spin_loop();',
      'let n=usb.read(&mut buf);\n        for b in &mut buf[..n] { *b ^= 0x20; }\n        let mut sent=0;\n        while sent<n { sent+=usb.write(&buf[sent..n]); }',
    )
  await source(p, code)
  const log = await build(p)
  assert.match(log, /Verified /, log)
  assert.ok(await button(p, 'Flash…').isEnabled())
  const binary = await artifact(p, 'Binary')
  const fabric = await artifact(p, 'FPGA circuit')
  assert.equal(fabric.length, 99944)
  assert.equal((await artifact(p, 'ELF')).readUInt32LE(24), 0x8001d000)
  await p.reload()
  await p.waitForSelector('.view-lines')
  await p.getByText('weird.toml', { exact: true }).first().click()
  await source(p, files['weird.toml'])
  assert.match(await build(p), /Verified /)
  assert.ok(await button(p, 'Run…').isEnabled())
  assert.notDeepEqual(await artifact(p, 'Binary'), binary)
})

test('a Verilog file goes to fabric from any folder', async (t) => {
  const p = await start(t)
  await circuit(p, /^Rust/)
  const name = p.getByLabel('Filename')
  await p.getByTitle('New source file').click()
  await name.fill('notes.txt')
  await name.press('Enter')
  await p.getByText('Use a name such as helpers.rs or fabric/blinker.v.').waitFor()
  await name.fill('fabric/edges.v')
  await name.press('Enter')
  await p.locator('.tree').getByText('edges.v', { exact: true }).waitFor()
  await p.getByTitle('New source file').click()
  await name.fill('lamp.v')
  await name.press('Enter')
  await p.locator('.tree').getByText('lamp.v', { exact: true }).waitFor()
  await p.locator('.tree').getByText('weird.toml', { exact: true }).click()
  await p.locator('.crumb').getByText('weird.toml').waitFor()
  await p.locator('.monaco-editor [role=textbox]').first().focus()
  await p.keyboard.press(process.platform === 'darwin' ? 'Meta+ArrowDown' : 'Control+End')
  await p.locator('.view-line', { hasText: 'fabric/lamp.v' }).waitFor()
  await p.getByTitle('New source file').click()
  await name.fill('src/helpers.rs')
  await name.press('Enter')
  await p.locator('.crumb').getByText('src / helpers.rs').waitFor()
})

test('an open tab gets the next version without closing it', async (t) => {
  const latest = await readFile('dist/offline.js', 'utf8')
  // The version before had another Yosys, another part of the page and the same checker.
  const before = latest
    .replace(/weirdware-[0-9a-f]+/, 'weirdware-before')
    .replace(/("\/yosys\/bundle\.js":")[0-9a-f]+/, '$1' + '0'.repeat(64))
  const requests = []
  let worker = before
  const types = { '.html': 'text/html', '.css': 'text/css', '.svg': 'image/svg+xml' }
  const server = createServer(async (request, response) => {
    const path = new URL(request.url, 'http://x').pathname
    requests.push(path)
    const file = extname(path) ? path : '/index.html'
    const body =
      path === '/offline.js' ? worker : await readFile('dist' + file).catch(() => undefined)
    response.writeHead(body === undefined ? 404 : 200, {
      'Content-Type':
        types[extname(file)] ??
        (/\.m?js$/.test(file) ? 'text/javascript' : 'application/octet-stream'),
      'Cache-Control': 'no-cache',
      'Cross-Origin-Opener-Policy': 'same-origin',
      'Cross-Origin-Embedder-Policy': 'require-corp',
    })
    response.end(body)
  })
  await new Promise((done) => server.listen(0, '127.0.0.1', done))
  const browser = await chromium.launch({ channel: process.env.CHROME_CHANNEL || 'chrome' })
  t.after(async () => {
    await browser.close()
    server.closeAllConnections()
    server.close()
  })
  const p = await (await browser.newContext()).newPage()
  p.setDefaultTimeout(15000)
  await p.goto(`http://127.0.0.1:${server.address().port}/`)
  await p.waitForFunction(() => navigator.serviceWorker.controller)
  const versions = () => p.evaluate(async () => (await caches.keys()).sort())
  assert.deepEqual(await versions(), ['weirdware-before'])
  // One tool is downloaded, and a part of the page that the next version lacks.
  await p.evaluate(async () => {
    await fetch('/check.wasm')
    const cache = await caches.open('weirdware-before')
    await cache.put('/assets/before.js', new Response('before'))
  })
  assert.equal(await p.locator('.toast').count(), 0)

  // The server moves on. What the old worker cannot check makes it update.
  worker = latest
  const yosys = () =>
    p.evaluate(() =>
      fetch('/yosys/bundle.js').then(
        (r) => r.ok,
        () => false,
      ),
    )
  assert.equal(await yosys(), false)
  const toast = p.locator('.toast', { hasText: 'Weirdo was updated.' })
  await toast.waitFor()
  assert.equal(await yosys(), true)
  assert.equal(await p.evaluate(async () => (await fetch('/assets/before.js')).text()), 'before')
  requests.length = 0
  assert.ok(await p.evaluate(async () => (await fetch('/check.wasm')).ok))
  assert.deepEqual(requests, [])
  await toast.getByRole('button', { name: 'Reload' }).click()
  await p.waitForLoadState()
  await p.waitForFunction(() => navigator.serviceWorker.controller)
  assert.equal(await p.locator('.toast').count(), 0)
  assert.equal((await versions()).length, 2)
})

test('nested sources, split editor, batch replace and pinout work offline', async (t) => {
  const p = await start(t)
  await p.getByTitle('New source file').click()
  await p.getByLabel('Filename').fill('utils/clock.cpp')
  await p.getByLabel('Filename').press('Enter')
  await source(p, 'int clockExample() {return 51;}\n')
  assert.match(await build(p), /Verified /)
  await p.getByTitle('Toggle split editor').click()
  assert.equal(await p.locator('.monaco-editor [role=textbox]').count(), 2)
  await p.keyboard.press('ControlOrMeta+Shift+f')
  await p.getByLabel('Search project').fill('clockExample')
  await button(p, 'Replace').click()
  await p.getByLabel('Replace with').fill('timerExample')
  await button(p, 'Replace all').click()
  await p.locator('.search-pane').getByText('0 matches in 0 files').waitFor()
  await p.keyboard.press('F1')
  await p.getByRole('combobox').fill('>File: Local History')
  await p.getByRole('combobox').press('Enter')
  await p.locator('aside summary').first().click()
  await button(p, 'Restore draft').first().click()
  await button(p, 'Pinout').click()
  await button(p, 'PC14').click()
  await p.getByText(/PC14 · .* text matches/).waitFor()
  await p.reload()
  await p.waitForSelector('.view-lines')
  await p.keyboard.press('ControlOrMeta+Shift+o')
  await p.getByRole('option', { name: /clockExample/ }).waitFor()
})

test('source control persists staged bytes separately from later edits and only pushes on request', async (t) => {
  const p = await start(t)
  await p.addInitScript(() => {
    const request = window.fetch
    window.writes = []
    window.creations = 0
    const grants = ['install', 'approve', 'ready']
    let checkoutFailed = false
    window.fetch = async (input, init) => {
      if (typeof input !== 'string' || !input.startsWith('/api/v1/')) return request(input, init)
      if (input === '/api/v1/me') return Response.json({ login: 'ada' })
      if (input === '/api/v1/github/creation') {
        const status = grants.shift() ?? 'ready'
        return Response.json({
          login: 'ada',
          status,
          installationId: status === 'install' ? undefined : 42,
        })
      }
      if (input === '/api/v1/github/repos' && init.method === 'POST') {
        window.creations++
        return Response.json({ repo: 'ada/blink', branch: 'main' })
      }
      if (input === '/api/v1/github/checkout') {
        if (!checkoutFailed) {
          checkoutFailed = true
          return Response.json({ error: 'Connection interrupted' }, { status: 502 })
        }
        return Response.json({ head: 'a'.repeat(40), files: {} })
      }
      if (input === '/api/v1/github/commits') {
        window.writes.push(JSON.parse(init.body))
        return Response.json({ head: 'b'.repeat(40) })
      }
      throw Error('Unexpected GitHub operation')
    }
  })
  await p.reload()
  await p.waitForSelector('.view-lines')
  await button(p, 'Source Control').click()
  await p.getByText('Create private repository', { exact: true }).first().click()
  await p.getByPlaceholder('Repository name').fill('blink')
  const accessLink = (name) => p.getByRole('link', { name }).getAttribute('href')
  assert.equal(
    await accessLink('Install on @ada'),
    'https://github.com/apps/weirdware-ide/installations/new',
  )
  await button(p, 'Check access again').click()
  assert.equal(
    await accessLink('Review installation'),
    'https://github.com/settings/installations/42',
  )
  assert.equal(await p.evaluate(() => window.creations), 0)
  await button(p, 'Check access again').click()
  await button(p, 'Create private repository').click()
  await p.getByText(/GitHub created ada\/blink/).waitFor()
  await button(p, 'Retry connection').click()
  await button(p, 'Stage src/main.cpp').click()
  assert.equal(await p.evaluate(() => window.creations), 1)
  await source(p, 'void setup(){} void loop(){}')
  await p.reload()
  await button(p, 'Source Control').click()
  await button(p, 'Unstage src/main.cpp').waitFor()
  await button(p, 'Stage src/main.cpp').waitFor()
  assert.deepEqual(await p.evaluate(() => window.writes), [])
  await p.getByPlaceholder('Commit message').fill('Stage original sketch')
  await button(p, 'Commit & push staged').click()
  await p.getByText(/ada\/blink · main · bbbbbbb/).waitFor()
  const writes = await p.evaluate(() => window.writes)
  assert.equal(writes.length, 1)
  assert.equal(writes[0].head, 'a'.repeat(40))
  assert.deepEqual(Object.keys(writes[0].files), ['src/main.cpp'])
  assert.match(writes[0].files['src/main.cpp'], /D1 blinking/)
  await button(p, 'Stage src/main.cpp').waitFor()
})

test('Arduino tabs generate simple prototypes and report the original filename', async (t) => {
  const p = await start(t)
  await source(p, '// Arduino sketch lives in main.ino')
  await p.getByTitle('New source file').click()
  await p.getByLabel('Filename').fill('main.ino')
  await p.getByLabel('Filename').press('Enter')
  await source(p, 'void setup(){later();}\nvoid loop(){}\nvoid later(){delay(1);}')
  assert.match(await build(p), /Verified /)
  await source(p, 'void setup(){unknown_function();}\nvoid loop(){}')
  assert.match(await build(p), /src\/main.ino:1:/)
})

async function command(p, label) {
  await p.keyboard.press('F1')
  await p.getByPlaceholder('Find a file by name').fill('>' + label)
  await p.keyboard.press('Enter')
}
async function circuit(p, runtime) {
  await p.locator('.name').click()
  await button(p, 'New Diretta project').click()
  if (runtime) await p.getByRole('radio', { name: runtime }).check()
  await button(p, 'Create').click()
  await p.getByText('Ready to build for Diretta').waitFor()
}
async function buildCircuit(p) {
  await button(p, 'Build').click()
  await p
    .locator('.output')
    .getByText(/✓ Verified |Build stopped/)
    .first()
    .waitFor({ timeout: 180000 })
  return p.locator('.output').innerText()
}

test('a VCD file from another program opens on any board', async (t) => {
  const p = await start(t)
  const signals = p.getByRole('listbox', { name: 'Signals' })
  // One frame of 8N1 at 1 MBd, "K".
  const levels = [1, 0, 1, 1, 0, 1, 0, 0, 1, 0, 1, 1]
  const lines = levels.map((level, i) => `#${i}\n${level}!`)
  const vcd =
    '$timescale 1us $end $scope module logic $end $var wire 1 ! D0 $end $upscope $end ' +
    `$enddefinitions $end\n${lines.join('\n')}\n#14\n`
  const [chooser] = await Promise.all([
    p.waitForEvent('filechooser'),
    command(p, 'File: Open Waves (VCD)'),
  ])
  const file = (name, text) => ({ name, mimeType: 'text/plain', buffer: Buffer.from(text) })
  await chooser.setFiles(file('uart.vcd', vcd))
  await signals.getByTitle('logic.D0', { exact: true }).click()
  await button(p, 'uart.vcd').waitFor()
  await p.getByRole('group', { name: 'Moment' }).getByText('D0', { exact: true }).waitFor()
  assert.equal(await button(p, 'Why?').count(), 0)
  await button(p, 'Decode').click()
  await signals.getByText('UART').waitFor()
  if (process.env.SHOT) await p.waitForTimeout(300)
  if (process.env.SHOT) await p.screenshot({ path: process.env.SHOT })

  // Drop another one on the editor.
  const drop = (name, text) =>
    p.evaluate(
      ([name, text]) => {
        const dataTransfer = new DataTransfer()
        dataTransfer.items.add(new File([text], name))
        const target = document.querySelector('.waves') ?? document.querySelector('main')
        for (const type of ['dragover', 'drop'])
          target.dispatchEvent(
            new DragEvent(type, { dataTransfer, bubbles: true, cancelable: true }),
          )
      },
      [name, text],
    )
  await drop('bus.vcd', vcd.replace('D0', 'SCK'))
  await signals.getByTitle('logic.SCK', { exact: true }).waitFor()
  assert.equal(await signals.getByTitle('logic.D0', { exact: true }).count(), 0)
  const [saved] = await Promise.all([
    p.waitForEvent('download'),
    p.getByTitle('Download the waves as VCD').click(),
  ])
  assert.equal(saved.suggestedFilename(), 'bus.vcd')
  await drop('notes.txt', 'hello')
  await p.getByText('Choose a .vcd file to see its waves.').waitFor()
  await drop('empty.vcd', 'hello')
  await p.getByText('empty.vcd has no signals.').waitFor()
  await signals.getByTitle('logic.SCK', { exact: true }).waitFor()
  await p.getByTitle('Close waves').click()
  assert.equal(await p.locator('.waves').count(), 0)
})

test('a Verilog circuit builds in the browser, online first and then offline', async (t) => {
  const p = await start(t)
  await circuit(p)
  assert.match(await build(p), /Paired FPGA circuit/)
  await command(p, 'FPGA: New Verilog Circuit')
  assert.equal(await p.getByLabel('Filename').inputValue(), 'blinker.v')
  await p.getByLabel('Filename').press('Enter')
  await p.locator('.tree').getByText('blinker.v', { exact: true }).waitFor()
  assert.ok(await button(p, 'Flash…').isDisabled())
  await p.context().setOffline(false)
  const first = await buildCircuit(p)
  assert.match(first, /Synthesizing Verilog with Yosys/)
  assert.match(first, /Built the circuit · SHA-256 [0-9a-f]{12}/)
  assert.match(first, /✓ Verified /)
  assert.ok(await button(p, 'Flash…').isEnabled())
  await p.context().setOffline(true)
  assert.match(await buildCircuit(p), /Reused the circuit image/)

  await source(
    p,
    'module blinker (\n  input wire clk,\n  output wire out\n);\n  assign out = ;\nendmodule\n',
    { paste: true },
  )
  assert.match(await buildCircuit(p), /fabric\/blinker\.v:5: error: syntax error/)
  await p.getByRole('button', { name: /^Problems/ }).click()
  await p
    .locator('.problems')
    .getByText(/syntax error/)
    .waitFor()

  await source(
    p,
    'module blinker (\n  input wire clk,\n  output wire out\n);\n  assign out = clk;\nendmodule\n',
    { paste: true },
  )
  assert.match(await buildCircuit(p), /error: a clock can't drive the pin blinker_out/)

  await source(
    p,
    'module blinker (\n  input wire clk,\n  output wire out\n);\n  assign out = 1;\nendmodule\n',
    { paste: true },
  )
  const next = await buildCircuit(p)
  assert.match(next, /✓ Verified /)
  assert.notEqual(
    next.match(/circuit · SHA-256 (\w+)/)[1],
    first.match(/circuit · SHA-256 (\w+)/)[1],
  )
})

test('a signal that crosses clocks is found, and its fix adds the block', async (t) => {
  const p = await start(t)
  await circuit(p)
  await p.context().setOffline(false)
  await command(p, 'FPGA: New Verilog Circuit')
  await p.getByLabel('Filename').fill('presses.v')
  await p.getByLabel('Filename').press('Enter')
  const tree = p.locator('.tree')
  await tree.getByText('presses.v', { exact: true }).waitFor()
  await source(
    p,
    `module presses (
  input wire clk,
  input wire button,
  output wire out
);
  reg [3:0] count = 0;
  always @(posedge clk)
    if (button) count <= count + 1;
  assign out = count[3];
endmodule
`,
    { paste: true },
  )
  await tree.getByText('weird.toml', { exact: true }).click()
  await p.locator('.monaco-editor [role=textbox]').first().focus()
  await p.keyboard.press('ControlOrMeta+a')
  await p.keyboard.press('ArrowRight')
  await p.keyboard.insertText("\ninputs = { button = 'IO1' }\n")
  await tree.getByText('presses.v', { exact: true }).click()
  await button(p, 'Circuit').click()
  const check = p.getByRole('region', { name: 'Check these signals' })
  await check.getByRole('button', { name: /button.*presses\.v:8/ }).click()
  await p.getByRole('button', { name: /^Problems/ }).click()
  const problem = p.locator('.problems').getByText(/`button` comes from a pin/)
  await problem.click()
  await p.keyboard.press('ControlOrMeta+.')
  await p.getByText('Add a sync block').click()
  await tree.getByText('sync.sv', { exact: true }).waitFor()
  await problem.waitFor({ state: 'detached' })
  await p.locator('.view-line').filter({ hasText: 'sync_button' }).waitFor()
  const code = (await p.locator('.view-lines').innerText()).replaceAll('\u00a0', ' ')
  assert.match(code, /sync sync_button \(\.clk\(clk\), \.in\(button\)/)

  await command(p, 'FPGA: Add Block fifo')
  await p.locator('.tabs').getByRole('button', { name: 'fifo.sv', exact: true }).waitFor()
  await terminal(p)
  await enter(p, 'weirdo block tick')
  assert.match(await terminalOutput(p, 'Wrote fabric/tick.sv'), /tick/)
  await tree.getByText('tick.sv', { exact: true }).waitFor()
  await enter(p, 'weirdo block tick')
  await terminalOutput(p, 'fabric/tick.sv already exists')
})

test('Verilog problems, the outline and definitions follow what is typed', async (t) => {
  const p = await start(t)
  await circuit(p)
  await command(p, 'FPGA: New Verilog Circuit')
  await p.getByLabel('Filename').fill('part.v')
  await p.getByLabel('Filename').press('Enter')
  const problems = p.getByRole('button', { name: /^Problems/ })
  await p.locator('.tree').getByText('part.v', { exact: true }).waitFor()
  await source(
    p,
    'module part (\n  input wire clk,\n  output wire out\n);\n  assign out = clk\nendmodule\n',
    { paste: true },
  )
  await problems.click()
  const list = p.locator('.problems')
  await list.getByText(/syntax error/).waitFor()
  await p.keyboard.press(process.platform === 'darwin' ? 'Meta+ArrowUp' : 'Control+Home')
  await source(
    p,
    'module part (\n  input wire clk,\n  output logic out\n);\n  always_ff @(posedge clk) out <= !out;\nendmodule\n',
    { paste: true },
  )
  await list
    .getByText(/SystemVerilog needs a \.sv file/)
    .first()
    .waitFor()
  await source(
    p,
    'module part (\n  input wire clk,\n  output wire out\n);\n  assign out = 1;\nendmodule\n',
    { paste: true },
  )
  await list.waitFor({ state: 'detached' })

  await command(p, 'FPGA: New Verilog Circuit')
  await p.getByLabel('Filename').fill('blinker.sv')
  await p.getByLabel('Filename').press('Enter')
  await p.locator('.tree').getByText('blinker.sv', { exact: true }).waitFor()
  await source(
    p,
    'module blinker (\n  input logic clk,\n  output logic out\n);\n  logic [23:0] count = 0;\n  always_ff @(posedge clk) count <= count + 1;\n  assign out = count[23];\nendmodule\n',
    { paste: true },
  )
  const outline = p.getByRole('region', { name: 'Outline' })
  await outline.getByTitle('logic [23:0] count = 0').click()
  await p.locator('footer').getByText('Ln 5, Col 21').waitFor()
  // From a use of the name to its declaration.
  await p.keyboard.press('ArrowDown')
  await p.keyboard.press('End')
  for (let i = 0; i < 6; i++) await p.keyboard.press('ArrowLeft')
  assert.match(await p.locator('footer').innerText(), /Ln 6, Col 41/)
  await p.keyboard.press('F12')
  await p.locator('footer').getByText('Ln 5, Col 16').waitFor()
  assert.equal(await list.count(), 0)
  await p.context().setOffline(false)
  assert.match(await buildCircuit(p), /✓ Verified /)
})

test('the circuit tab shows what a design uses and its schematic', async (t) => {
  const p = await start(t)
  await circuit(p)
  await command(p, 'FPGA: New Verilog Circuit')
  await p.getByLabel('Filename').fill('part.v')
  await p.getByLabel('Filename').press('Enter')
  await p.locator('.tree').getByText('part.v', { exact: true }).waitFor()
  await source(
    p,
    `module half (input wire clk, input wire [7:0] in, output reg [7:0] out = 0);
  always @(posedge clk) out <= in * in * in + 5;
endmodule
module part (
  input wire clk,
  output wire out
);
  reg [7:0] count = 0;
  wire [7:0] slow;
  always @(posedge clk)
    if (count == 199) count <= 0;
    else count <= count + 1;
  half half (.clk(clk), .in(count), .out(slow));
  assign out = slow[6] ^ count[0];
endmodule
`,
    { paste: true },
  )
  const facts = (name) => p.getByRole('region', { name })
  const drawn = p.getByLabel(/^Schematic of /)
  await p.context().setOffline(false)
  await button(p, 'Circuit').click()
  await facts('Space').getByText('LUTs').waitFor({ timeout: 120000 })
  const registers = async () =>
    +(await facts('Space').innerText()).match(/Registers\s+(\d+) of 2,112/)[1]
  const before = await registers()
  assert.match(await facts('Speed').innerText(), /Select Build to measure it/)
  await p.getByLabel('Schematic of part').getByText('count[0]').first().waitFor()
  assert.ok(await drawn.getByRole('button', { name: 'Exclusive or' }).isVisible())

  // Into a module, to its line, and back out to the generated top.
  await drawn.getByRole('button', { name: 'Module half half' }).click()
  await button(p, 'Open module').click()
  await p
    .getByLabel('Schematic of half')
    .getByRole('button', { name: 'Register, 8 bits out' })
    .dblclick()
  await p.locator('footer').getByText('Ln 2, Col 3').waitFor()
  await p.locator('.tabs').getByRole('button', { name: 'Circuit', exact: true }).click()
  await p.getByLabel('Modules').getByRole('button', { name: 'top' }).click()
  await p
    .getByLabel('Schematic of top')
    .getByRole('button', { name: /^Module part/ })
    .waitFor()
  await facts('Pins')
    .getByRole('button', { name: /part\.out/ })
    .click()
  await p
    .locator('footer')
    .getByText(/^Ln 6, /)
    .waitFor()

  assert.match(await buildCircuit(p), /✓ Verified /)
  await p.locator('.tabs').getByRole('button', { name: 'Circuit', exact: true }).click()
  await facts('Speed')
    .getByText(/Slowest path/)
    .waitFor({ timeout: 60000 })
  assert.match(await facts('Speed').innerText(), /up to [\d.]+ MHz/)
  await facts('Speed').getByRole('button').first().click()
  await p
    .locator('footer')
    .getByText(/^Ln 8, /)
    .waitFor()

  // Where it sits on the chip, and the time each line has.
  const code = p.locator('.monaco-editor')
  assert.equal(await code.locator('.spare-mark').count(), 0)
  await p.locator('.tabs').getByRole('button', { name: 'Circuit', exact: true }).click()
  assert.match(await facts('Time to spare').innerText(), /part\.\S+\s+[\d.]+ ns/)
  await p.getByRole('tab', { name: 'Chip' }).click()
  const chip = p.getByLabel(/^The circuit on the FPGA, \d+ used places/)
  await chip.press('ArrowRight')
  const status = p.locator('.schematic-part')
  assert.match(await status.innerText(), /^\w+\.\S+?(Register|Logic|Pin)/)
  await chip.press('Escape')
  assert.match(await status.innerText(), /Select a place/)
  await button(p, 'Time').click()
  await p.getByText('Slowest path', { exact: true }).waitFor()
  await button(p, 'In the code').click()
  await facts('Time to spare').getByRole('button').first().click()
  await code
    .getByText(/^[\d.]+\sns\sto\sspare$/)
    .first()
    .waitFor()

  await source(
    p,
    'module part (\n  input wire clk,\n  output wire out\n);\n  assign out = 1;\nendmodule\n',
    { paste: true },
  )
  await p.locator('.tabs').getByRole('button', { name: 'Circuit', exact: true }).click()
  await p.getByText(/^Select Build to see where/).waitFor()
  await p.getByRole('tab', { name: 'Schematic' }).click()
  await p.waitForFunction(() => document.querySelectorAll('.schematic .part').length === 2)
  assert.match(await drawn.textContent(), /Output out.*Constant 1/)
  // The drawing comes first, the measured space after it.
  while ((await registers()) >= before - 8) await p.waitForTimeout(200)

  await terminal(p)
  await enter(p, 'weirdo circuit')
  assert.match(await terminalOutput(p, 'Speed'), /IO\d+\s+output\s+part\.out\s+fabric\/part\.v:3/)
})

test('the code, the waves and the schematic show the same moment, live', async (t) => {
  const p = await start(t)
  await circuit(p)
  await command(p, 'FPGA: New Verilog Circuit')
  await p.getByLabel('Filename').fill('chaser.v')
  await p.getByLabel('Filename').press('Enter')
  await p.locator('.tree').getByText('chaser.v', { exact: true }).waitFor()
  const design = (
    limit,
  ) => `module timer (input wire clk, output reg [3:0] count = 0, output wire done);
  assign done = count == ${limit};
  always @(posedge clk)
    if (done) count <= 0;
    else count <= count + 1;
endmodule
module chaser (input wire clk, output wire out);
  reg [3:0] leds = 1;
  wire tick;
  timer timer (.clk(clk), .count(), .done(tick));
  always @(posedge clk)
    if (tick) leds <= {leds[2:0], leds[3]};
  assign out = leds[3];
endmodule
`
  await source(p, design(4), { paste: true })
  await p.context().setOffline(false)
  await button(p, 'Simulate').click()
  const bar = p.getByRole('group', { name: 'Moment' })
  await bar.getByText(/^Passed in \d+ ms$/).waitFor()
  await p.getByRole('option').filter({ hasText: 'leds' }).click()
  const next = bar.getByTitle('One clock forward (F10)')
  const time = () => bar.locator('.moment-time').innerText()
  const start_ = await time()
  for (let i = 0; i < 5; i++) await next.click()
  assert.notEqual(await time(), start_)

  // The same moment in the code, where a click selects a signal.
  await p.locator('.tree').getByText('chaser.v', { exact: true }).click()
  const line = (text) => p.locator('.view-line').filter({ hasText: text })
  const values = async (text) =>
    (await line(text).locator('.line-value').allInnerTexts()).map((v) => v.trim())
  await p.waitForFunction(() => document.querySelectorAll('.line-value').length > 5)
  assert.deepEqual(await values('if (tick) leds'), ['0', '2'])
  assert.equal(await line('if (tick) leds').locator('.line-value.changed').count(), 2)

  // Why, and what caused that.
  await bar.getByRole('button', { name: 'Why?' }).click()
  await bar.getByRole('button', { name: /^tick\s*1/ }).waitFor({ timeout: 120000 })
  assert.match(
    await bar.innerText(),
    /leds\s+2\s+since 225 ns\s+because\s+tick\s+1\s+leds\s+1\s+chaser\.v:12/,
  )
  await bar.getByRole('button', { name: /^tick\s*1/ }).click()
  await bar.getByRole('button', { name: /^timer\.done\s*1/ }).click()
  await bar.getByRole('button', { name: /^count\s*4/ }).waitFor()
  for (let i = 0; i < 2; i++) await bar.getByTitle('Back to the signal before').click()
  await bar.getByRole('button', { name: /^leds\s*1/ }).waitFor()

  // The schematic runs too.
  await p.locator('.circuit-link').click()
  const drawing = p.getByLabel('Schematic of chaser')
  await drawing.locator('.register .value').getByText('2', { exact: true }).waitFor()
  assert.ok((await drawing.locator('.wire.why').count()) > 0)
  await p.keyboard.press('F9')
  await drawing.locator('.register .value').getByText('1', { exact: true }).waitFor()
  assert.equal(await drawing.locator('.wire.high.unknown').count(), 0)
  assert.ok((await drawing.locator('.pulse').count()) > 0)

  // An edit runs the testbench and draws the circuit again.
  await p.locator('.tree').getByText('chaser.v', { exact: true }).click()
  await source(p, design(4).replace('leds[3];', 'leds[3'), { paste: true })
  await bar.getByText('Check the code').waitFor()
  await p.waitForFunction(() => document.querySelectorAll('.line-value').length > 5)
  await source(p, design(1).replace('assign out = leds[3]', 'assign out = leds[3] ^ tick'), {
    paste: true,
  })
  await bar.getByText(/^Passed in \d+ ms$/).waitFor()
  await p.locator('.circuit-link').click()
  await drawing.getByRole('button', { name: 'Exclusive or' }).waitFor()

  await bar.getByLabel('Speed').selectOption('1000')
  await bar.getByLabel('Time', { exact: true }).press('Home')
  await bar.getByTitle('Play the circuit').click()
  await bar.getByTitle('Pause').waitFor({ state: 'detached' })
  assert.ok(await next.isDisabled())
  await bar.getByRole('button', { name: 'Live' }).click()
  assert.equal(await bar.locator('.moment-result').count(), 0)
})

test('assertions are proved, and a failure opens its waves', async (t) => {
  const p = await start(t)
  await circuit(p)
  await command(p, 'FPGA: New Verilog Circuit')
  await p.getByLabel('Filename').fill('level.sv')
  await p.getByLabel('Filename').press('Enter')
  await p.locator('.tree').getByText('level.sv', { exact: true }).waitFor()
  const design = (guard) => `module level (input logic clk, up, output logic [2:0] n);
  initial n = 0;
  always_ff @(posedge clk) if (up${guard}) n <= n + 1;
  always_comb assert (n < 6);
  always_comb cover (n == 2);
endmodule
`
  assert.equal(await button(p, 'Prove').count(), 0)
  await source(p, design(''), { paste: true })
  await p.context().setOffline(false)
  await button(p, 'Prove').click()
  const output = p.locator('.output')
  await output.getByText(/^Proof failed · [\d.]+ s$/).waitFor({ timeout: 120000 })
  await output
    .getByRole('button', {
      name: 'fabric/level.sv:4: error: this assertion fails at clock 6 in level',
    })
    .waitFor()
  await output.getByText('✓ fabric/level.sv:5: reached at clock 2 in level').waitFor()

  // The waves open where it breaks, with the signal that breaks it.
  const bar = p.getByRole('group', { name: 'Moment' })
  await p.locator('.tabs').getByRole('button', { name: 'level:4', exact: true }).waitFor()
  assert.equal(await bar.locator('.moment-time').innerText(), '60 ns')
  assert.match(
    await bar.innerText(),
    /n\s+6\s+since 60 ns\s+because\s+up\s+1\s+n\s+5\s+level\.sv:3/,
  )
  assert.equal(await bar.getByRole('button', { name: 'Live' }).count(), 0)

  // The code shows every result, and each opens its own waves.
  await p.locator('.tree').getByText('level.sv', { exact: true }).click()
  const marks = p.locator('.proof-mark')
  await marks.nth(1).waitFor()
  assert.deepEqual(await marks.allInnerTexts(), [
    '✕\u00a0fails\u00a0at\u00a0clock\u00a06',
    '✓\u00a0reached\u00a0at\u00a0clock\u00a02',
  ])
  await marks.nth(1).click()
  await p.locator('.tabs').getByRole('button', { name: 'level:5', exact: true }).waitFor()
  assert.equal(await bar.locator('.moment-time').innerText(), '20 ns')
  await output.getByRole('button', { name: 'Waves' }).first().click()
  await p.locator('.tabs').getByRole('button', { name: 'level:4', exact: true }).waitFor()

  // A change takes the results away until the next proof, which closes the failure.
  await p.locator('.tree').getByText('level.sv', { exact: true }).click()
  await source(p, design(' && n < 5'), { paste: true })
  await marks.first().waitFor({ state: 'detached' })
  await p.locator('.tabs').getByRole('button', { name: 'level:4', exact: true }).click()
  await button(p, 'Prove').click()
  await output.getByText(/^✓ Proved · [\d.]+ s$/).waitFor({ timeout: 120000 })
  await p.locator('.tabs').getByRole('button', { name: 'level:4' }).waitFor({ state: 'detached' })
  assert.equal((await marks.first().innerText()).replaceAll('\u00a0', ' '), '✓ proved')

  await terminal(p)
  await enter(p, 'weirdo prove level --clocks 1')
  assert.match(
    await terminalOutput(p, 'Proof failed'),
    /level\.sv:5: error: not reached within 1 clock in level/,
  )
})

test('Verilog is formatted by the shortcut, the palette and the terminal', async (t) => {
  const p = await start(t)
  await circuit(p)
  await command(p, 'FPGA: New Verilog Circuit')
  await p.getByLabel('Filename').fill('part.sv')
  await p.getByLabel('Filename').press('Enter')
  await p.locator('.tree').getByText('part.sv', { exact: true }).waitFor()
  const show = async () => {
    await terminal(p)
    await enter(p, 'clear')
    await enter(p, 'cat fabric/part.sv')
  }
  const messy = `module part(input wire clk,output reg out);
always@(posedge clk)begin
out<=~out;//toggle
end
endmodule
`
  const lines = [
    'module part(input wire clk, output reg out);',
    '  always @(posedge clk) begin',
    '    out <= ~out; //toggle',
    '  end',
  ]
  await source(p, messy, { paste: true })
  await p.keyboard.press('Shift+Alt+f')
  const editor = p.locator('.view-lines').first()
  await editor.getByText(lines[1].trim()).waitFor()
  await show()
  const text = await terminalOutput(p, 'endmodule')
  for (const line of lines) assert.ok(text.includes(line), text)
  await enter(p, 'weirdo fmt --check')
  await terminalOutput(p, 'All Verilog is formatted already.')

  // Once more from the palette. What is missing is named, and nothing changes.
  await p.locator('.tree').getByText('part.sv', { exact: true }).click()
  await source(p, messy.replace('\nend\n', '\n'), { paste: true })
  await command(p, 'FPGA: Format Verilog')
  await p.getByText("Can't format this file: line 2: this has no `end`").waitFor()
  await editor.getByText('always@(posedge clk)begin').waitFor()
  await button(p, 'Terminal').click()
  await enter(p, 'weirdo fmt')
  await terminalOutput(p, 'fabric/part.sv: line 2: this has no `end`')
})

/** A port whose board runs the project's circuit and prints a line with each answer. */
async function mockRecorder(p, board) {
  await p.exposeFunction('boardAnswer', (packet) => board.answer(packet))
  await p.evaluate(() => {
    const port = Object.assign(new EventTarget(), {
      async open() {
        port.readable = new ReadableStream({
          start(output) {
            port.writable = new WritableStream({
              async write(bytes) {
                const answer = await window.boardAnswer(new TextDecoder().decode(bytes))
                if (answer) output.enqueue(new TextEncoder().encode('running\n' + answer))
              },
            })
          },
        })
      },
      async setSignals() {},
      async close() {},
    })
    Object.defineProperty(navigator, 'serial', {
      value: { getPorts: async () => [], requestPort: async () => port },
    })
  })
}

test('pins recorded on Logica open as waves', async (t) => {
  const p = await start(t)
  const size = async () => {
    assert.match(await build(p), /Verified /)
    return (await artifact(p, 'Binary')).length
  }
  const without = await size()
  await button(p, 'Capture').click()
  const panel = p.locator('.pin-capture')
  await panel.getByRole('button', { name: 'Add the recorder' }).click()
  const pin = (name) => panel.getByRole('checkbox', { name, exact: true })
  await pin('PB12').check()
  const added = (await size()) - without
  assert.ok(added > 1000 && added < 5000, added + ' bytes')
  await terminal(p)
  await enter(p, 'cat weird.toml')
  await terminalOutput(p, 'capture = true')

  // PB12 goes high 60,000 clocks after the start, and PA0 blinks.
  const board = pinRecorder({
    levels: (half, clock) => (half === 2 ? (clock >= 60_000) << 12 : (clock / 4800) & 1),
  })
  await mockRecorder(p, board)
  await pin('PA0').check()
  await pin('PC0').check()
  assert.ok(await pin('PC19').isDisabled())
  await pin('PC0').uncheck()
  await panel.getByLabel('Record for').selectOption({ label: '1 ms' })
  await panel.getByText('1 µs per sample').waitFor()
  await panel.getByLabel('Start').selectOption({ label: 'PB12 goes to 1' })
  if (process.env.SHOT) await p.screenshot({ path: process.env.SHOT.replace('.png', '-panel.png') })
  const capture = panel.getByRole('button', { name: 'Capture', exact: true })
  await capture.click()
  const value = (path) => wave(p, path).locator('code').innerText()
  await wave(p, 'pins.PB12_status_led').waitFor()
  assert.equal(await value('pins.PB12_status_led'), '1')
  await p.locator('.tabs').getByRole('button', { name: 'Captured waves' }).waitFor()
  if (process.env.SHOT) await p.screenshot({ path: process.env.SHOT })
  await button(p, 'Serial').click()
  assert.match(await p.locator('.device-panel pre').innerText(), /^(running\n?)+$/)

  // Stop one whose trigger never comes, and say why another cannot start.
  board.levels = () => 0
  await capture.click()
  await panel.getByText('Waiting for the pin').waitFor()
  await panel.getByRole('button', { name: 'Stop' }).click()
  await capture.waitFor()
  assert.equal(await value('pins.PB12_status_led'), '0')
  board.busy = true
  await capture.click()
  await panel.getByText(/uses timer 2/).waitFor()
  await panel.getByRole('button', { name: 'Remove the recorder from the program' }).click()
  await panel.getByRole('button', { name: 'Add the recorder' }).waitFor()
  assert.equal(await size(), without)
})

test('signals captured on the board open as waves', async (t) => {
  const p = await start(t)
  // The number that tells the project's recorder from others.
  await p.addInitScript(() => {
    const parse = JSON.parse
    JSON.parse = (...args) => {
      const value = parse(...args)
      if (value?.capture) window.recorderKey = value.capture.key
      return value
    }
  })
  await p.reload()
  await circuit(p)
  await command(p, 'FPGA: New Verilog Circuit')
  await p.getByLabel('Filename').fill('part.v')
  await p.getByLabel('Filename').press('Enter')
  await p.locator('.tree').getByText('part.v', { exact: true }).waitFor()
  await p.context().setOffline(false)
  await button(p, 'Circuit').click()
  const capture = p.getByRole('region', { name: 'Capture' })
  await capture.waitFor({ timeout: 120000 })
  const add = (label) => capture.getByLabel('Add a signal').selectOption({ label })
  await add('count[23:0]')
  assert.equal(await capture.getByLabel('Bits of part.count[17:0]').inputValue(), '[17:0]')
  // Both don't fit in a capture, so there is a choice.
  await add('out')
  const chosen = (name) => capture.getByRole('checkbox', { name, exact: true })
  assert.ok(await chosen('part.count').isChecked())
  assert.ok(await chosen('part.out').isDisabled())
  await capture.getByLabel('Bits of part.count[17:0]').fill('[7:0]')
  await capture.getByLabel('Bits of part.count[17:0]').press('Enter')
  await capture.getByLabel('Bits of part.count[7:0]').waitFor()
  await chosen('part.out').waitFor({ state: 'detached' })
  await capture.getByText('512 samples, 25.6 µs').waitFor()
  await terminal(p)
  await enter(p, 'cat weird.toml')
  await terminalOutput(p, 'signals = ["part.count[7:0]", "part.out"]')

  const board = recorder({
    key: 1,
    probes: (clock) => (clock & 255) | ((clock % 2000 >= 1500) << 8),
  })
  await mockRecorder(p, board)
  await capture.getByLabel('Start').selectOption({ label: 'when out' })
  await button(p, 'Capture').click()
  await capture.getByText(/The board runs another circuit/).waitFor()
  board.key = await p.evaluate(() => window.recorderKey)
  await button(p, 'Capture').click()
  const value = (path) => wave(p, path).locator('code').innerText()
  await wave(p, 'part.out').waitFor()
  // It opens at the trigger.
  assert.equal(await value('part.out'), '1')
  assert.equal(await value('part.count'), 'dc')
  assert.match(await p.locator('.waves-tools').innerText(), /12\.8 µs/)
  assert.ok(await p.getByRole('button', { name: 'Captured waves' }).isVisible())
  await button(p, 'Serial').click()
  assert.match(await p.locator('.device-panel pre').innerText(), /^(running\n?)+$/)

  // No start of the counter explains when `out` changed.
  await p.locator('.tabs').getByRole('button', { name: 'Captured waves' }).click()
  await button(p, 'Compare').click()
  const compared = p.getByRole('status', { name: 'Comparison' })
  const differs = 'Differs after 256 clocks: part.out is 1 on the board and 0 in the simulation'
  await compared.getByRole('button', { name: differs }).waitFor({ timeout: 120000 })
  assert.match(await p.locator('.waves-tools').innerText(), /12\.8 µs/)
  assert.equal(await value('board.out'), '1')
  assert.equal(await value('part.out'), '0')
  assert.match(await value('part.count'), /dc$/)
  // One that keeps counting does.
  await p.locator('.tabs').getByRole('button', { name: 'Circuit', exact: true }).click()
  await capture.getByLabel('Start').selectOption({ label: 'right away' })
  const { probes } = board
  board.probes = (clock) => (clock + 40) & 255
  await button(p, 'Capture').click()
  await button(p, 'Compare').click()
  await compared.getByText('Same as the simulation for all 512 clocks').waitFor({ timeout: 120000 })
  board.probes = probes

  // Record another signal without a new build.
  await p.locator('.tabs').getByRole('button', { name: 'Circuit', exact: true }).click()
  await capture.getByLabel('Bits of part.count[7:0]').fill('[17:0]')
  await capture.getByLabel('Bits of part.count[7:0]').press('Enter')
  await chosen('part.count').uncheck()
  await chosen('part.out').check()
  await capture.getByText('512 samples, 25.6 µs').waitFor()
  board.key = await p.evaluate(() => window.recorderKey)
  let taken
  board.probes = (_, signals) => +((taken = signals) === 2)
  await button(p, 'Capture').click()
  await wave(p, 'part.count').waitFor({ state: 'detached' })
  assert.equal(await value('part.out'), '1')
  assert.equal(taken, 2)
  board.probes = probes
  await p.locator('.tabs').getByRole('button', { name: 'Circuit', exact: true }).click()
  await capture.getByLabel('Bits of part.count[17:0]').fill('[7:0]')
  await capture.getByLabel('Bits of part.count[17:0]').press('Enter')
  await capture.getByText('512 samples, 25.6 µs').waitFor()
  board.key = await p.evaluate(() => window.recorderKey)

  // Stop a capture whose trigger never comes.
  await p.locator('.tabs').getByRole('button', { name: 'Circuit', exact: true }).click()
  await capture.getByLabel('Start').selectOption({ label: 'when count[7:0]' })
  await capture.getByLabel('Value').fill('0x100')
  await capture.getByText('Use a number from 0 to 255.').waitFor()
  assert.ok(await button(p, 'Capture').isDisabled())
  await capture.getByLabel('Value').fill('0x10')
  board.probes = () => 0
  await button(p, 'Capture').click()
  await capture.getByText('Waiting for the trigger').waitFor()
  await capture.getByRole('button', { name: 'Stop' }).click()
  await p.locator('.waves').waitFor()
  assert.equal(await value('part.count'), '0')

  // Set a signal on the board while its circuit runs.
  await p.locator('.tabs').getByRole('button', { name: 'Circuit', exact: true }).click()
  const controls = p.getByRole('region', { name: 'Controls' })
  for (const label of ['count[23:0]', 'out'])
    await controls.getByLabel('Add a control').selectOption({ label })
  await controls.getByLabel('Bits of part.count[23:0]').fill('[7:0]')
  await controls.getByLabel('Bits of part.count[23:0]').press('Enter')
  await controls.getByLabel('Bits of part.count[7:0]').waitFor()
  Object.assign(board, { controls: [12, 1], held: [false, false] })
  await controls.getByRole('button', { name: 'Connect' }).click()
  await controls.getByText(/The board runs another circuit/).waitFor()
  board.key = await p.evaluate(() => window.recorderKey)
  await controls.getByRole('button', { name: 'Connect' }).click()
  const count = controls.getByLabel('Set part.count[7:0]')
  await controls.getByText('Live', { exact: true }).waitFor()
  assert.equal(await count.inputValue(), '12')
  await count.fill('300')
  await count.press('Enter')
  assert.equal(await count.getAttribute('aria-invalid'), 'true')
  await count.fill('0x2a')
  await count.press('Enter')
  const release = controls.getByRole('button', { name: 'Release' })
  await release.waitFor()
  assert.equal(await count.inputValue(), '42')
  await controls.getByLabel('Slide part.count[7:0]').fill('99')
  await controls.getByLabel('Set part.out').getByRole('button', { name: '0' }).click()
  await release.nth(1).waitFor()
  assert.deepEqual(
    [board.controls, board.held],
    [
      [99, 0],
      [true, true],
    ],
  )
  if (process.env.SHOT) await p.screenshot({ path: process.env.SHOT })
  // A capture works meanwhile, though no simulation can explain it.
  board.probes = probes
  await capture.getByLabel('Start').selectOption({ label: 'right away' })
  await button(p, 'Capture').click()
  await p.locator('.waves').waitFor()
  assert.equal(await button(p, 'Compare').count(), 0)
  await p.locator('.tabs').getByRole('button', { name: 'Circuit', exact: true }).click()
  await controls.getByRole('button', { name: 'Connect' }).click()
  await release.first().click()
  await release.nth(1).waitFor({ state: 'detached' })
  assert.deepEqual(board.held, [false, true])
  await controls.getByRole('button', { name: 'Disconnect' }).click()

  // The circuit can be built with the recorder in it.
  assert.match(await buildCircuit(p), /✓ Verified /)
  await p.locator('.tabs').getByRole('button', { name: 'Circuit', exact: true }).click()
  await p.getByRole('region', { name: 'Space' }).getByText('1 of 1').waitFor()
  await capture.getByTitle('Remove part.out').click()
  await capture.getByTitle('Remove part.count[7:0]').click()
  await capture.getByText('Record signals on the board').waitFor()
  await controls.getByTitle('Remove part.out').click()
  await controls.getByTitle('Remove part.count[7:0]').click()
  await controls.getByText('Change a signal on the board').waitFor()
})

/** Diretta's loader, which starts the uploaded program in an emulated processor. */
async function mockBoard(p) {
  const board = { uploads: 0 }
  await p.exposeFunction('loaderAnswer', (bytes) => {
    const packet = Buffer.from(bytes)
    assert.equal(packet.toString('ascii', 0, 4), 'DUB1')
    const answer = Buffer.alloc(20)
    answer.write('DUR1')
    answer.writeUInt32LE(packet.readUInt32LE(4), 4)
    answer.writeUInt32LE(0x40200001, 8)
    answer.writeUInt32LE(crc32(answer.subarray(0, 16)), 16)
    const finished = packet[14] === 4
    if (finished) {
      board.uploads++
      board.processor = processor(board.elf)
    }
    return { answer: Array.from(answer), finished }
  })
  await p.exposeFunction('boardAnswer', (packet) => board.processor.answer(packet))
  await p.evaluate(() => {
    let loader = true
    const port = Object.assign(new EventTarget(), {
      async open({ baudRate }) {
        if (baudRate === 1200) loader = true
        port.readable = new ReadableStream({
          start(output) {
            port.writable = new WritableStream({
              async write(bytes) {
                if (loader) {
                  const { answer, finished } = await window.loaderAnswer(Array.from(bytes))
                  output.enqueue(new Uint8Array(answer))
                  if (finished) loader = false
                  return
                }
                const answer = await window.boardAnswer(new TextDecoder().decode(bytes))
                if (answer) output.enqueue(new TextEncoder().encode('hello\n' + answer))
              },
            })
          },
        })
      },
      async setSignals() {},
      async close() {},
    })
    Object.defineProperty(navigator, 'serial', {
      value: { getPorts: async () => [port], requestPort: async () => port },
    })
  })
  return board
}

test('the debugging guide finds its bug', async (t) => {
  const p = await start(t)
  await circuit(p)
  const guide = await readFile('../docs/src/content/docs/ide/debug.mdx', 'utf8')
  const [sketch, fix] = guide
    .split('```cpp\n')
    .slice(1)
    .map((block) => block.split('```')[0].replace(/^   /gm, ''))
  await source(p, sketch.replace(/^ *int pause = .*$/m, '    ' + fix.trim()), { paste: true })
  assert.match(await build(p), /Verified /)
  await source(p, sketch, { paste: true })
  const board = await mockBoard(p)
  await button(p, 'Debug').first().click()
  await p.getByText(/Built with the debugger/).waitFor({ timeout: 60000 })
  await button(p, 'Output').click()
  board.elf = await artifact(p, 'ELF')
  await button(p, 'Serial').click()
  await button(p, 'Connect Diretta').click()
  await button(p, 'Replace the saved program and debug').click()

  // It stops at the first line, runs into the bug and shows it.
  const bar = p.getByRole('group', { name: 'Debugger' })
  const at = (place) => bar.getByRole('button', { name: place, exact: true }).waitFor()
  await at('setup · main.cpp:11')
  await p.keyboard.press('F5')
  await bar.getByText('Running').waitFor()
  await p.waitForTimeout(1500)
  await p.keyboard.press('F5')
  await at('loop · main.cpp:19')
  const values = async (text) =>
    p.locator('.view-line').filter({ hasText: text }).locator('.line-value').allInnerTexts()
  await p.waitForFunction(() => document.querySelector('.line-value'))
  assert.deepEqual(
    (await values('delay(wait)')).map((v) => v.trim()),
    ['-100'],
  )

  await p.locator('.margin-view-overlays .line-numbers', { hasText: '18' }).click()
  // The board is known now, so this builds nothing and asks nothing.
  await button(p, 'Debug').first().click()
  await at('loop · main.cpp:18')
  assert.equal(board.uploads, 2)
  for (const pause of ['500', '400']) {
    await p.keyboard.press('F11')
    await at('pauseAfter · main.cpp:6')
    await p.keyboard.press('F10')
    await at('pauseAfter · main.cpp:7')
    await p.waitForFunction(
      (pause) =>
        [...document.querySelectorAll('.line-value')].some((v) => v.textContent.trim() === pause),
      pause,
    )
    await p.keyboard.press('F5')
    await at('loop · main.cpp:18')
  }
})

test('an Embassy task can be debugged', async (t) => {
  const p = await start(t)
  await circuit(p, /Embassy/)
  const starters = JSON.parse(await readFile('rust-starters.json', 'utf8'))
  const starter = starters.diretta.embassy['src/main.rs']
  const line = starter.split('\n').findIndex((l) => l.includes('led.write(1)')) + 1
  await p.keyboard.press('Control+g')
  await p.keyboard.type(String(line))
  await p.keyboard.press('Enter')
  await p.locator('footer').getByText(`Ln ${line}, Col 1`).waitFor()
  await p.keyboard.press('F9')
  const board = await mockBoard(p)
  await button(p, 'Debug').first().click()
  await p.getByText(/Built with the debugger/).waitFor({ timeout: 60000 })
  await button(p, 'Output').click()
  board.elf = await artifact(p, 'ELF')
  await button(p, 'Serial').click()
  await button(p, 'Connect Diretta').click()
  await button(p, 'Replace the saved program and debug').click()
  const bar = p.getByRole('group', { name: 'Debugger' })
  const at = (line) =>
    bar.getByRole('button', { name: `blink · main.rs:${line}`, exact: true }).waitFor()
  await at(line)
  // The next line starts a timer and leaves the task.
  await p.keyboard.press('F10')
  await at(line + 1)
})

const robot = `#include <Arduino.h>

struct Reading {
  int16_t raw;
  float volts;
};
int total = 0;

Reading measure(int step) {
  Reading reading = {static_cast<int16_t>(step * 100), step * 0.25f};
  return reading;
}

void setup() {
  Serial.begin(115200);
}

void loop() {
  static int step = 0;
  step++;
  Reading now = measure(step);
  total += now.raw;
  if (step == 3) *reinterpret_cast<volatile int *>(0x20) = step;
  Serial.println(total);
}
`

test('a sketch on Logica runs a PIOC program', async (t) => {
  const p = await start(t)
  await command(p, 'PIOC: New Program Square Wave')
  await p.locator('.view-line').filter({ hasText: 'HALF_US: u16 = 500' }).waitFor()
  const log = await build(p)
  assert.match(log, /Verified /)
  const elf = await artifact(p, 'ELF')
  assert.ok(elf.includes('weird_pioc_load'))
  if (process.env.S) await p.screenshot({ path: process.env.S + '/pioc.png' })
  await button(p, 'Simulate').click()
  await p.getByRole('listbox', { name: 'Signals' }).waitFor()
  if (process.env.S) await p.screenshot({ path: process.env.S + '/pioc2.png' })

  // A mistake in the program is a problem at its line.
  await p.getByRole('button', { name: 'wave.rs', exact: true }).last().click()
  await source(p, 'fn main() {\n    IO2.toggle();\n}\n')
  await button(p, 'Build').click()
  await p
    .getByRole('button', { name: /Problems/ })
    .first()
    .click()
  await p.getByText(/IO2/).first().waitFor()
})

test('an LED strip on a PIOC program shows its colors', async (t) => {
  const p = await start(t)
  await p.getByTitle('New source file').click()
  await p.getByLabel('Filename').fill('strip.asm')
  await p.getByLabel('Filename').press('Enter')
  const bundled = (name) => readFile('../crates/weird-pioc-programs/asm/' + name, 'utf8')
  const delay = await bundled('delay.asm')
  const code = (await bundled('ws2812.asm')).replace(/^\s*INCLUDE delay.asm$/m, () => delay)
  const steps = (chip) => `; sim: IO0 leds 3 ${chip}
; sim: load #ff0000 #00a040 #2040ff
; sim: set R0 9
; sim: set R2 60
; sim: set R5 5
; sim: set R3 data.high
; sim: set R4 data.low
; sim: send 1
; sim: expect IO0 #ff0000 #00a040 #2040ff
`
  await source(p, steps('ws2812b') + code, { paste: true })
  await button(p, 'Simulate').click()
  const output = p.locator('.output')
  await output.getByText('The LEDs on IO0 changed once and show #ff0000 #00a040 #2040ff').waitFor()
  const panel = p.getByRole('region', { name: 'Decoded bus' })
  await p.getByTitle('LEDs on IO0').click()
  await panel.getByTitle('#00a040').click()
  assert.equal(await panel.getByTitle('#00a040').getAttribute('aria-current'), 'true')
  await panel.getByText('3 colors').waitFor()
  if (process.env.S) await p.waitForTimeout(300)
  if (process.env.S) await p.screenshot({ path: process.env.S + '/leds.png' })
  await p.getByRole('button', { name: 'strip.asm', exact: true }).last().click()
  await source(p, (steps('ws2812b') + code).replace('R2 60', 'R2 80'), { paste: true })
  await button(p, /^Failed in \d+ ms$/).waitFor()
  await p.getByRole('button', { name: /^Problems/ }).click()
  await p.getByText(/the LEDs need 650 ns to 950 ns/).waitFor()
})

test('ready PIOC programs have commands and queues that their sketch uses', async (t) => {
  const p = await start(t)
  await command(p, 'PIOC: New Program Serial Port')
  await p.locator('.view-line').filter({ hasText: 'static TX' }).waitFor()
  await button(p, 'Simulate').click()
  await p.locator('.output').getByText('IO0 sent "Hello from the PIOC\\r\\n"').waitFor()
  await p.getByTitle('UART on IO0').click()
  const panel = p.getByRole('region', { name: 'Decoded bus' })
  await panel.getByText('21 words').waitFor()
  if (process.env.S) await p.waitForTimeout(300)
  if (process.env.S) await p.screenshot({ path: process.env.S + '/uart.png' })
  assert.match(await build(p), /Verified /)
  await command(p, 'PIOC: New Program Rotary Encoder')
  await p.locator('.view-line').filter({ hasText: 'Follows a rotary encoder' }).first().waitFor()
  await button(p, 'Simulate').click()
  await p.locator('.output').getByText('encoder ran for').waitFor()
  await p.locator('.output').getByText('Simulated in').waitFor()
})

test('a recording of a PIOC program is compared with its simulation', async (t) => {
  const p = await start(t)
  await command(p, 'PIOC: New Program Square Wave')
  await p.locator('.view-line').filter({ hasText: 'HALF_US: u16 = 500' }).waitFor()
  const text = await readFile('../crates/weird-pioc-programs/programs/wave.rs', 'utf8')
  const run = (half) =>
    simulate(text.replace(/^\/\/ sim: .*\n/gm, ''), 'set HALF_US ' + half, 'wait 9ms')
  const board = pinRecorder({
    program: run(250),
    levels: (half, clock) => (half === 5 ? levelsAt(board.program, clock + 9000) << 2 : 0),
  })
  await mockRecorder(p, board)
  const signal = (path) => wave(p, path)
  await button(p, 'Capture').click()
  const panel = p.locator('.pin-capture')
  await panel.getByRole('button', { name: 'Add the recorder' }).click()
  await panel.getByRole('checkbox', { name: 'PC18' }).check()
  await panel.getByRole('checkbox', { name: 'PC19' }).check()
  await panel.getByLabel('Record for').selectOption({ label: '5 ms' })
  const capture = panel.getByRole('button', { name: 'Capture', exact: true })
  await capture.click()
  await signal('pins.PC18_PIOC_IO0').waitFor()
  await p.getByRole('button', { name: 'Compare', exact: true }).click()
  const result = p.getByRole('status', { name: 'Comparison' })
  await result
    .getByText(/^The board does the same as the simulation. All \d+ changes fit/)
    .waitFor()
  await signal('board.IO0').waitFor()
  await signal('wave.IO0').waitFor()
  if (process.env.S) await p.screenshot({ path: process.env.S + '/compare.png' })

  // The board runs another program. The comparison follows the code until it fits.
  board.program = run(400)
  await capture.click()
  await signal('pins.PC18_PIOC_IO0').waitFor()
  await p.getByRole('button', { name: 'Compare', exact: true }).click()
  await result.getByText(/stays (high|low) for about 40\d.* µs, and for \d+.* µs/).waitFor()
  await signal('board.differs').waitFor()
  if (process.env.S) await p.screenshot({ path: process.env.S + '/compare2.png' })
  await p.getByRole('button', { name: 'wave.rs', exact: true }).last().click()
  await source(p, text.replace('sim: set HALF_US 500', 'sim: set HALF_US 400'), { paste: true })
  await p.locator('.tabs').getByRole('button', { name: 'wave waves' }).click()
  await result.getByText(/^The board does the same/).waitFor()
})

test('a PIOC program changes on the board while the sketch runs', async (t) => {
  const p = await start(t)
  await command(p, 'PIOC: New Program Square Wave')
  await p.locator('.view-line').filter({ hasText: 'HALF_US: u16 = 500' }).waitFor()
  assert.match(await build(p), /Verified /)
  assert.ok((await artifact(p, 'ELF')).includes('weird_live_request'))

  // The sketch has set HALF_US to 250.
  const [built] = await p.evaluate(() => {
    const key = Object.keys(localStorage).find((key) => key.startsWith('weirdo:live:'))
    return JSON.parse(localStorage[key])
  })
  const board = liveBoard({
    memory: [...built.code, ...Array(2048 - built.code.length).fill(0xffff)],
    registers: [250, 0, 7, ...Array(29).fill(0)],
    run: (_, registers) => registers.splice(0, 4, 244, 1, 0, 0),
  })
  await mockLogica(p, board)
  const live = p.getByRole('button', { name: 'PIOC', exact: true })
  await live.click()
  const view = p.locator('aside')
  await view.getByRole('button', { name: 'Connect', exact: true }).click()
  await view.getByText('Your latest changes run on the board.').waitFor()
  const half = view.getByLabel('HALF_US')
  assert.equal(await half.inputValue(), '250')
  assert.equal(await view.getByLabel('PERIODS').inputValue(), '7')

  // The new program keeps what the sketch set.
  const text = await readFile('../crates/weird-pioc-programs/programs/wave.rs', 'utf8')
  await source(p, text.replace('IO1.toggle();\n', ''), { paste: true })
  for (let wait = 0; !board.loads && wait < 50; wait++) await p.waitForTimeout(100)
  assert.equal(board.loads, 1)
  await view.getByText('Your latest changes run on the board.').waitFor()
  assert.deepEqual(board.registers.slice(0, 3), [250, 0, 0])
  assert.ok(board.running)

  await half.click()
  await half.press('ArrowUp')
  await p.waitForTimeout(100)
  assert.equal(board.registers[0], 251)
  await half.fill('70000')
  assert.equal(await half.getAttribute('aria-invalid'), 'true')
  await half.fill('300')
  await half.press('Enter')
  await p.waitForTimeout(200)
  assert.deepEqual(board.registers.slice(0, 2), [44, 1])
  await view.getByLabel('Command').fill('41')
  await view.getByRole('button', { name: 'Send' }).click()
  await view.locator('.live-reply', { hasText: '42' }).waitFor()
  if (process.env.S) await p.screenshot({ path: process.env.S + '/live.png' })

  // Mistakes and other variables stay off the board.
  await source(p, text.replace('PERIODS: u16', 'PERIODS: u8'), { paste: true })
  await view.getByText(/The sketch knows PERIODS as u16, and it's u8 now/).waitFor()
  await source(p, text.replace('IO0.toggle()', 'IO0.togle()'), { paste: true })
  await view.getByRole('button', { name: 'Show the mistake' }).click()
  await p.locator('.monaco-editor .squiggly-error').first().waitFor()
  if (process.env.S) await p.screenshot({ path: process.env.S + '/live2.png' })
  assert.equal(board.loads, 1)
})

test('the commands of a PIOC program can be called on the board', async (t) => {
  const p = await start(t)
  await command(p, 'PIOC: New Program LED Strip')
  await p.locator('.view-line').filter({ hasText: 'A light that runs along' }).waitFor()
  assert.match(await build(p), /Verified /)
  const [built] = await p.evaluate(() => {
    const key = Object.keys(localStorage).find((key) => key.startsWith('weirdo:live:'))
    return JSON.parse(localStorage[key])
  })
  const board = liveBoard({
    memory: [...built.code, ...Array(2048 - built.code.length).fill(0xffff)],
  })
  await mockLogica(p, board)
  await p.getByRole('button', { name: 'PIOC', exact: true }).click()
  const view = p.locator('aside')
  await view.getByRole('button', { name: 'Connect', exact: true }).click()
  await view.getByText('Your latest changes run on the board.').waitFor()
  const call = view.getByRole('button', { name: 'Call color' })
  await view.getByLabel('color red').fill('255')
  await view.getByLabel('color green').fill('800')
  await view.getByLabel('color blue').fill('0')
  assert.ok(await call.isDisabled())
  await view.getByLabel('color green').fill('80')
  await call.click()
  await view.locator('.live-reply', { hasText: 'color(255, 80, 0)' }).waitFor()
  assert.deepEqual(board.commands, [1])
  assert.deepEqual(board.registers.slice(29), [255, 80, 0])
  if (process.env.S) await p.screenshot({ path: process.env.S + '/call.png' })

  // Other variables and commands can follow. The sketch still finds its own.
  const text = await readFile('../crates/weird-pioc-programs/programs/leds.rs', 'utf8')
  const off = '#[command]\nfn off() {\n    RED = 0;\n}\n\n'
  const more = text
    .replace('BLUE: u8 = 255;', 'BLUE: u8 = 255;\nstatic mut TURNS: u8 = 0;')
    .replace('fn send(byte', off + 'fn send(byte')
  await source(p, more, { paste: true })
  await view.getByRole('button', { name: 'Call off' }).waitFor()
  assert.equal(board.loads, 1)
  await source(p, text.replace('/// Shine in', off + '/// Shine in'), { paste: true })
  await view.getByText(/color has another place. Add new commands after the others/).waitFor()
  assert.equal(board.loads, 1)
})

const strip = `timing! {
    IO0 high: 250..=550 ns, 650..=950 ns;
    IO0 low: 300..=1000 ns, 280 us..;
}
static mut COLOR: [u8; 3] = [16, 0, 32];

#[inline]
fn bit(one: bool) {
    IO0.set_high();
    #[equal_time]
    if one {
        delay_ns(700);
        IO0.set_low();
        delay_ns(100);
    } else {
        delay_ns(300);
        IO0.set_low();
    }
}

fn main() -> ! {
    IO0.set_low();
    IO0.set_output();
    loop {
        for n in 0..3 {
            let mut byte = COLOR[n];
            for _ in 0..8 {
                bit(byte & 0x80 != 0);
                byte <<= 1;
            }
        }
        delay_us(300);
    }
}
`

test('a PIOC program shows and keeps its timing', async (t) => {
  const p = await start(t)
  await command(p, 'PIOC: New Program Square Wave')
  await p.locator('.view-line').filter({ hasText: 'HALF_US: u16 = 500' }).waitFor()
  await source(p, strip, { paste: true })
  const note = (text) => p.locator('.clock-note').filter({ hasText: text }).first()
  await note(/each\sturn/).waitFor()
  const rule = p.locator('.clock-note.rule')
  await p.keyboard.press(process.platform === 'darwin' ? 'Meta+ArrowUp' : 'Control+Home')
  await rule.nth(1).waitFor()
  assert.match(await rule.first().innerText(), /^✓\s\d+\sns\sor\s\d+\sns$/)

  await p.keyboard.press(process.platform === 'darwin' ? 'Meta+ArrowDown' : 'Control+End')

  // The panel has the instructions of the line at the cursor.
  await p.getByRole('button', { name: 'PIOC', exact: true }).click()
  const view = p.locator('aside')
  await view.getByText(/of 2048/).waitFor()
  await p.locator('.view-line').filter({ hasText: 'IO0.set_output();' }).first().click()
  await view.locator('.pioc-words button.on', { hasText: 'BS SFR_PORT_DIR' }).waitFor()
  if (process.env.S) await p.screenshot({ path: process.env.S + '/timing.png' })

  // A path that is too long is a problem while typing, with its lines.
  await source(p, strip.replace('delay_ns(700)', 'delay_ns(1200)'), { paste: true })
  await p.keyboard.press(process.platform === 'darwin' ? 'Meta+ArrowUp' : 'Control+Home')
  await p.locator('.monaco-editor .squiggly-error').first().waitFor()
  await p
    .getByRole('button', { name: /Problems/ })
    .first()
    .click()
  await p
    .getByText(/IO0 can stay high for 1\.\d+ us .* See lines 9, /)
    .first()
    .waitFor()
  if (process.env.S) await p.screenshot({ path: process.env.S + '/timing2.png' })
  assert.equal(await rule.count(), 0)

  await command(p, 'PIOC: Hide Clocks')
  await source(p, strip, { paste: true })
  await p.keyboard.press(process.platform === 'darwin' ? 'Meta+ArrowUp' : 'Control+Home')
  await p.locator('.monaco-editor .squiggly-error').first().waitFor({ state: 'detached' })
  assert.equal(await p.locator('.clock-note').count(), 0)
})

/** Logica after its loader, which starts the program in an emulated processor. */
async function mockLogica(p, board = {}) {
  board.answer ??= (packet) => (board.processor ??= processor(board.elf)).answer(packet)
  await p.exposeFunction('boardAnswer', (packet) => board.answer(packet))
  await p.evaluate(() => {
    const port = Object.assign(new EventTarget(), {
      getInfo: () => ({ usbVendorId: 0x16d0, usbProductId: 0x1600 }),
      async open() {
        port.readable = new ReadableStream({
          start(output) {
            port.writable = new WritableStream({
              async write(bytes) {
                const answer = await window.boardAnswer(new TextDecoder().decode(bytes))
                if (answer) output.enqueue(new TextEncoder().encode('hello\n' + answer))
              },
            })
          },
        })
      },
      async setSignals() {},
      async close() {},
    })
    const serial = new EventTarget()
    serial.getPorts = async () => [port]
    serial.requestPort = async () => port
    Object.defineProperty(navigator, 'serial', { value: serial })
  })
  return board
}

test('the debugger stops and steps the program on Logica', async (t) => {
  const p = await start(t)
  await source(p, robot.replace('0x20)', '0x30000000)'), { paste: true })
  const line = (n) => p.locator('.margin-view-overlays .line-numbers', { hasText: String(n) })
  for (const n of [20, 21, 22, 23]) await line(n).first().click()
  const board = await mockLogica(p)
  await button(p, 'Debug').first().click()
  await p.getByText(/Built with the debugger/).waitFor({ timeout: 60000 })
  await button(p, 'Output').click()
  board.elf = await artifact(p, 'ELF')
  await button(p, 'Serial').click()
  await button(p, 'Connect Logica').click()
  await button(p, 'Start loader').click()
  await button(p, 'Replace the saved program and debug').click()

  const bar = p.getByRole('group', { name: 'Debugger' })
  const at = (place) => bar.getByRole('button', { name: place, exact: true }).waitFor()
  await bar.getByText('Stopped at a breakpoint').waitFor({ timeout: 30000 })
  await at('loop · main.cpp:20')
  // The chip has room for three. The fourth says so.
  const view = p.locator('.debug-view')
  await view.getByTitle('Logica can hold 3 breakpoints at a time.').waitFor()
  await view.getByText('total', { exact: true }).waitFor()
  assert.equal(await view.getByTitle('Stop when it changes').count(), 0)

  await p.keyboard.press('F5')
  await at('loop · main.cpp:21')
  await p.keyboard.press('F11')
  await at('measure · main.cpp:10')
  await p.keyboard.press('Shift+F11')
  await at('loop · main.cpp:21')
  if (process.env.S) await p.screenshot({ path: process.env.S + '/debug-logica.png' })
  for (const n of [20, 21, 22, 23]) await line(n).first().click()
  await p.waitForFunction(() => !document.querySelector('.breakpoint:not(.hint)'))
  await p.keyboard.press('F5')
  await bar.getByText('The program wrote to 0x30000000, which it cannot change.').waitFor()
  await at('loop · main.cpp:23')
})

test('the debugger stops and steps the program on the board', async (t) => {
  const p = await start(t)
  await p.evaluate(() => window.scrollTo(0, 0))
  await circuit(p)
  await source(p, robot, { paste: true })
  const line = (n) => p.locator('.margin-view-overlays .line-numbers', { hasText: String(n) })
  await line(21).first().click()
  await p.locator('.breakpoint:not(.hint)').waitFor()
  const board = await mockBoard(p)

  await button(p, 'Debug').first().click()
  await p.getByText(/Built with the debugger/).waitFor({ timeout: 60000 })
  await button(p, 'Output').click()
  board.elf = await artifact(p, 'ELF')
  await button(p, 'Serial').click()
  await button(p, 'Connect Diretta').click()
  await button(p, 'Replace the saved program and debug').click()

  const bar = p.getByRole('group', { name: 'Debugger' })
  const at = (place) => bar.getByRole('button', { name: place, exact: true }).waitFor()
  await bar.getByText('Stopped at a breakpoint').waitFor({ timeout: 30000 })
  await at('loop · main.cpp:21')
  const view = p.locator('.debug-view')
  const value = (name) =>
    view
      .locator('.debug-value')
      .filter({ has: p.locator('span', { hasText: new RegExp('^' + name + '$') }) })
      .locator('code')
      .first()
      .innerText()
  assert.equal(await value('step'), '1')
  assert.equal(board.uploads, 1)

  // Into the function on this line, over a line in it, and out again.
  await p.keyboard.press('F11')
  await at('measure · main.cpp:10')
  await view.getByRole('button', { name: /^loop/ }).waitFor()
  await p.keyboard.press('F10')
  await at('measure · main.cpp:11')
  assert.equal(await value('reading'), '{raw: 100, volts: 0.25}')
  await p.keyboard.press('Shift+F11')
  await at('loop · main.cpp:21')
  await p.keyboard.press('F10')
  await at('loop · main.cpp:22')
  await p.waitForFunction(() =>
    [...document.querySelectorAll('.line-value')].some((v) => v.textContent.trim() === '1'),
  )
  await view.getByRole('button', { name: 'Open now' }).click()
  assert.equal(await value('volts'), '0.25')
  if (process.env.S) await p.screenshot({ path: process.env.S + '/debug1.png' })

  // Change a value on the board, and stop when the program changes it.
  await view.getByText('0', { exact: true }).last().dblclick()
  await view.getByLabel('New value of total').fill('7')
  await view.getByLabel('New value of total').press('Enter')
  await view.locator('.debug-value.changed').getByText('7', { exact: true }).waitFor()
  await line(21).first().click()
  await p.waitForFunction(() => !document.querySelector('.breakpoint:not(.hint)'))
  await view.getByTitle('Stop when it changes').first().click()
  await view.getByText('total changes').waitFor()
  await p.keyboard.press('F5')
  await bar.getByText('total changed').waitFor()
  assert.equal(await value('total'), '107')
  await view.getByTitle('Remove').click()

  // The end of the line shows the member that it uses.
  await p.waitForFunction(() =>
    [...document.querySelectorAll('.line-value-name')].some(
      (v) => v.textContent.trim() === 'now.raw',
    ),
  )
  // A crash shows where it happened, and what there was.
  await p.keyboard.press('F5')
  await bar.getByText('The program wrote to 0x00000020, which it cannot change.').waitFor()
  await at('loop · main.cpp:23')
  assert.equal(await value('step'), '3')
  assert.ok(await bar.getByTitle('Continue (F5)').isDisabled())
  if (process.env.S) await p.screenshot({ path: process.env.S + '/debug2.png' })

  // An edit builds and uploads again without questions.
  await source(p, robot.replace('* 100', '* 200'), { paste: true })
  await bar.getByText(/Source changed/).waitFor()
  await p.keyboard.press('Shift+F5')
  await bar.waitFor({ state: 'detached' })
  assert.deepEqual(await p.locator('.toast.error').allInnerTexts(), [])
})

test('a Rust circuit runs at another clock and connects every kind of peripheral', async (t) => {
  const p = await start(t)
  await p.context().setOffline(false)
  await circuit(p, /^Rust/)
  const starter = JSON.parse(await readFile('rust-starters.json', 'utf8')).diretta.rust
  const manifest = starter['weird.toml'].replace(
    '[env.prototype]\n',
    '[env.prototype]\nboot = "ag32-usb"\n',
  )
  await p.locator('.tree').getByText('weird.toml', { exact: true }).click()
  await source(p, manifest + (await readFile('test/peripherals/cores.toml', 'utf8')), {
    paste: true,
  })
  await p.locator('.tree').getByText('main.rs', { exact: true }).click()
  await source(p, await readFile('test/peripherals/main.rs', 'utf8'), { paste: true })
  const log = await buildCircuit(p)
  assert.match(log, /✓ Verified /, log)
  if (process.env.SAVE) {
    const { writeFileSync } = await import('node:fs')
    writeFileSync(process.env.SAVE + '/per.elf', await artifact(p, 'ELF'))
    writeFileSync(process.env.SAVE + '/per.fab', await artifact(p, 'FPGA circuit'))
  }

  // Ethernet takes most of the pins.
  const ethernet = `
[env.prototype.fabric.cores.eth]
core = "mac0"
pins = { ref_clk = "IO1", crs_dv = "IO5", rxd0 = "IO7", rxd1 = "IO8", txd0 = "IO9", txd1 = "IO10", tx_en = "IO11", mdc = "IO12", mdio = "IO13" }
`
  await p.locator('.tree').getByText('weird.toml', { exact: true }).click()
  await source(p, manifest + ethernet, { paste: true })
  await p.locator('.tree').getByText('main.rs', { exact: true }).click()
  await source(
    p,
    starter['src/main.rs'].replace(
      'let _ = board::init();',
      'let id = board::init().fabric.eth.mdio_read(1, 2);\n    core::hint::black_box(id.is_ok());',
    ),
    { paste: true },
  )
  assert.match(await buildCircuit(p), /✓ Verified /)
})

const counter = `module counter (
  input wire clk,
  input wire bus_we,
  input wire [0:0] bus_addr,
  input wire [31:0] bus_wdata,
  output wire [31:0] bus_rdata,
  output wire out
);
  reg [31:0] count = 0;
  always @(posedge clk)
    if (bus_we) count <= bus_wdata;
    else count <= count + 1;
  assign bus_rdata = count;
  assign out = count[22];
endmodule
`

test('Python and sketches run with their own circuit, clock and pins', async (t) => {
  const p = await start(t)
  await p.context().setOffline(false)
  const save = async (name, second = 'FPGA circuit') => {
    if (!process.env.SAVE) return
    const { writeFileSync } = await import('node:fs')
    writeFileSync(process.env.SAVE + `/${name}.bin`, await artifact(p, 'Binary'))
    writeFileSync(process.env.SAVE + `/${name}.fab`, await artifact(p, second))
  }
  const change = async (kind, extra = '') => {
    await command(p, 'FPGA: New Verilog Circuit')
    await p.getByLabel('Filename').fill('counter.v')
    await p.getByLabel('Filename').press('Enter')
    await p.locator('.tree').getByText('counter.v', { exact: true }).waitFor()
    await source(p, counter, { paste: true })
    await p.locator('.tree').getByText('weird.toml', { exact: true }).click()
    const base = await readFile(`../web/compiler/${kind}/weird.toml`, 'utf8')
    // The lights bank gets another pin, and the counter the first registers.
    const text = base.replace('{ p0 = "IO18" }', '{ p0 = "IO18", p1 = "IO7" }')
    await source(
      p,
      `${text}
[env.prototype.fabric]
clock_mhz = 50

[env.prototype.fabric.cores.counter]
source = "fabric/counter.v"
module = "counter"
registers = 2
outputs = { out = "IO8" }
${extra}`,
      { paste: true },
    )
  }
  await circuit(p, /^MicroPython/)
  await change('micropython')
  await p.locator('.tree').getByText('main.py', { exact: true }).click()
  await source(
    p,
    `import time
from machine import mem32

while True:
    mem32[0x60000000] = 0
    time.sleep_ms(10)
    print("ticks", mem32[0x60000000])
    time.sleep_ms(500)
`,
    { paste: true },
  )
  const python = await buildCircuit(p)
  assert.match(python, /Circuit counter · registers at 0x60000000/)
  assert.match(python, /Packed the circuit into [\d,]+ bytes/)
  assert.match(python, /✓ Verified /)
  await save('python', 'MicroPython VM')
  await button(p, 'Circuit').click()
  await p
    .getByRole('region', { name: 'Pins' })
    .getByText('counter.out')
    .waitFor({ timeout: 120000 })

  await circuit(p, /^Arduino/)
  await change(
    'diretta',
    `
[env.prototype.fabric.cores.link]
core = "uart1"
pins = { tx = "IO26", rx = "IO27" }
`,
  )
  await p.locator('.tree').getByText('main.cpp', { exact: true }).click()
  await source(
    p,
    `#include <Arduino.h>
auto counter = reinterpret_cast<volatile uint32_t *>(0x60000000);
void setup() { Serial.begin(115200); }
void loop() {
  counter[0] = 0;
  delay(10);
  uint32_t ticks = counter[0];
  Serial.print("ticks ");
  Serial.print(ticks);
  Serial.print(" of ");
  Serial.println(F_CPU / 100);
  delay(500);
}
`,
    { paste: true },
  )
  assert.match(await buildCircuit(p), /✓ Verified /)
  await save('arduino')
})

// Everything that Arduino and Python have a driver for, without USB or lights.
const connected = `
[env.prototype.fabric]
clock_mhz = 124

[env.prototype.fabric.cores.link]
core = "uart1"
pins = { tx = "IO13", rx = "IO14" }

[env.prototype.fabric.cores.sensors]
core = "i2c0"
pins = { scl = "IO7", sda = "IO8" }

[env.prototype.fabric.cores.screen]
core = "spi"
pins = { sck = "IO9", mosi = "IO10", miso = "IO11" }

[env.prototype.fabric.cores.motor]
core = "gptimer0"
pins = { ch0 = "IO5" }

[env.prototype.fabric.cores.car]
core = "can0"
pins = { tx = "U0_TX", rx = "U0_RX" }

[env.prototype.fabric.cores.buttons]
core = "gpio2"
pins = { o0 = "IO18", i1 = "IO26" }
`

test('Python and sketches have a driver for what the circuit connects', async (t) => {
  const p = await start(t)
  await p.context().setOffline(false)
  const change = async (kind) => {
    await p.locator('.tree').getByText('weird.toml', { exact: true }).click()
    const base = await readFile(`../web/compiler/${kind}/weird.toml`, 'utf8')
    const text = base.slice(0, base.indexOf('[env.prototype.fabric.cores.usb]')) + connected
    await source(p, text, { paste: true })
  }
  await circuit(p, /^MicroPython/)
  await change('micropython')
  await p.locator('.tree').getByText('main.py', { exact: true }).click()
  const python = `from machine import CAN, I2C, PWM, Pin, SPI, UART

uart = UART(1, 9600)
can = CAN(0, bitrate=250000)
bus = I2C(0)
spi = SPI(0, baudrate=1000000)
motor = PWM("IO5", freq=20000, duty_u16=1000)
Pin("IO26").irq(lambda pin: uart.write("pressed"), Pin.IRQ_FALLING)
`
  await source(p, python, { paste: true })
  assert.match(await buildCircuit(p), /✓ Verified /)
  // A drawing of zeros takes little room in the source, but not in the program.
  await source(p, python + `# ${'0123456789'.repeat(1000)}\n`, { paste: true })
  assert.match(await buildCircuit(p), /drivers and the Python files don't fit together/)

  await circuit(p, /^Arduino/)
  await change('diretta')
  await p.locator('.tree').getByText('main.cpp', { exact: true }).click()
  await source(
    p,
    `#include <Arduino.h>
#include <CAN.h>
#include <SPI.h>
#include <Wire.h>
static_assert(F_CPU == 124000000);
void pressed() { Serial1.println("pressed"); }
void setup() {
  Serial1.begin(9600);
  CAN.begin(CanBitRate::BR_250k);
  Wire.begin();
  SPI.begin();
  pinMode(18, OUTPUT);
  analogWrite(5, 10);
  attachInterrupt(digitalPinToInterrupt(26), pressed, FALLING);
}
void loop() {
  digitalWrite(18, SPI.transfer(1) != 0);
  if (CAN.available()) Serial1.println(CAN.read());
}
`,
    { paste: true },
  )
  assert.match(await buildCircuit(p), /✓ Verified /)
})

test('a Rust circuit takes its clock from a pin or the oscillator', async (t) => {
  const p = await start(t)
  await p.context().setOffline(false)
  await circuit(p, /^Rust/)
  const starter = JSON.parse(await readFile('rust-starters.json', 'utf8')).diretta.rust
  await command(p, 'FPGA: New Verilog Circuit')
  await p.getByLabel('Filename').fill('tick.v')
  await p.getByLabel('Filename').press('Enter')
  await p.locator('.tree').getByText('tick.v', { exact: true }).waitFor()
  await p.locator('.tree').getByText('weird.toml', { exact: true }).click()
  const flash = starter['weird.toml'].replace(
    '[env.prototype]\n',
    '[env.prototype]\nboot = "ag32-usb"\n',
  )
  const clocked = `
[env.prototype.fabric]
external_clock = { pin = "U0_RX", max_hz = 500000 }

[env.prototype.fabric.cores.tick]
source = "fabric/tick.v"
module = "tick"
outputs = { out = "IO18" }
`
  await source(p, starter['weird.toml'] + clocked, { paste: true })
  assert.match(await buildCircuit(p), /✓ Verified /)
  assert.ok(await button(p, 'Run…').isEnabled())
  await source(p, flash + clocked, { paste: true })
  assert.match(await buildCircuit(p), /✓ Verified /)
  assert.ok(await button(p, 'Flash…').isEnabled())

  await p.locator('.tree').getByText('weird.toml', { exact: true }).click()
  await source(p, `${flash}\n[env.prototype.fabric]\npll_input = "oscillator"\n`, { paste: true })
  await p.locator('.tree').getByText('main.rs', { exact: true }).click()
  await source(
    p,
    `#![no_std]
#![no_main]
use core::fmt::Write;
use weird_hal::chip::fcb::OscillatorTrim;
#[allow(dead_code)]
mod board { include!(concat!(env!("OUT_DIR"), "/board.rs")); }
#[weird_hal::entry]
fn main() -> ! {
    let mut usb = board::init().fabric.usb;
    let mut trim = OscillatorTrim::new(board::FABRIC_CLOCK_HZ);
    let mut last = 0;
    loop {
        usb.poll();
        if let Some(calibration) = trim.update(usb.frame()) { last = calibration; }
        if usb.is_open() && usb.read_byte().is_some() {
            let _ = writeln!(usb, "calibration {last}");
        }
    }
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! { loop {} }
`,
    { paste: true },
  )
  assert.match(await buildCircuit(p), /✓ Verified /)
  if (process.env.SAVE) {
    const { writeFileSync } = await import('node:fs')
    writeFileSync(process.env.SAVE + '/oscillator.elf', await artifact(p, 'ELF'))
    writeFileSync(process.env.SAVE + '/oscillator.fab', await artifact(p, 'FPGA circuit'))
  }
})

test('the waves show what a bus says', async (t) => {
  const p = await start(t)
  await circuit(p)
  await command(p, 'FPGA: New Verilog Circuit')
  await p.getByLabel('Filename').fill('bus_tb.v')
  await p.getByLabel('Filename').press('Enter')
  await p.locator('.tree').getByText('bus_tb.v', { exact: true }).waitFor()
  await source(
    p,
    `\`timescale 1ns/1ps
module bus_tb;
  reg tx = 1, scl = 1, sda = 1;
  integer i;
  task send(input [7:0] value);
    begin
      tx = 0; #8680;
      for (i = 0; i < 8; i = i + 1) begin tx = value[i]; #8680; end
      tx = 1; #8680;
    end
  endtask
  initial begin #20000 send("H"); send("i"); send("!"); #20000 $finish; end
endmodule
`,
    { paste: true },
  )
  await button(p, 'Simulate').click()
  await p
    .locator('.output')
    .getByText(/✓ Simulated /)
    .waitFor()
  const signals = p.getByRole('listbox')
  await signals.getByTitle('bus_tb.tx', { exact: true }).click()
  await p.getByRole('button', { name: 'Decode', exact: true }).click()
  const panel = p.getByRole('region', { name: 'Decoded bus' })
  assert.equal(await panel.getByLabel('Signal').inputValue(), 'bus_tb.tx')
  const read = () => panel.locator('.decode-items').innerText()
  assert.match(await read(), /^H\s+i\s+!$/)
  assert.equal(await panel.getByRole('status').innerText(), '3 words · 115,200 baud')

  // The bytes, the cursor and the row go together.
  await panel.getByRole('button', { name: 'i', exact: true }).click()
  const row = signals.getByTitle('UART on tx')
  assert.equal(await row.locator('code').innerText(), 'i')
  await signals.focus()
  await p.keyboard.press('ArrowRight')
  assert.equal(await row.locator('code').innerText(), '!')
  await p.getByLabel('Number format').selectOption('Hex')
  assert.equal(await row.locator('code').innerText(), '21')

  // A click in the waves leaves the keyboard to them.
  await p.getByLabel('Waves', { exact: true }).click({ position: { x: 200, y: 40 } })
  await p.keyboard.press('+')
  assert.ok(await p.getByTitle('Show everything (0)').isEnabled())

  await panel.getByLabel('Baud').fill('57600')
  await panel.getByLabel('Baud').press('Enter')
  await panel.getByText(/57,600 baud/).waitFor()
  await panel.getByLabel('Baud').fill('')
  await panel.getByLabel('Baud').press('Enter')
  await panel.getByText('3 words · 115,200 baud').waitFor()

  // The decoder stays for the next run, and reads the new waves.
  await p.locator('.tree').getByText('bus_tb.v', { exact: true }).click()
  await source(
    p,
    'module bus_tb;\n  reg tx = 1;\n  initial begin #90 tx = 0; #90 tx = 1; #900 $finish; end\nendmodule\n',
    { paste: true },
  )
  await button(p, 'Simulate').click()
  await signals.getByTitle('UART on tx').click()
  await panel.getByText('1 word').waitFor()
  assert.equal(await read(), 'ff')

  await panel.getByRole('button', { name: 'I2C', exact: true }).click()
  assert.match(await read(), /Nothing to read/)
  await panel.getByTitle('Remove this decoder').click()
  assert.equal(await panel.count(), 0)
  assert.equal(await signals.getByTitle(/ on /).count(), 0)
})

test('coverage shows what a testbench misses, live and in the terminal', async (t) => {
  const p = await start(t)
  await circuit(p)
  await command(p, 'FPGA: New Verilog Circuit')
  await p.getByLabel('Filename').fill('dial.v')
  await p.getByLabel('Filename').press('Enter')
  const dial = `module dial(input clk, input [1:0] mode, output reg [3:0] level = 0);
  always @(posedge clk)
    case (mode)
      2'd0: level <= 0;
      2'd1: level <= level + 1;
      default: begin
        if (level == 9) level <= 0;
        else level <= 9;
      end
    endcase
endmodule
`
  const bench = (mode) => `module dial_tb;
  reg clk = 0;
  reg [1:0] mode = 0;
  wire [3:0] level;
  dial dut (clk, mode, level);
  always #5 clk = !clk;
  initial begin
    #20 mode = 1;
    #40 mode = ${mode};
    #40 $display("Done");
    $finish;
  end
endmodule
`
  await source(p, dial, { paste: true })
  await button(p, 'Simulate').click()
  await p
    .locator('.output')
    .getByText(/✓ Simulated /)
    .waitFor()
  await p.locator('.tree').getByText('dial_tb.v', { exact: true }).click()
  await source(p, bench(0), { paste: true })
  await button(p, 'Simulate').click()
  await p.locator('.output').getByText('Done', { exact: true }).waitFor()

  // Of the block, three cases and both ways of the `if`, three ran.
  await button(p, 'Covered 50%').click()
  const list = p.getByRole('group', { name: 'Coverage' })
  assert.match(await list.innerText(), /Branches 50%/)
  const never = list.getByRole('region', { name: 'Never happened' }).getByRole('button')
  assert.deepEqual(await never.allInnerTexts(), ['default in case (mode) never came up\ndial.v:6'])
  const still = list.getByRole('region', { name: 'Never changed' }).getByRole('button')
  assert.deepEqual(await still.allInnerTexts(), [
    'mode[1] never changed\ndial.v:1',
    'level[3] never changed\ndial.v:1',
  ])
  await never.click()
  await p.locator('footer').getByText('Ln 6, Col 1').waitFor()
  await p.locator('.cover-mark.missed').getByText('never came up').waitFor()
  await p.waitForFunction(() => document.querySelectorAll('.cover-line.missed').length === 3)
  assert.equal(await p.locator('.cover-line.part').count(), 0)

  // The marks follow a new run.
  await p.locator('.tree').getByText('dial_tb.v', { exact: true }).click()
  await source(p, bench(2), { paste: true })
  await button(p, 'Covered 100%').waitFor()
  await p.locator('.tree').getByText('dial.v', { exact: true }).click()
  await p.waitForFunction(() => !document.querySelector('.cover-line.missed'))
  await button(p, 'Close coverage').click()
  await p.waitForFunction(() => !document.querySelector('.cover-line'))

  await terminal(p)
  await enter(p, 'weirdo sim --coverage')
  const run = await terminalOutput(p, 'Covered: ')
  assert.match(run, /Covered: lines 100% \(5 of 5\), branches 100% \(6 of 6\), signal bits/)
})

test('a circuit that is too slow shows its path, and a rule for it is proved', async (t) => {
  const p = await start(t)
  await circuit(p, /^Rust/)
  await command(p, 'FPGA: New Verilog Circuit')
  await p.getByLabel('Filename').fill('slow.v')
  await p.getByLabel('Filename').press('Enter')
  await p.locator('.tree').getByText('slow.v', { exact: true }).waitFor()
  await source(
    p,
    `module slow (
  input wire clk,
  output reg out = 0
);
  reg [1:0] phase = 0;
  reg [11:0] a = 0;
  reg [11:0] total = 0;
  always @(posedge clk) begin
    phase <= phase + 1;
    if (phase == 0) a <= {a[10:0], a[11] ~^ a[5] ^ a[3] ^ a[0]};
    if (phase == 2) total <= a * a;
    out <= total > 1000;
  end
endmodule
`,
    { paste: true },
  )
  const starter = JSON.parse(await readFile('rust-starters.json', 'utf8')).diretta.rust
  const manifest = starter['weird.toml'].replace(
    '[env.prototype]\n',
    '[env.prototype]\nboot = "ag32-usb"\n',
  )
  const cores = `
[env.prototype.fabric]
clock_mhz = 150

[env.prototype.fabric.cores.math]
source = "fabric/slow.v"
module = "slow"
outputs = { out = "IO7" }
`
  await p.locator('.tree').getByText('weird.toml', { exact: true }).click()
  await source(p, manifest + cores, { paste: true })
  await p.context().setOffline(false)
  const facts = (name) => p.getByRole('region', { name, exact: true })
  const text = await buildCircuit(p)
  assert.match(
    text,
    /fabric\/slow\.v:6: error: the circuit reaches [\d.]+ MHz, and has to run at 150 MHz\. Its slowest path, from math\.a\[\d+\] to math\.total\[\d+\]/,
  )
  assert.match(text, /Build stopped · The circuit is too slow for its clock/)
  await button(p, 'Circuit').click()
  const speed = facts('Speed')
  await speed.getByText(/Slowest path/).waitFor({ timeout: 60000 })
  assert.match(await speed.locator('.bad').innerText(), /up to [\d.]+ MHz/)

  // The product is only used two clocks after a changes.
  await speed.getByRole('button', { name: 'Give it more clocks' }).click()
  const rules = facts('Timing rules')
  await rules.getByText('✓ Proved').waitFor({ timeout: 60000 })
  await speed.getByText('A rule gives it 2 clocks.').waitFor()
  await rules.scrollIntoViewIfNeeded()
  if (process.env.S) await p.screenshot({ path: process.env.S + '/rules.png' })
  assert.equal(await speed.getByRole('button', { name: 'Give it more clocks' }).count(), 0)
  assert.match(await buildCircuit(p), /✓ Verified /)

  // Three would be too many.
  await p.locator('.tabs').getByRole('button', { name: 'Circuit', exact: true }).click()
  await rules.getByLabel('Clocks for math.a → math.total').selectOption('3')
  await rules.getByText('total uses a before 3 clocks are over').waitFor({ timeout: 60000 })
  await p
    .locator('.output')
    .getByText(/^Proof failed · /)
    .waitFor()
  await rules.scrollIntoViewIfNeeded()
  if (process.env.S) await p.screenshot({ path: process.env.S + '/rules-bad.png' })
  await rules.getByRole('button', { name: 'Show the waves' }).click()
  await p.locator('.tabs').getByRole('button', { name: 'math:total', exact: true }).waitFor()
  await p.locator('.waves').waitFor()
  if (process.env.S) await p.screenshot({ path: process.env.S + '/rules-waves.png' })
  await p.locator('.tabs').getByRole('button', { name: 'Circuit', exact: true }).click()
  await rules.getByRole('button', { name: 'Remove the rule for math.a → math.total' }).click()
  await rules.waitFor({ state: 'detached' })
  await p.locator('.tree').getByText('weird.toml', { exact: true }).click()
  assert.doesNotMatch(await p.locator('.monaco-editor').innerText(), /timing/)
})

test('a state machine is drawn, and follows the waves', async (t) => {
  const p = await start(t)
  await circuit(p)
  await command(p, 'FPGA: New Verilog Circuit')
  await p.getByLabel('Filename').fill('door.v')
  await p.getByLabel('Filename').press('Enter')
  const door = `module door(input clk, input rst, input button, output out);
  localparam CLOSED = 2'd0, OPENING = 2'd1, OPEN = 2'd2, CLOSING = 2'd3;
  reg [1:0] state = CLOSED;
  reg [3:0] timer = 0;
  wire arrived = timer == 9;
  assign out = state == OPENING || state == CLOSING;
  always @(posedge clk) begin
    timer <= out ? timer + 1 : 0;
    if (rst) state <= CLOSED;
    else case (state)
      CLOSED: if (button) state <= OPENING;
      OPENING: if (arrived) state <= OPEN;
      OPEN: if (button) state <= CLOSING;
      CLOSING: if (button) state <= OPENING;
        else if (arrived) state <= CLOSED;
    endcase
  end
endmodule
`
  const bench = `module door_tb;
  reg clk = 0, rst = 0, button = 0;
  wire out;
  door dut (clk, rst, button, out);
  always #5 clk = !clk;
  initial begin
    repeat (2) begin
      #20 button = 1;
      #10 button = 0;
      #150;
    end
    $finish;
  end
endmodule
`
  await p.context().setOffline(false)
  await source(p, door, { paste: true })
  await button(p, 'Simulate').click()
  await p
    .locator('.output')
    .getByText(/✓ Simulated /)
    .waitFor()
  await p.locator('.tree').getByText('door_tb.v', { exact: true }).click()
  await source(p, bench, { paste: true })
  await button(p, 'Simulate').click()
  await p.locator('.output').getByText('✓ Simulated').first().waitFor()
  await button(p, 'Circuit').click()
  await p.getByRole('tab', { name: 'States' }).click({ timeout: 120000 })
  const drawing = p.getByLabel('States of door.state')
  const state = (name) => drawing.getByRole('button', { name: 'State ' + name, exact: true })
  await state('CLOSED').waitFor()
  assert.equal(await drawing.getByRole('button', { name: /^State / }).count(), 4)
  assert.deepEqual(
    (
      await drawing
        .getByRole('button', { name: / to / })
        .evaluateAll((all) => all.map((one) => one.getAttribute('aria-label')))
    ).toSorted(),
    [
      'Any state to CLOSED when rst',
      'CLOSED to OPENING when button',
      'CLOSING to CLOSED when !button && arrived',
      'CLOSING to OPENING when button',
      'OPEN to CLOSING when button',
      'OPENING to OPEN when arrived',
    ],
  )
  const foot = p.locator('.schematic-part')
  // The testbench only opens and closes the door.
  await foot.getByText('This run made 4 of 6 moves.').waitFor()
  assert.equal(await drawing.locator('.move.never').count(), 2)
  await state('OPEN').click()
  await p.locator('.moment-why').getByText('OPEN', { exact: true }).waitFor()
  assert.equal(await state('OPEN').getAttribute('aria-current'), 'true')
  await foot.getByText('Entered 1 time in this run.').waitFor()
  await drawing.getByRole('button', { name: 'CLOSING to CLOSED' }).locator('text').click()
  assert.equal(await state('CLOSED').getAttribute('aria-current'), 'true')
  if (process.env.SHOT) await p.screenshot({ path: process.env.SHOT })
  await foot.getByRole('button', { name: 'fabric/door.v:15' }).click()
  await p.locator('footer').getByText('Ln 15,').waitFor()

  // Every view calls the states by their names.
  await p.locator('.line-value').getByText('CLOSED', { exact: true }).first().waitFor()
  await p.locator('.tabs').getByRole('button', { name: 'door_tb waves' }).click()
  if (process.env.SHOT) await p.screenshot({ path: process.env.SHOT.replace('.', '-waves.') })
  const format = p.getByLabel('Number format')
  const value = p.locator('.moment-why > code')
  assert.equal(await format.inputValue(), 'Name')
  assert.equal(await value.innerText(), 'CLOSED')
  await format.selectOption('Binary')
  assert.equal(await value.innerText(), '00')
})

test('VHDL has the errors, waves, states and proofs that Verilog has', async (t) => {
  const p = await start(t)
  await circuit(p)
  await command(p, 'FPGA: New VHDL Circuit')
  await p.getByLabel('Filename').fill('door')
  await p.getByLabel('Filename').press('Enter')
  await p.locator('.tree').getByText('door.vhd', { exact: true }).waitFor()
  await p.locator('footer').getByText('VHDL', { exact: true }).waitFor()
  await p.context().setOffline(false)
  const door = `library ieee;
use ieee.std_logic_1164.all;
use ieee.numeric_std.all;

entity door is
  port (
    clk, rst, button : in  std_logic;
    q                : out std_logic
  );
end entity;

architecture rtl of door is
  type state_t is (closed, opening, opened, closing);
  signal state   : state_t := closed;
  signal timer   : unsigned(3 downto 0) := (others => '0');
  signal arrived : boolean;
begin
  arrived <= timer = 9;
  q <= '1' when state = opening or state = closing else '0';

  process (clk)
  begin
    if rising_edge(clk) then
      if q = '1' and not arrived then timer <= timer + 1; else timer <= x"0"; end if;
      assert timer < 10;
      if rst = '1' then
        state <= closed;
      else
        case state is
          when closed  => if button = '1' then state <= opening; end if;
          when opening => if arrived then state <= opened; end if;
          when opened  => if button = '1' then state <= closing; end if;
          when closing =>
            if button = '1' then state <= opening;
            elsif arrived then state <= closed; end if;
        end case;
      end if;
    end if;
  end process;
end architecture;
`
  await source(p, door.replace('timer = 9;', 'timers = 9;'), { paste: true })
  await p.getByRole('button', { name: /^Problems/ }).click()
  const list = p.locator('.problems')
  await list.getByText(/timers/).waitFor()
  await list.getByText(/18:14/).waitFor()
  await source(p, door, { paste: true })
  await list.waitFor({ state: 'detached' })
  await p.getByRole('region', { name: 'Outline' }).getByTitle('signal arrived : boolean').click()
  await p.locator('footer').getByText('Ln 16,').waitFor()

  await button(p, 'Simulate').click()
  await p
    .locator('.output')
    .getByText(/✓ Simulated /)
    .waitFor()
  await p.locator('.tree').getByText('door_tb.vhd', { exact: true }).click()
  await source(
    p,
    `library ieee;
use ieee.std_logic_1164.all;

entity door_tb is
end entity;

architecture test of door_tb is
  signal clk, rst, button, q : std_logic := '0';
begin
  clk <= not clk after 5 ns;
  dut : entity work.door port map (clk, rst, button, q);

  process
  begin
    for press in 1 to 2 loop
      button <= '1' after 20 ns, '0' after 30 ns;
      wait for 180 ns;
    end loop;
    std.env.finish;
  end process;
end architecture;
`,
    { paste: true },
  )
  await button(p, 'Simulate').click()
  await p.locator('.output').getByText('✓ Simulated').first().waitFor()
  await button(p, 'Circuit').click()
  await p.getByRole('tab', { name: 'States' }).click({ timeout: 120000 })
  const drawing = p.getByLabel('States of door.state')
  const state = (name) => drawing.getByRole('button', { name: 'State ' + name, exact: true })
  await state('closed').waitFor()
  assert.equal(await drawing.getByRole('button', { name: /^State / }).count(), 4)
  await drawing
    .getByRole('button', { name: "closing to closed when button = '0' and arrived" })
    .waitFor()
  await p.locator('.schematic-part').getByText('This run made 4 of 6 moves.').waitFor()
  if (process.env.SHOT) await p.screenshot({ path: process.env.SHOT })
  await state('opened').click()
  await p.locator('.moment-why').getByText('opened', { exact: true }).waitFor()
  await p.locator('.tabs').getByTitle('fabric/door.vhd', { exact: true }).click()
  await p.locator('.line-value').getByText('opened', { exact: true }).first().waitFor()
  if (process.env.SHOT) await p.screenshot({ path: process.env.SHOT.replace('.', '-code.') })
  await p.locator('.tabs').getByRole('button', { name: 'door_tb waves' }).click()
  assert.equal(await p.getByLabel('Number format').inputValue(), 'Name')
  if (process.env.SHOT) await p.screenshot({ path: process.env.SHOT.replace('.', '-waves.') })

  await terminal(p)
  await enter(p, 'weirdo prove')
  await terminalOutput(p, 'fabric/door.vhd:25: proved in door')
  await enter(p, 'weirdo sim --coverage')
  await terminalOutput(p, 'Covered: lines')
  if (process.env.SHOT) await p.screenshot({ path: process.env.SHOT.replace('.', '-term.') })
})

test('the waves say whether the built circuit does the same', async (t) => {
  const p = await start(t)
  await circuit(p)
  await command(p, 'FPGA: New Verilog Circuit')
  await p.getByLabel('Filename').fill('alarm.v')
  await p.getByLabel('Filename').press('Enter')
  await p.locator('.tree').getByText('alarm.v', { exact: true }).waitFor()
  const design = (list) => `module alarm (input door, input muted, output reg ring);
  always @(${list}) ring = door & !muted;
endmodule
`
  await source(p, design('door'), { paste: true })
  await button(p, 'Simulate').click()
  await p
    .locator('.output')
    .getByText(/✓ Simulated /)
    .waitFor()
  await p.locator('.tree').getByText('alarm_tb.v', { exact: true }).click()
  const bench = `\`timescale 1ns / 1ns
module alarm_tb;
  reg door = 0, muted = 0;
  wire ring;
  alarm dut (.door(door), .muted(muted), .ring(ring));
  initial begin
    #100 door = 1;
    #100 muted = 1;
    #100 $finish;
  end
endmodule
`
  await source(p, bench, { paste: true })
  await button(p, 'Simulate').click()
  const signal = (path) => wave(p, path)
  await signal('alarm_tb.dut.ring').waitFor()

  await p.context().setOffline(false)
  await button(p, 'Check build').click()
  const compared = p.getByRole('status', { name: 'Comparison' })
  const differs = 'The built circuit differs at 200 ns: ring is 0, and 1 in the simulation'
  await compared.getByRole('button', { name: differs }).waitFor({ timeout: 180000 })
  assert.equal(await signal('built.ring').getAttribute('aria-selected'), 'true')
  assert.equal(await signal('built.ring').locator('code').innerText(), '0')
  assert.equal(await signal('alarm_tb.dut.ring').locator('code').innerText(), '1')

  // With the fix, both are the same.
  await p.locator('.tree').getByText('alarm.v', { exact: true }).click()
  await source(p, design('*'), { paste: true })
  await button(p, 'Simulate').click()
  await button(p, 'Check build').click()
  await compared
    .getByText('The built circuit does the same for all 300 ns')
    .waitFor({ timeout: 120000 })
  assert.equal(await signal('built.ring').count(), 0)

  await terminal(p)
  await enter(p, 'weirdo sim --built alarm')
  await terminalOutput(p, 'The built circuit does the same for all 300 ns')
})

test('a testbench in Python follows edits, and checks the built circuit', async (t) => {
  const p = await start(t)
  await circuit(p)
  await command(p, 'FPGA: New Verilog Circuit')
  await p.getByLabel('Filename').fill('steps.v')
  await p.getByLabel('Filename').press('Enter')
  await p.locator('.tree').getByText('steps.v', { exact: true }).waitFor()
  await source(
    p,
    `module steps (input clk, input up, output reg [3:0] at = 0);
  always @(posedge clk) at <= up ? at + 1 : at - 1;
endmodule
`,
    { paste: true },
  )
  await p.context().setOffline(false)
  await command(p, 'FPGA: New Python Testbench')
  await p.locator('.tree').getByText('steps_tb.py', { exact: true }).waitFor()
  await button(p, 'Simulate').click()
  const output = p.locator('.output')
  await output.getByText('✓ works · ').waitFor({ timeout: 60000 })
  await output.getByText(/✓ Simulated /).waitFor()
  const signal = (path) => wave(p, path)
  await signal('steps.at').first().waitFor()

  // A failed assertion is a problem at its line, and Live runs the fixed test.
  const bench = (at) => `import cocotb
from cocotb.clock import Clock
from cocotb.triggers import ClockCycles


@cocotb.test()
async def counts(dut):
    dut.up.value = 1
    Clock(dut.clk, 50, unit="ns").start()
    await ClockCycles(dut.clk, 6)
    assert dut.at.value == ${at}
`
  await p.locator('.tree').getByText('steps_tb.py', { exact: true }).click()
  await source(p, bench(4), { paste: true })
  await button(p, 'Simulate').click()
  await output.getByText('fabric/steps_tb.py:11: error: assert 5 == 4').waitFor()
  await output.getByText(/Simulation failed · /).waitFor()
  const bar = p.getByRole('group', { name: 'Moment' })
  await bar.getByText(/^Failed/).waitFor()
  await p.locator('.tree').getByText('steps_tb.py', { exact: true }).click()
  await source(p, bench(5), { paste: true })
  await bar.getByText(/^Passed in \d+ ms$/).waitFor()

  // The editor knows the circuit's signals.
  await p.keyboard.type('    dut.', { delay: 50 })
  await p.keyboard.press('Control+Space')
  await p.locator('.suggest-widget [aria-label="up, Field"]').waitFor()
  await bar.getByText(/^Failed/).waitFor()
  await source(p, bench(5), { paste: true })
  await bar.getByText(/^Passed in \d+ ms$/).waitFor()

  await p.getByText('steps_tb waves', { exact: true }).click()
  await button(p, 'Check build').click()
  const compared = p.getByRole('status', { name: 'Comparison' })
  await compared.getByText('The built circuit does the same for all ').waitFor({ timeout: 180000 })

  await terminal(p)
  await enter(p, 'weirdo sim steps --coverage')
  await terminalOutput(p, '✓ counts · 250 ns')
  await terminalOutput(p, 'Covered: ')
})

test('a testbench runs offline and shows its waves', async (t) => {
  const p = await start(t)
  await circuit(p)
  await command(p, 'FPGA: New Verilog Circuit')
  await p.getByLabel('Filename').fill('edges.v')
  await p.getByLabel('Filename').press('Enter')
  const guide = await readFile('../docs/src/content/docs/hal/verilog.md', 'utf8')
  const [verilog, initial] = guide
    .split('```verilog\n')
    .slice(1)
    .map((block) => block.split('```')[0])
  await source(p, verilog, { paste: true })
  const output = p.locator('.output')
  await button(p, 'Simulate').click()
  await output.getByText(/✓ Simulated /).waitFor()
  await p.locator('.tree').getByText('edges_tb.v', { exact: true }).waitFor()
  assert.match(await output.innerText(), /Done\n/)
  await p.getByLabel('Waves', { exact: true }).waitFor()
  await p.getByRole('listbox').getByRole('option').nth(7).waitFor()

  // The guide replaces the block that drives the inputs.
  const benchmark = testbench('fabric/edges.v', verilog).replace(
    /  initial begin[^]*?\n  end\n/,
    () => initial,
  )
  await p.locator('.tree').getByText('edges_tb.v', { exact: true }).click()
  await source(p, benchmark, { paste: true })
  await button(p, 'Simulate').click()
  await output.getByText('Counted three pulses').waitFor()
  const value = (path) => wave(p, path).locator('code').innerText()
  await p.getByLabel('Filter signals').fill('count')
  await wave(p, 'edges_tb.dut.count').click()
  assert.equal(await value('edges_tb.dut.count'), '0')
  for (let i = 0; i < 3; i++) await p.keyboard.press('ArrowRight')
  assert.equal(await value('edges_tb.dut.count'), '3')
  await p.getByLabel('Number format').selectOption('Unsigned')
  assert.equal(await value('edges_tb.dut.count'), '3')
  const canvas = p.getByLabel('Waves', { exact: true })
  const inked = () =>
    canvas.evaluate((c) => {
      const { data } = c.getContext('2d').getImageData(0, 0, c.width, c.height)
      return data.filter((v, i) => i % 4 === 3 && v).length
    })
  assert.ok((await inked()) > 2000)
  await p.getByTitle('Zoom in (+)').click()
  assert.ok(await p.getByTitle('Show everything (0)').isEnabled())
  await p.getByLabel('Filter signals').fill('meta')
  await wave(p, 'edges_tb.dut.meta').waitFor()
  assert.equal(await p.getByRole('listbox').getByRole('option').count(), 1)
  const [saved] = await Promise.all([
    p.waitForEvent('download'),
    p.getByTitle('Download the waves as VCD').click(),
  ])
  assert.equal(saved.suggestedFilename(), 'edges_tb.vcd')

  await p.locator('.tree').getByText('edges_tb.v', { exact: true }).click()
  await source(p, benchmark.replace('check(0, 3)', 'check(0, 4)'), { paste: true })
  await button(p, 'Simulate').click()
  await output.getByText(/^Simulation failed/).waitFor()
  await output.getByText(/fabric\/edges_tb\.v:\d+: error: register 0 is 3, expected 4/).waitFor()
  await p.locator('.tree').getByText('edges_tb.v', { exact: true }).click()
  await source(p, benchmark.replace('reg pulse = 0;', 'reg pulse = ;'), { paste: true })
  await button(p, 'Simulate').click()
  await output.getByText(/^Simulation stopped/).waitFor()
  await p.getByRole('button', { name: /^Problems/ }).click()
  await p
    .locator('.problems')
    .getByText(/syntax error/)
    .waitFor()
  // A clock that never ends can be stopped.
  await p.locator('.tree').getByText('edges_tb.v', { exact: true }).click()
  await source(p, 'module edges_tb;\n  initial while (1) ;\nendmodule\n', { paste: true })
  await button(p, 'Simulate').click()
  await button(p, 'Cancel').click()
  await output.getByText(/Simulation canceled/).waitFor()
  // Also while the same testbench already runs because of the edit.
  await p.locator('.tree').getByText('edges_tb.v', { exact: true }).click()
  await source(p, 'module edges_tb;\n  initial while (2) ;\nendmodule\n', { paste: true })
  await p.locator('.moment-live.running').waitFor()
  await button(p, 'Simulate').click()
  await button(p, 'Cancel').click()
  await output.getByText(/Simulation canceled/).waitFor()
})

test('Rust and Arduino read the registers of a Verilog circuit from the guide', async (t) => {
  const p = await start(t)
  const guide = await readFile('../docs/src/content/docs/hal/verilog.md', 'utf8')
  const first = await readFile('../docs/src/content/docs/hal/diretta.md', 'utf8')
  const block = (language, page = guide) => page.split('```' + language + '\n')[1].split('```')[0]
  const verilog = block('verilog')
  const add = async (section) => {
    await command(p, 'FPGA: New Verilog Circuit')
    await p.getByLabel('Filename').fill('edges.v')
    await p.getByLabel('Filename').press('Enter')
    await source(p, verilog, { paste: true })
    await p.locator('.tree').getByText('weird.toml', { exact: true }).click()
    await source(p, section, { paste: true })
  }
  await p.context().setOffline(false)
  await circuit(p, /^Rust/)
  await add(
    (await readFile('rust-starters.json', 'utf8').then(JSON.parse)).diretta.rust['weird.toml'] +
      block('toml', first) +
      block('toml'),
  )
  await p.locator('.tree').getByText('main.rs', { exact: true }).click()
  await source(
    p,
    `#![no_std]
#![no_main]
#[allow(dead_code)]
mod board { include!(concat!(env!("OUT_DIR"), "/board.rs")); }
#[weird_hal::entry]
fn main() -> ! {
${block('rust')}}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! { loop {} }
`,
    { paste: true },
  )
  const log = await buildCircuit(p)
  assert.match(log, /Circuit edges · registers at 0x60000000/)
  assert.match(log, /✓ Verified /)

  await circuit(p, /^Arduino/)
  const arduino = await readFile('../web/compiler/diretta/weird.toml', 'utf8')
  await add(arduino + '\n' + block('toml'))
  await p.locator('.tree').getByText('main.cpp', { exact: true }).click()
  await source(
    p,
    'auto edges = reinterpret_cast<volatile uint32_t *>(0x60000000);\nvoid setup() { edges[0] = 0; }\nvoid loop() { Serial.println(edges[0]); delay(500); }\n',
  )
  const second = await buildCircuit(p)
  assert.match(second, /Circuit edges · registers at 0x60000000/)
  assert.match(second, /✓ Verified /)
})

test('System follows the device on the welcome page and in Monaco until an override is chosen', async (t) => {
  const p = await start(t)
  const mode = p.getByLabel('Color mode')
  const editorTheme = async (dark) => {
    await p.waitForFunction(
      (expected) =>
        document.body.classList.contains('dark') === expected &&
        !!document.querySelector(expected ? '.monaco-editor.vs-dark' : '.monaco-editor.vs'),
      dark,
    )
  }
  await p.getByTitle('Settings', { exact: true }).click()
  assert.equal(await mode.inputValue(), 'system')
  assert.deepEqual(await mode.locator('option').allTextContents(), ['System', 'Light', 'Dark'])
  await p.emulateMedia({ colorScheme: 'dark' })
  await editorTheme(true)
  await p.emulateMedia({ colorScheme: 'light' })
  await editorTheme(false)
  await mode.selectOption('light')
  await p.emulateMedia({ colorScheme: 'dark' })
  await p.reload()
  await editorTheme(false)
  await p.keyboard.press('F1')
  await p.locator('.quick-open input').fill('>Color Mode: System')
  await p.keyboard.press('Enter')
  await editorTheme(true)
  await p.locator('.name').click()
  await button(p, 'Welcome').click()
  await p.locator('body.dark .welcome').waitFor()
  assert.equal(await mode.inputValue(), 'system')
  await p.emulateMedia({ colorScheme: 'light' })
  await p.locator('body:not(.dark) .welcome').waitFor()
  await mode.selectOption('dark')
  await p.reload()
  await p.locator('body.dark .welcome').waitFor()
  await mode.selectOption('system')
  await p.locator('body:not(.dark) .welcome').waitFor()
})

test('starter links open fresh drafts and editor settings survive reload', async (t) => {
  const p = await start(t)
  const original = p.url()
  await p.goto(new URL('/new/diretta/embassy', original).href)
  await p.getByText('Ready to build for Diretta').waitFor()
  await button(p, 'Diretta · Embassy').waitFor()
  assert.notEqual(p.url(), original)
  await p.getByTitle('Settings', { exact: true }).click()
  await p.getByLabel('Color mode').selectOption('dark')
  await p.getByLabel('Build shortcut').selectOption('k')
  await p.reload()
  await p.waitForSelector('.view-lines')
  await p.getByTitle('Settings', { exact: true }).click()
  assert.equal(await p.getByLabel('Color mode').inputValue(), 'dark')
  assert.equal(await p.getByLabel('Build shortcut').inputValue(), 'k')
  await p.goto(original)
  await p.getByText('Ready to build for Logica').waitFor()
})

test('starter choices, keyboard access and recent drafts work at phone width', async (t) => {
  const p = await start(t)
  const original = p.url()
  await p.setViewportSize({ width: 320, height: 660 })
  for (const selector of ['header', '.panels', 'footer']) {
    assert.ok(
      await p.locator(selector).evaluate((el) => el.scrollWidth <= el.clientWidth),
      selector,
    )
  }
  await p.locator('aside').waitFor({ state: 'hidden' })
  const toggle = p.getByTitle('Toggle explorer')
  await toggle.press('Enter')
  await p.locator('aside').waitFor()
  assert.equal(await toggle.getAttribute('aria-expanded'), 'true')
  assert.ok(await button(p, 'Explorer').evaluate((el) => el === document.activeElement))
  await p.getByTitle('Settings', { exact: true }).click()
  await p.getByLabel('Color mode').selectOption('dark')
  await p.keyboard.press('Escape')
  assert.equal(await toggle.getAttribute('aria-expanded'), 'false')
  assert.ok(await toggle.evaluate((el) => el === document.activeElement))
  await toggle.click()
  await button(p, 'Source Control').click()
  await button(p, 'Sign in to GitHub').waitFor()
  await p.getByTitle('Close side bar').click()
  await p.locator('.name').click()
  await button(p, 'Welcome').click()
  await p.locator('body.dark .recent').waitFor()
  const desktop = button(p, 'Get Weirdo for desktop')
  const downloads = process.env.VITE_DESKTOP_DOWNLOADS
  assert.equal(await desktop.count(), downloads ? 1 : 0)
  if (downloads) {
    const { version, ...links } = JSON.parse(downloads)
    await desktop.press('Enter')
    const panel = p.getByRole('region', { name: 'Desktop downloads' })
    await panel.getByText('Weirdo ' + version, { exact: true }).waitFor()
    const urls = await panel
      .locator('.installers a')
      .evaluateAll((items) => items.map((a) => a.href))
    assert.deepEqual(urls.sort(), Object.values(links).sort())
    assert.match(
      await panel.textContent(),
      version === '0.1.1' ? /Logica with Rust or Embassy/ : /all seven starters/,
    )
    assert.ok(await p.locator('.welcome').evaluate((el) => el.scrollWidth <= el.clientWidth))
    await desktop.click()
    assert.equal(await panel.count(), 0)
  }
  assert.equal(await p.locator('.starters button').count(), 7)
  assert.equal(await p.locator('.welcome').evaluate((el) => el.scrollWidth <= el.clientWidth), true)
  assert.equal(
    await p.locator('.recent a').first().getAttribute('href'),
    new URL(original).pathname,
  )
  await button(p, 'Logica Arduino').click()
  await p.locator('.name').getByText('logica-blink-2', { exact: true }).waitFor()
  assert.notEqual(p.url(), original)
  await p.goto(new URL('/new/logica/arduino', original).href)
  await p.locator('.name').getByText('logica-blink-3', { exact: true }).waitFor()
  await p.goto(original)
  await p.locator('.name').getByText('logica-blink', { exact: true }).waitFor()
})

test('desktop transfer keeps the current draft local and includes edited source', async (t) => {
  const p = await start(t)
  await source(p, 'void setup() {} void loop() {} // keep this edit')
  await p.locator('.name').click()
  const details = p.locator('.desktop-transfer')
  if (!process.env.VITE_DESKTOP_DOWNLOADS) {
    assert.equal(await details.count(), 0)
    return
  }
  await details.locator('summary').click()
  assert.match(await details.textContent(), /Import project ZIP/)
  assert.equal(
    (await details.textContent()).includes('On Windows, keep building this project in the browser'),
    JSON.parse(process.env.VITE_DESKTOP_DOWNLOADS).version === '0.1.1',
  )
  assert.equal(
    await details.locator('a').getAttribute('href'),
    'https://docs.weirdware.net/start/install/#desktop',
  )
  const { unzipSync, strFromU8 } = await import('fflate')
  const files = unzipSync(await artifact(p, 'Export ZIP'))
  assert.match(strFromU8(files['src/main.cpp']), /keep this edit/)
  assert.ok(files['weird.toml'])
  await p.reload()
  await p.locator('.name').click()
  const reopened = unzipSync(await artifact(p, 'Export ZIP'))
  assert.deepEqual(reopened['src/main.cpp'], files['src/main.cpp'])
})

test('an unsupported browser can build without being sent to a disabled upload button', async (t) => {
  const p = await start(t)
  await p.addInitScript(() => {
    Object.defineProperty(navigator, 'usb', { value: undefined, configurable: true })
    Object.defineProperty(navigator, 'serial', { value: undefined, configurable: true })
  })
  await p.reload()
  await p.waitForSelector('.view-lines')
  await build(p)
  await p.locator('.output [role=status]').filter({ hasText: 'Chrome or Edge' }).waitFor()
  if (process.env.VITE_DESKTOP_DOWNLOADS) {
    await p.locator('.output .desktop-link').waitFor()
    assert.ok((await artifact(p, 'Export project ZIP')).length)
  }
  assert.ok(await button(p, 'Flash…').isDisabled())
  assert.deepEqual(await p.evaluate(() => window.commands), [])
})

test('explorer renames, duplicates, deletes and restores source from its file menu', async (t) => {
  const p = await start(t)
  const tree = p.locator('.tree')
  const active = p.locator('.tabs .active')
  const row = (path) => tree.locator(`[data-path="${path}"]`)
  await p.getByTitle('New source file').click()
  await p.getByLabel('Filename').fill('pins.cpp')
  await p.getByLabel('Filename').press('Enter')
  await source(p, 'int led() { return 1; }')
  await row('src/pins.cpp').click({ button: 'right' })
  await p.getByRole('menuitem', { name: 'Rename…' }).click()
  await p.getByLabel('Filename').fill('main.cpp')
  await p.getByLabel('Filename').press('Enter')
  await tree.getByRole('alert').waitFor()
  await p.getByLabel('Filename').fill('led.cpp')
  await p.getByLabel('Filename').press('Enter')
  await active.filter({ hasText: 'led.cpp' }).waitFor()
  assert.equal(await row('src/pins.cpp').count(), 0)
  await row('src/led.cpp').click({ button: 'right' })
  await p.getByRole('menuitem', { name: 'Duplicate' }).click()
  await active.filter({ hasText: 'led_copy.cpp' }).waitFor()
  await row('src/led.cpp').focus()
  await p.keyboard.press('Delete')
  await row('src/led.cpp').waitFor({ state: 'detached' })
  await button(p, 'Undo').click()
  await active.filter({ hasText: 'led.cpp' }).waitFor()
  await p.locator('.view-lines').getByText('led').first().waitFor()
  // The entry point stays. Its menu shows the actions but does not allow them.
  await row('src/main.cpp').click({ button: 'right' })
  assert.ok(await p.getByRole('menuitem', { name: /Delete/ }).isDisabled())
  await p.keyboard.press('Escape')
  assert.equal(await p.getByRole('menu').count(), 0)
})

test('projects rename, delete and round trip through an exported ZIP', async (t) => {
  const { unzipSync, zipSync, strToU8 } = await import('fflate')
  const p = await start(t)
  await source(p, '// carried through the ZIP\nvoid setup() {} void loop() {}')
  await p.locator('.name').click()
  await button(p, 'Rename project').click()
  await p.getByRole('dialog').getByLabel('Name').fill('porch-light')
  await button(p, 'Rename').click()
  await p.locator('.name').filter({ hasText: 'porch-light' }).waitFor()
  await p.locator('.name').click()
  const zip = await artifact(p, 'Export ZIP')
  await p.keyboard.press('Escape')
  await p.keyboard.press('ControlOrMeta+s')
  await p.getByText('Draft saved in this browser.').waitFor()
  await p.locator('.name').click()
  await button(p, 'Welcome').click()
  await button(p, 'More actions for porch-light').click()
  await p.getByRole('menuitem', { name: 'Delete…' }).click()
  await button(p, 'Delete project').click()
  await p.locator('.recent').waitFor({ state: 'detached' })

  const upload = (name, buffer) =>
    p.getByLabel('Project ZIP').setInputFiles({ name, mimeType: 'application/zip', buffer })
  await upload('notes.zip', Buffer.from(zipSync({ 'notes.txt': strToU8('hello') })))
  await p.getByText('This ZIP has no weird.toml at the top of the project.').waitFor()
  // GitHub archives wrap the project in one folder and add files the browser cannot edit.
  const wrapped = Object.fromEntries(
    Object.entries({ ...unzipSync(zip), 'README.md': strToU8('# Notes') }).map(([k, v]) => [
      'porch-light-main/' + k,
      v,
    ]),
  )
  await upload('porch-light.zip', Buffer.from(zipSync(wrapped)))
  await p.locator('.name').filter({ hasText: 'porch-light' }).waitFor()
  await p.getByText('Skipped files the browser cannot edit: README.md').waitFor()
  await p.locator('.view-lines').getByText('carried through the ZIP').waitFor()
  assert.match(await build(p), /Verified /)
})

test('Rust projects import with the SDK of this browser, or update to it', async (t) => {
  const { unzipSync, zipSync, strToU8 } = await import('fflate')
  const p = await start(t)
  await p.locator('.name').click()
  await button(p, 'New Logica project').click()
  await p.getByRole('radio', { name: 'Rust', exact: true }).check()
  await button(p, 'Create').click()
  await p.locator('.tabs .active').filter({ hasText: 'main.rs' }).waitFor()
  await p.locator('.name').click()
  const zip = await artifact(p, 'Export ZIP')
  await p.locator('.name').click()
  await button(p, 'Welcome').click()
  const upload = (buffer) =>
    p
      .getByLabel('Project ZIP')
      .setInputFiles({ name: 'echo (1).zip', mimeType: 'application/zip', buffer })
  const files = unzipSync(zip)
  const old = Buffer.from(
    zipSync({
      ...files,
      'vendor/weird-hal/Cargo.toml': strToU8('[package]'),
      'src/main.rs': strToU8('// kept\n' + Buffer.from(files['src/main.rs'])),
    }),
  )
  await upload(old)
  await p.getByText(/another Rust SDK/).waitFor()
  await upload(zip)
  await p.locator('.name').getByText('echo', { exact: true }).waitFor()
  assert.match(await build(p), /Verified /)

  await p.locator('.name').click()
  await button(p, 'Welcome').click()
  await upload(old)
  await button(p, 'Update SDK').click()
  await p.locator('.view-lines').getByText('// kept').waitFor()
  assert.match(await build(p), /Verified /)
  await p.locator('.name').click()
  const updated = unzipSync(await artifact(p, 'Export ZIP'))
  for (const path of Object.keys(files))
    if (path.startsWith('vendor/')) assert.deepEqual(updated[path], files[path], path)
})

test('a Rust draft from an earlier release builds after its SDK is updated', async (t) => {
  const { unzipSync, zipSync, strToU8 } = await import('fflate')
  const p = await start(t)
  await p.locator('.name').click()
  await button(p, 'New Logica project').click()
  await p.getByRole('radio', { name: 'Rust', exact: true }).check()
  await button(p, 'Create').click()
  await p.locator('.tabs .active').filter({ hasText: 'main.rs' }).waitFor()
  await p.locator('.name').click()
  const vendored = (zip) =>
    Object.fromEntries(
      Object.entries(unzipSync(zip)).filter(([path]) => path.startsWith('vendor/')),
    )
  const sdk = vendored(await artifact(p, 'Export ZIP'))
  const manifest = 'vendor/weird-hal/Cargo.toml'
  const old = zipSync({ ...sdk, [manifest]: strToU8('[package]') })
  await p.evaluate(
    (bytes) =>
      new Promise((resolve, reject) => {
        const open = indexedDB.open('weirdware-ide')
        open.onerror = () => reject(open.error)
        open.onsuccess = () => {
          const tx = open.result.transaction('projects', 'readwrite')
          const projects = tx.objectStore('projects')
          projects.getAll().onsuccess = ({ target }) => {
            for (const ws of target.result)
              if (ws.sdk) projects.put({ ...ws, sdk: new Blob([Uint8Array.from(bytes)]) })
          }
          tx.oncomplete = () => {
            open.result.close()
            resolve()
          }
          tx.onerror = () => reject(tx.error)
        }
      }),
    [...old],
  )
  await p.reload()
  await p.locator('.tabs .active').filter({ hasText: 'main.rs' }).waitFor()
  const starters = JSON.parse(await readFile('rust-starters.json', 'utf8'))
  await source(p, '// kept\n' + starters.logica.rust['src/main.rs'], { paste: true })
  assert.match(await build(p), /Build stopped · This draft uses another Rust SDK/)
  await button(p, 'Update SDK').click()
  await p.getByText('Updated the Rust SDK. Build again.').waitFor()
  await p.locator('footer').getByText('Saved in browser', { exact: true }).waitFor()
  await p.reload()
  await p.locator('.view-lines').getByText('// kept').waitFor()
  assert.match(await build(p), /Verified /)
  await p.locator('.name').click()
  assert.deepEqual(vendored(await artifact(p, 'Export ZIP')), sdk)
})

test('comparisons, compiler links and definitions open the right source', async (t) => {
  const p = await start(t)
  await source(p, 'int led();\nvoid setup() { led(); }\nvoid loop() { broken(); }')
  await p.getByTitle('New source file').click()
  await p.getByLabel('Filename').fill('pins.cpp')
  await p.getByLabel('Filename').press('Enter')
  await source(p, '\nint led() { return 1; }')
  assert.match(await build(p), /Build stopped/)
  await p
    .locator('.output button')
    .filter({ hasText: /main\.cpp:3.*error/ })
    .click()
  await p.locator('.position').filter({ hasText: 'Ln 3, Col 15' }).waitFor()
  await p.locator('.squiggly-error').first().waitFor()
  await p.keyboard.press('Control+g')
  await p.getByRole('combobox').fill(':2:17')
  await p.keyboard.press('Enter')
  await p.locator('.position').filter({ hasText: 'Ln 2, Col 17' }).waitFor()
  await p.keyboard.press('F12')
  await p.locator('.tabs .active').filter({ hasText: 'pins.cpp' }).waitFor()
  await p.locator('.position').filter({ hasText: 'Ln 2, Col 5' }).waitFor()
  await p.keyboard.press('F1')
  await p.getByRole('combobox').fill('>local history')
  await p.keyboard.press('Enter')
  await p.locator('aside summary').last().click()
  await p.locator('.history-entry .change').filter({ hasText: 'main.cpp' }).last().click()
  await p.locator('.monaco-diff-editor').waitFor()
  await button(p, 'Open file').click()
  await p.locator('.tabs .active').filter({ hasText: 'main.cpp' }).waitFor()
  await p.getByTitle('Close comparison').click()
  assert.equal(await p.locator('.monaco-diff-editor').count(), 0)
})

test('shortcuts, regular expression search and editor preferences are discoverable', async (t) => {
  const p = await start(t)
  await p.getByTitle('Settings', { exact: true }).click()
  await p.getByLabel('Wrap long lines').check()
  await button(p, 'View all shortcuts').click()
  const dialog = p.getByRole('dialog', { name: 'Keyboard shortcuts' })
  await dialog.getByText('Build Project').waitFor()
  await p.keyboard.press('Escape')
  await dialog.waitFor({ state: 'detached' })
  await p.reload()
  await p.waitForSelector('.view-lines')
  await p.getByTitle('Settings', { exact: true }).click()
  assert.ok(await p.getByLabel('Wrap long lines').isChecked())
  await button(p, 'Search').click()
  await p.getByTitle('Use regular expression').click()
  await p.getByLabel('Search project').fill('void (setup')
  await p.getByText('Finish the regular expression to search.').waitFor()
  await p.getByLabel('Search project').fill('void (setup|loop)')
  await p.locator('.search-pane').getByText('2 matches in 1 file').waitFor()
  await p.keyboard.press('F1')
  await p.getByRole('combobox').fill('@setup')
  await p.keyboard.press('Enter')
  await p.locator('.position').filter({ hasText: 'Ln 8, Col 6' }).waitFor()
})
