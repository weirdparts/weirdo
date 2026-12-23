import assert from 'node:assert/strict';
import { test } from 'node:test';
import { readFile } from 'node:fs/promises';
import { chooseChiare, identifyAria, verifiedAsset } from '../index.js';

globalThis.fetch = async url => new Response(await readFile(url));
const base = new URL('../../docs/src/lessons/', import.meta.url);
const hashes = JSON.parse(await readFile(new URL('sha256.json', base)));
const image = await verifiedAsset(new URL('chiare.bin', base), hashes['chiare.bin']);

// Decode transfers independently of the WASM encoder. Synthetic UID words
// 1 + 2 + 3 = 6, with a byte sum of 12.
function emulate(t, change = () => {}) {
    const requests = [];
    const config = [31, 0, 165, 90, 231, 24, 0, 255, 0, 255, 255, 255, 255, 255,
        0, 2, 9, 0, 1, 0, 2, 0, 3, 0, 6, 0];
    let packet;
    let closed = false;
    const device = {
        vendorId: 0x1a86, productId: 0x55e0,
        async open() { closed = false; },
        async selectConfiguration(n) { assert.equal(n, 1); },
        async claimInterface(n) { assert.equal(n, 0); },
        async close() { closed = true; },
        async transferOut(ep, bytes) {
            assert.equal(ep, 2);
            assert.ok(!closed);
            packet = Buffer.from(bytes);
            assert.ok(packet.length <= 64);
            assert.equal(packet.readUInt16LE(1), packet.length - 3);
            requests.push(packet);
            return { status: 'ok', bytesWritten: bytes.length };
        },
        async transferIn(ep, size) {
            assert.equal(ep, 2);
            assert.equal(size, 64);
            const op = packet[0];
            const data = {
                0xa1: [0x56, 0x23], 0xa2: [0, 0], 0xa3: [182, 0], 0xa4: [0, 0],
                0xa5: [0, 0], 0xa6: [0, 0], 0xa7: config,
            }[op];
            const reply = Uint8Array.of(op, 0, data.length, 0, ...data);
            change(op, reply, requests);
            return { status: 'ok', data: new DataView(reply.buffer) };
        },
    };
    const usb = new EventTarget();
    usb.requestDevice = async ({ filters }) => {
        assert.deepEqual(filters.map(f => [f.vendorId, f.productId]), [[0x1a86, 0x55e0], [0x4348, 0x55e0]]);
        return device;
    };
    const old = Object.getOwnPropertyDescriptor(navigator, 'usb');
    Object.defineProperty(navigator, 'usb', { configurable: true, value: usb });
    t.after(() => old ? Object.defineProperty(navigator, 'usb', old) : delete navigator.usb);
    return { requests, closed: () => closed, ops: () => requests.map(b => b[0]) };
}

test('canceling Aria identification never opens another paired loader', async t => {
    const rom = emulate(t);
    navigator.usb.requestDevice = async () => { throw new DOMException('Canceled', 'NotFoundError'); };
    navigator.usb.getDevices = assert.fail;
    await assert.rejects(identifyAria(), { name: 'NotFoundError' });
    assert.deepEqual(rom.ops(), []);
});

test('Aria sends only IDENTIFY and closes without reading configuration', async t => {
    const rom = emulate(t, (_, r) => r.set([0x72, 0x13], 4));
    assert.equal(await identifyAria(), 'CH572');
    assert.deepEqual(rom.requests, [Buffer.from('a1120000004d4355204953502026205743482e434e', 'hex')]);
    assert.ok(rom.closed());
});

for (const [reason, change] of [
    ['Chiare', () => {}],
    ['CH570', (_, r) => r.set([0x70, 0x13], 4)],
    ['same part byte in another family', (_, r) => r.set([0x72, 0x21], 4)],
    ['failed status', (_, r) => r.set([1, 2, 0, 0x72, 0x13], 1)],
    ['wrong command', (_, r) => r.set([0xa7, 0, 2, 0, 0x72, 0x13])],
    ['bad length', (_, r) => r.set([3, 0, 0x72, 0x13], 2)],
]) {
    test('Aria rejects ' + reason + ' and releases the device', async t => {
        const rom = emulate(t, change);
        await assert.rejects(identifyAria());
        assert.deepEqual(rom.ops(), [0xa1]);
        assert.ok(rom.closed());
    });
}

test('Chiare refuses Aria before requesting configuration', async t => {
    const rom = emulate(t, (_, r) => r.set([0x72, 0x13], 4));
    await assert.rejects(chooseChiare(), /CH32X035G8U6/);
    assert.deepEqual(rom.ops(), [0xa1]);
    assert.ok(rom.closed());
});

test('Chiare connection is read-only, including cancellation', async t => {
    const rom = emulate(t);
    const session = await chooseChiare();
    await session.close();
    await assert.rejects(session.upload(image), /Reconnect/);
    assert.deepEqual(rom.ops(), [0xa1, 0xa7]);
    assert.equal(rom.requests[0].toString('ascii', 5), 'MCU ISP & WCH.CN');
    assert.ok(rom.closed());
});

