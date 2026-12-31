// Differential fixtures against the same native executable used for the SDK.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { resolve, join } from 'node:path'
import { mkdtempSync, readFileSync, writeFileSync, mkdirSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { gunzipSync } from 'node:zlib'
import { read, unpack } from '../src/fabric/wasi.ts'
import { simulate } from '../src/simulation/icarus.ts'
import { gather, matchBenches } from '../src/simulation/testbench.ts'

const executable = resolve(
  process.env.WEIRDO ??
    (process.env.CARGO_TARGET_DIR
      ? join(process.env.CARGO_TARGET_DIR, 'debug/weirdo')
      : '../target/debug/weirdo'),
)
const module = new WebAssembly.Module(readFileSync('weirdo-core.wasm'))
assert.deepEqual(WebAssembly.Module.imports(module), [])
const cli = new WebAssembly.Instance(module).exports
function call(input) {
  const bytes = Buffer.from(JSON.stringify(input))
  const ptr = cli.input(bytes.length)
  new Uint8Array(cli.memory.buffer, ptr, bytes.length).set(bytes)
  const size = cli.execute()
  return JSON.parse(Buffer.from(cli.memory.buffer, cli.output(), size).toString())
}
function desktop(args, cwd) {
  const run = spawnSync(executable, args, {
    cwd,
    encoding: 'utf-8',
    env: { ...process.env, NO_COLOR: '1' },
  })
  if (run.error) throw run.error
  return { status: run.status, text: run.stdout.trimEnd(), error: run.stderr.trimEnd() }
}
function fixture(t, target) {
  const cwd = mkdtempSync(join(tmpdir(), 'weirdo-cli-'))
  t.after(() => rmSync(cwd, { recursive: true, force: true }))
  const files = {}
  const write = (changes) => {
    for (const [path, value] of Object.entries(changes)) {
      mkdirSync(resolve(cwd, path, '..'), { recursive: true })
      writeFileSync(join(cwd, path), value)
      files[path] = value
    }
  }
  const base = readFileSync('../web/compiler/' + target + '/weird.toml', 'utf8')
  const path = 'boards/' + target + '.toml'
  write({
    'weird.toml': base,
    [path]: readFileSync('../web/compiler/' + target + '/' + path, 'utf8'),
    'src/main.cpp': 'void setup(){} void loop(){}',
  })
  const browser = (args, extra = {}) => call({ args, files, target, base, ...extra })
  function compare(args) {
    const result = desktop(args, cwd)
    const reply = browser(args)
    assert.deepEqual(
      reply,
      result.status === 0 ? { text: result.text } : { error: result.error },
      args.join(' '),
    )
  }
  return { cwd, files, write, browser, compare }
}
test('Wasm and desktop share the visible command tree, flags and diagnostics', (t) => {
  const { compare } = fixture(t, 'logica')
  function visit(node, path = []) {
    compare([...path, '--help'])
    for (const [name, child] of Object.entries(node.commands))
      if (name !== 'help') visit(child, [...path, name])
  }
  const catalog = call({ catalog: true })
  assert.ok(catalog.commands.fs.commands.put)
  assert.ok(!catalog.commands.chipdb && !catalog.commands.provision)
  visit(catalog)
  for (const args of [
    ['--version'],
    ['buid'],
    ['monitor', '--baud', 'not-a-number'],
    ['init', 'demo', '--board', 'diretta', '--custom'],
    ['flash', '--bin'],
    ['add', 'foo', '--git', 'foo', '--path', 'bar'],
  ])
    compare(args)
})
for (const target of ['logica', 'diretta']) {
  test(target + ' snapshot uses the native board resolver', (t) => {
    const { compare, browser, files } = fixture(t, target)
    compare(['board', 'config'])
    compare(['board', 'check', target])
    compare(['board', 'check', 'boards/' + target + '.toml'])
    files['boards/' + target + '.toml'] = 'bad'
    assert.ok(browser(['board', 'config']).error)
  })
}
test('shared PIOC compiler produces byte-identical listings, headers and binaries', (t) => {
  const { compare, write, cwd, browser } = fixture(t, 'logica')
  write({ 'src/led.asm': 'loop: BS SFR_PORT_IO, 0\n JMP loop\n' })
  write({
    'src/echo.rs':
      '#[pioc::program] mod echo { fn main() -> ! { loop { host::reply(host::recv()); } } }',
  })
  compare(['pioc', 'asm', 'src/echo.rs'])
  for (const format of ['c', 'rust', 'list'])
    compare(['pioc', 'asm', 'src/led.asm', '--format', format])
  const args = ['pioc', 'asm', 'src/led.asm', '--format', 'bin', '-o', 'led.bin']
  assert.equal(desktop(args, cwd).status, 0)
  const { bytes } = browser(args)
  assert.deepEqual(Buffer.from(bytes), readFileSync(join(cwd, 'led.bin')))
  assert.equal(
    browser(['pioc', 'disasm', 'led.bin'], { binary: { 'led.bin': bytes } }).text,
    desktop(['pioc', 'disasm', 'led.bin'], cwd).text,
  )
  assert.match(browser(['pioc', 'asm', '../secret.asm']).error, /outside/)
})
test('desktop accepts the browser lock offline, and metadata changes invalidate it', (t) => {
  const { browser, write, compare, files } = fixture(t, 'logica')
  const meta = 'libraries/Example/library.properties'
  write({
    [meta]: 'name=Example\nversion=1.2.3\n',
    'libraries/Example/src/Example.h': '#pragma once\n',
  })
  const added = browser(['add', 'Example', '--path', 'libraries/Example', '--offline'])
  assert.ok(added.changes, added.error)
  write(added.changes)
  compare(['tree', '--locked', '--offline'])
  assert.deepEqual(browser([], { inputs: true }).roots, ['libraries/Example'])
  files[meta] += 'author=changed\n'
  assert.match(browser(['sync', '--locked']).error, /Stale/)
  write(browser(['lock']).changes)
  assert.equal(browser(['tree']).text, 'Example 1.2.3 (editable path)')
  write(browser(['remove', 'Example']).changes)
  assert.deepEqual(browser([], { inputs: true }).roots, [])
})
test('Diretta application erase is scoped to the verified loader protocol', async (t) => {
  const { crc32 } = await import('node:zlib')
  const { browser } = fixture(t, 'diretta')
  const plan = browser(['erase', '--yes'])
  assert.equal(plan.action, 'erase')
  const packet = Buffer.from(plan.packet)
  assert.equal(packet.length, 20)
  assert.equal(packet.toString('ascii', 0, 4), 'DUB1')
  assert.equal(packet.readUInt32LE(4), 1)
  assert.equal(packet[14], 5)
  assert.equal(packet.readUInt32LE(16), crc32(packet.subarray(0, 16)))
  const response = Buffer.alloc(20)
  response.write('DUR1')
  response.writeUInt32LE(1, 4)
  const ack = () => {
    response.writeUInt32LE(crc32(response.subarray(0, 16)), 16)
    return call({ erase_response: [...response] })
  }
  assert.match(ack().error, /Wrong Diretta/)
  response.writeUInt32LE(0x40200001, 8)
  response[14] = 1
  assert.match(ack().error, /refused/)
  response[14] = 0
  assert.match(ack().text, /Erased/)
  response[19] ^= 1
  assert.ok(call({ erase_response: [...response] }).error)
  for (const args of [
    ['erase', '--all', '--yes'],
    ['erase'],
    ['--board', 'aria', 'erase', '--yes'],
    ['erase', '--yes', '--board', 'logica'],
  ])
    assert.ok(browser(args).error)
})
test('transitive Arduino libraries keep their exact versions in a desktop-readable graph', (t) => {
  const { browser, write, compare, files } = fixture(t, 'diretta')
  write({
    'libraries/Top/library.properties': 'name=Top\nversion=1.2.3\ndepends=Nested (=2.0.0)\n',
  })
  const args = ['add', 'Top', '--offline']
  const pending = browser(args)
  assert.equal(pending.action, 'fetch')
  assert.equal(pending.name, 'Nested')
  assert.equal(pending.version, '2.0.0')
  assert.equal(pending.offline, true)
  const path = 'libraries/Nested/library.properties'
  write({ [path]: 'name=Nested\nversion=2.0.0\n' })
  write(browser(args).changes)
  compare(['tree', '--locked', '--offline'])
  assert.deepEqual(browser([], { inputs: true }).roots, ['libraries/Nested', 'libraries/Top'])
  assert.ok(browser(['remove', 'Nested']).error)
  files[path] += 'depends=Top\n'
  assert.match(browser(['lock']).error, /cycle/)
  files[path] = 'name=Nested\nversion=3.0.0\n'
  assert.match(browser(['lock']).error, /requests Nested/)
})

test('Diretta Python uses the desktop project, profile and starter without granting a filesystem', (t) => {
  const { cwd, browser, write, compare, files } = fixture(t, 'diretta')
  const args = ['init', 'blink', '--board', 'diretta', '--runtime', 'micropython']
  assert.equal(desktop(args, cwd).status, 0)
  assert.deepEqual(browser(args), {
    action: 'init',
    name: 'blink',
    target: 'diretta',
    runtime: 'micropython',
  })
  const base = readFileSync('../web/compiler/micropython/weird.toml', 'utf8')
  const sketch = readFileSync('../crates/weirdo/src/templates/diretta.py', 'utf8')
  write({ 'weird.toml': base, 'src/main.py': sketch })
  for (const path of ['weird.toml', 'boards/diretta.toml', 'src/main.py'])
    assert.equal(readFileSync(join(cwd, 'blink', path), 'utf8'), files[path])
  compare(['board', 'config'])
  assert.deepEqual(browser([], { validate: true, base }).diagnostics, [])
  assert.equal(browser(['sync', '--offline', '--locked'], { base }).action, 'sync')
  assert.match(browser(['fs', 'ls']).error, /frozen/)
  assert.match(browser(['deploy']).error, /frozen/)
  assert.ok(browser(['add', 'Blink'], { base }).error)
})

test('Rust and Embassy starters share native profiles and enforce the correct upload modes', (t) => {
  for (const target of ['logica', 'diretta'])
    for (const runtime of ['rust', 'embassy']) {
      const { cwd, write, browser, compare } = fixture(t, target)
      const args = ['init', 'blink', '--board', target, '--runtime', runtime]
      assert.equal(desktop(args, cwd).status, 0)
      assert.deepEqual(browser(args), { action: 'init', name: 'blink', target, runtime })
      const base = readFileSync(join(cwd, 'blink', 'weird.toml'), 'utf8')
      write({ 'weird.toml': '# draft notes\n' + base })
      assert.deepEqual(browser([], { validate: true, base }).diagnostics, [])
      compare(['board', 'config'])
      compare(['board', 'linker'])
      for (const action of ['build', 'sync'])
        assert.deepEqual(browser([action], { base }), { action })
      const ram = target === 'diretta' && runtime === 'rust'
      const action = ram ? 'run' : 'flash'
      assert.deepEqual(browser([action], { base }), { action })
      assert.ok(browser([ram ? 'flash' : 'run'], { base }).error)
      assert.deepEqual(browser([], { base, inputs: true }), { action: 'inputs', roots: [] })
      assert.match(browser(['lock'], { base }).error, /Cargo dependencies/)
      if (ram) {
        const flash = base.replace('[env.prototype]', '[env.prototype]\nboot = "ag32-usb"')
        write({ 'weird.toml': flash })
        const report = browser([], { validate: true, base })
        assert.deepEqual(report.diagnostics, [])
        assert.equal(report.rustFlash, true)
        compare(['board', 'config'])
        compare(['board', 'linker'])
        assert.deepEqual(browser(['flash'], { base }), { action: 'flash' })
        assert.ok(browser(['run'], { base }).error)
        write({ 'weird.toml': flash.replace('ag32-usb', 'ag32-usb-packed') })
        assert.ok(browser([], { validate: true, base }).diagnostics.length)
      }
    }
  const { browser } = fixture(t, 'logica')
  assert.ok(browser(['init', 'bad', '--board', 'logica', '--runtime', 'micropython']).error)
})

test('browser validates resolved board and active environment rather than TOML spelling', (t) => {
  for (const target of ['logica', 'diretta']) {
    const { browser, files, compare, write } = fixture(t, target)
    const path = 'boards/' + target + '.toml'
    const project = files['weird.toml'].replaceAll('prototype', 'lab').replace('features = []', '')
    const board = '# personal notes\n' + files[path].replace('115200', '115_200')
    write({ 'weird.toml': project + '\n[env.backup]\nextends = "lab"\n', [path]: board })
    const check = () => browser([], { validate: true })
    const { pins, ...report } = check()
    assert.deepEqual(pins?.names.at(0), target === 'logica' ? ['PA0', null] : undefined)
    assert.deepEqual(report, {
      environment: 'lab',
      rules: [],
      rustFlash: false,
      wrongBoard: false,
      live: false,
      pioc: target === 'logica' ? false : null,
      capture: null,
      diagnostics: [],
    })
    assert.equal(browser(['--env', 'lab', 'build']).action, 'build')
    assert.match(browser(['--env', 'backup', 'build']).error, /default_env/)
    compare(['board', 'config'])
    files[path] = board.replace('115_200', '9600')
    const [issue] = check().diagnostics
    assert.equal(issue.path, path)
    assert.equal(issue.line, board.split('\n').findIndex((line) => line.startsWith('baud')) + 1)
    assert.match(issue.message, /console.baud/)
    for (const args of [
      ['build'],
      ['flash'],
      ['flash', 'test.elf'],
      ['run', 'test.elf'],
      ['erase', '--yes'],
      ['sync'],
    ])
      assert.match(browser(args).error, /console.baud/)
    assert.match(browser([], { inputs: true }).error, /console.baud/)
    files[path] = board
    files['weird.toml'] = project + '\n[env.lab.board_overrides.console]\nbaud = 38400\n'
    assert.match(check().diagnostics[0].message, /board_overrides.console.baud/)
    files['weird.toml'] = project.replace('source_dir = "src"', 'source_dir = "other"')
    assert.match(check().diagnostics[0].message, /source_dir/)
    files['weird.toml'] = project.replace('version =', 'typo =')
    assert.equal(check().diagnostics[0].line, 5)
    files['weird.toml'] = project.replace('version =', 'version = [')
    assert.equal(check().diagnostics[0].path, 'weird.toml')
    assert.ok(browser(['--help']).text)
  }
})

test('library updates keep hand-edited settings, comments and other environments', (t) => {
  const { browser, files, compare, write } = fixture(t, 'logica')
  const project =
    '# local wiring\n' +
    files['weird.toml'].replaceAll('prototype', 'lab') +
    '\n[env.other]\nextends = "lab"\n# leave this comment\n'
  write({
    'weird.toml': project,
    'libraries/Blink/library.properties': 'name=Blink\nversion=1.2.3\n',
  })
  const add = browser(['add', 'Blink', '--path', 'libraries/Blink'])
  assert.ok(add.changes, add.error)
  write(add.changes)
  assert.ok(files['weird.toml'].includes('# local wiring'))
  assert.ok(files['weird.toml'].includes('# leave this comment'))
  assert.ok(files['weird.lock'].includes('env.lab'))
  compare(['tree', '--locked', '--offline'])
  assert.deepEqual(browser([], { validate: true }).diagnostics, [])
  write(browser(['remove', 'Blink']).changes)
  assert.match(files['weird.toml'], /\[env.other\]/)
  assert.deepEqual(browser([], { inputs: true }).roots, [])
})

test('an edited flash layout, USB identity or circuit cannot use a stale browser image', (t) => {
  for (const target of ['logica', 'diretta']) {
    const { browser, files } = fixture(t, target)
    const path = 'boards/' + target + '.toml'
    const project = files['weird.toml']
    if (target === 'logica') {
      // Older projects capitalize the product name.
      const current = files[path]
      files[path] = current.replace('product = "logica"', 'product = "Logica"')
      assert.notEqual(files[path], current)
      assert.deepEqual(browser([], { validate: true }).diagnostics, [])
      files[path] = current
    }
    const edits =
      target === 'logica'
        ? [
            ['weird.toml', project.replace('61440', '57344'), 'flash.application.size'],
            [path, files[path].replace('product = "logica"', 'product = "Other"'), 'usb.product'],
          ]
        : [
            ['weird.toml', project.replace('IO18', 'IO2'), 'is not a fabric pin'],
            ['weird.toml', project.replace('ag32-usb', 'ag32-usb-sram'), 'boot'],
          ]
    for (const [file, edit, key] of edits) {
      const before = files[file]
      assert.notEqual(edit, before)
      files[file] = edit
      const issues = browser([], { validate: true }).diagnostics
      assert.ok(
        issues.some((d) => d.path === file && d.message.includes(key)),
        JSON.stringify(issues),
      )
      assert.ok(browser(['flash', 'old.elf']).error)
      files[file] = before
      assert.deepEqual(browser([], { validate: true }).diagnostics, [])
    }
  }
})

test('weirdo sim runs the same files as the browser, with the same output', (t) => {
  const { cwd, files, write } = fixture(t, 'diretta')
  write({
    'fabric/box.sv': `\`include "sizes.svh"
module box import box_pkg::*; (input logic clk, output word_t out);
  word_t rom [0:\`DEPTH-1];
  initial $readmemh("fabric/rom.hex", rom);
  part #(.N(2)) inner (.clk, .at(out[1:0]));
  assign out = rom[inner.count];
  one: assert property (@(posedge clk) out == 8'h0a |=> out == 8'h1b) else $error("lost");
  assert property (@(posedge clk) out[*2] |=> out);
  always_comb assert (out < 8'h3e);
endmodule
`,
    'fabric/sizes.svh': '`ifndef SIZES\n`define SIZES\n`define DEPTH 4\n`endif\n',
    'fabric/rom.hex': '0a 1b 2c 3d\n',
    // The first package needs the second.
    'fabric/lib/a_pkg.sv': 'package box_pkg;\n  typedef base_pkg::word_t word_t;\nendpackage\n',
    'fabric/lib/z_pkg.sv':
      'package base_pkg;\n  typedef logic [7:0] word_t;\n  localparam box = 1;\nendpackage\n',
    'fabric/lib/part.v': `module part #(parameter N = 1) (input clk, input [N-1:0] at);
  reg [N-1:0] count = 0;
  wire bit = at[0];
  always @(posedge clk) count <= count + 1'b1;
endmodule
`,
    'fabric/other.v': 'module other; mistake',
    'fabric/box_tb.sv': `module box_tb;
  logic clk = 0;
  logic [7:0] out;
  box dut (.*);
  always #5 clk = !clk;
  initial begin
    repeat (2) @(negedge clk);
    if (out !== 8'h2c) $error("out is %h", out);
    $display("out %h", out);
    $finish;
  end
endmodule
`,
  })
  const pack = unpack(gunzipSync(readFileSync('../toolchains/icarus/icarus.pack')))
  const tools = Object.fromEntries(
    ['ivlpp', 'ivl', 'vvp'].map((name) => [
      name,
      new WebAssembly.Module(read(pack, name + '.wasm')),
    ]),
  )
  const browser = (bench) => {
    const lines = []
    const plain = call({ assertions: files })
    for (const { path, line, message } of plain.problems)
      lines.push(`${path}:${line}: warning: ${message}`)
    const { stopped } = simulate(tools, gather(plain.files, bench), (line) => lines.push(line))
    return { stopped, text: lines.join('\n') }
  }
  for (const name of [[], ['box'], ['fabric/box.sv'], ['fabric/box_tb.sv']]) {
    const run = desktop(['sim', ...name], cwd)
    assert.equal(run.status, 0, run.text + run.error)
    assert.match(run.text, /^out 2c$/m)
    const [bench] = matchBenches(Object.keys(files), name[0])
    assert.deepEqual(browser(bench), { stopped: undefined, text: run.text })
  }
  const waves = desktop(['sim', 'box', '--waves'], cwd)
  assert.match(waves.error, /Wrote target\/weirdo\/sim\/box_tb\.vcd/)
  assert.match(readFileSync(join(cwd, 'target/weirdo/sim/box_tb.vcd'), 'utf8'), /\$var .* count /)

  write({
    'fabric/rom.hex': '1 2 3 4\n',
    'fabric/bad_tb.v': 'module bad_tb;\n  logic x;\nendmodule',
  })
  const run = desktop(['sim'], cwd)
  assert.equal(run.status, 1)
  assert.match(run.text, /^fabric\/box_tb\.sv:8: error: out is 03$/m)
  write({ 'fabric/rom.hex': '0a 77 2c 3d\n' })
  const wrong = desktop(['sim', 'box'], cwd)
  assert.match(wrong.text, /^fabric\/box\.sv:7: error: lost$/m)
  assert.match(wrong.text, /^fabric\/box\.sv:9: error: this assertion failed$/m)
  assert.deepEqual(browser(matchBenches(Object.keys(files), 'box')[0]).text, wrong.text)
  assert.match(run.error, /1 of 2 testbenches failed: fabric\/box_tb\.sv$/m)
  assert.match(desktop(['sim', 'other'], cwd).error, /no testbench other/)
  assert.throws(() => matchBenches(Object.keys(files), 'other'), /No testbench other/)
})