test('the WCH chooser opens before the 1200-baud reset, with no flash writes', async t => {
    const rom = emulate(t);
    const calls = [];
    const select = navigator.usb.requestDevice;
    const { promise, resolve } = Promise.withResolvers();
    navigator.usb.requestDevice = options => {
        calls.push('picker');
        return promise.then(() => select(options));
    };
    const restartFrom = { async touch1200() { calls.push(1200); resolve(); } };
    const session = await chooseChiare({ restartFrom });
    assert.deepEqual(calls, ['picker', 1200]);
    assert.deepEqual(rom.ops(), [0xa1, 0xa7]);
    await session.close();
});

test('a failed serial reset never commands a loader', async t => {
    const rom = emulate(t);
    const restartFrom = {
        async touch1200() { throw new DOMException('Port busy', 'NetworkError'); },
    };
    await assert.rejects(chooseChiare({ restartFrom }), { name: 'NetworkError' });
    assert.deepEqual(rom.ops(), []);
});

test('canceling the loader chooser never falls back to another paired device', async t => {
    const rom = emulate(t);
    navigator.usb.requestDevice = async () => { throw new DOMException('Canceled', 'NotFoundError'); };
    navigator.usb.getDevices = assert.fail;
    const restartFrom = { async touch1200() {} };
    await assert.rejects(chooseChiare({ restartFrom }), { name: 'NotFoundError' });
    assert.deepEqual(rom.ops(), []);
});

test('a WebUSB-only port requires manual BOOT', async t => {
    const rom = emulate(t);
    navigator.usb.requestDevice = assert.fail;
    const restartFrom = { product: 'Diretta', open: assert.fail, close: assert.fail };
    await assert.rejects(chooseChiare({ restartFrom }), /Select Chiare/);
    assert.deepEqual(rom.ops(), []);
});

for (const [reason, change] of [
    ['another package', (op, r) => { if (op === 0xa1) r[4] = 0x51; }],
    ['wrong command', (_, r) => r[0]++],
    ['truncated reply', (_, r) => r[2]++],
    ['bad status', (_, r) => r[1]++],
    ['broken UID', (op, r) => { if (op === 0xa7) r[22]++; }],
    ['changed identity', (op, r, sent) => { if (op === 0xa7 && sent.length > 2) { r[22]++; r[28]++; } }],
    ['read protection', (op, r) => { if (op === 0xa7) r[6] = 0; }],
    ['write protection', (op, r) => { if (op === 0xa7) r[14] = 0; }],
]) {
    test('Chiare refuses ' + reason + ' before erase', async t => {
        const rom = emulate(t, change);
        await assert.rejects(async () => (await chooseChiare()).upload(image));
        assert.ok(rom.closed());
        assert.ok(rom.ops().every(op => op === 0xa1 || op === 0xa7));
    });
}

test('Chiare never erases beyond the application partition', async t => {
    const rom = emulate(t);
    for (const size of [0, 61441]) {
        await assert.rejects((await chooseChiare()).upload(new Uint8Array(size)), /size/);
    }
    assert.ok(!rom.ops().includes(0xa4));
});

for (const program of [image, Uint8Array.of(1, 2, 3), new Uint8Array(28672), new Uint8Array(61440)]) {
    test('Chiare programs and verifies ' + program.length + ' bytes', async t => {
        const rom = emulate(t);
        const progress = [];
        const session = await chooseChiare();
        assert.ok((await session.upload(program, v => progress.push(v))).resetAcknowledged);
        assert.ok(rom.closed());
        assert.equal(progress.at(-1), 1);
        const n = Math.ceil(program.length / 56);
        assert.deepEqual(rom.ops(), [0xa1, 0xa7, 0xa1, 0xa7, 0xa4, 0xa3,
            ...Array(n + 1).fill(0xa5), 0xa3, ...Array(n).fill(0xa6), 0xa2]);
        assert.equal(rom.requests[4].readUInt32LE(3), Math.max(8, Math.ceil(program.length / 1024)));
        const expected = Buffer.alloc(Math.ceil(program.length / 8) * 8, 255);
        expected.set(program);
        for (const op of [0xa5, 0xa6]) {
            let offset = 0;
            for (const frame of rom.requests.filter(p => p[0] === op)) {
                assert.equal(frame.readUInt32LE(3), offset);
                assert.equal(frame.length, 8 + Math.min(56, expected.length - offset));
                for (const byte of frame.subarray(8)) {
                    assert.equal(byte ^ (offset % 8 === 7 ? 98 : 12), expected[offset++]);
                }
            }
            assert.equal(offset, expected.length);
        }
    });
}

for (const op of [0xa3, 0xa4, 0xa5, 0xa6]) {
    test('no reset or retry after failure at ' + op.toString(16), async t => {
        const rom = emulate(t, (cmd, r) => { if (cmd === op) r[4]++; });
        const session = await chooseChiare();
        await assert.rejects(session.upload(image));
        await assert.rejects(session.upload(image), /Reconnect/);
        assert.equal(rom.ops().at(-1), op);
        assert.equal(rom.ops().filter(cmd => cmd === op).length, 1);
        assert.ok(rom.closed());
    });
}

test('lost reset acknowledgement is separate from verified flash', async t => {
    const rom = emulate(t, op => { if (op === 0xa2) throw new Error('USB disconnected'); });
    const session = await chooseChiare();
    assert.equal((await session.upload(image)).resetAcknowledged, false);
    assert.equal(rom.ops().at(-2), 0xa6);
    assert.ok(rom.closed());
});
