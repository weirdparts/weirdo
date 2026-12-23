import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { test } from 'node:test';
import { crc32 } from 'node:zlib';
import { identify, upload, verifiedAsset } from '../index.js';

const base = new URL('../../docs/src/lessons/', import.meta.url);
const hashes = JSON.parse(await readFile(new URL('sha256.json', base)));
globalThis.fetch = async url => new Response(await readFile(url));
const asset = name => verifiedAsset(new URL(name, base), hashes[name]);

test('Diretta lessons contain the assigned application USB descriptor', async () => {
    const descriptor = Buffer.from('1201000202000040d0160116000101020001', 'hex');
    for (const name of ['1-ram', '2-ram', '1-flash', '2-flash', 'embassy', 'switch', 'micropython']) {
        const image = Buffer.from(await asset(name + '.bin'));
        assert.ok(image.includes(descriptor), name);
    }
});

// Independently check every byte against the loader wire format. Fragment
// replies as real serial drivers can do, including inside the CRC.
function loader(change = () => {}) {
    let next = 0;
    let queued = [];
    const requests = [];
    return {
        requests,
        async write(bytes) {
            assert.equal(queued.length, 0);
            const packet = Buffer.from(bytes);
            assert.equal(packet.toString('ascii', 0, 4), 'DUB1');
            assert.equal(packet.readUInt16LE(12), packet.length - 20);
            assert.equal(packet[15], 0);
            assert.equal(packet.readUInt32LE(packet.length - 4), crc32(packet.subarray(0, -4)));
            assert.equal(packet.readUInt32LE(4), next);
            const op = packet[14];
            requests.push({ op, data: packet.subarray(16, -4), offset: packet.readUInt32LE(8) });
            const ack = Buffer.alloc(20);
            ack.write('DUR1');
            ack.writeUInt32LE(next++, 4);
            ack.writeUInt32LE(0x40200001, 8);
            change(ack, op);
            ack.writeUInt32LE(crc32(ack.subarray(0, 16)), 16);
            queued = [ack.subarray(0, 2), ack.subarray(2, 19), ack.subarray(19)];
        },
        async read() { return queued.shift(); },
    };
}

for (const hz of [1, 2]) {
    for (const mode of ['ram', 'flash']) {
        test(`${hz} Hz ${mode} lesson sends two intact, independently checksummed images`, async () => {
            const program = Buffer.from(await asset(`${hz}-${mode}.bin`));
            const fabric = Buffer.from(await asset(`${hz}-blink.bin`));
            assert.equal(fabric.length, 99944);
            assert.ok(program.includes('Diretta\0'));
            const link = loader();
            const progress = [];
            await upload(link, { program, fabric, mode }, p => progress.push(p));
            const [hello, begin, ...packets] = link.requests;
            assert.deepEqual(hello, { op: 0, offset: 0, data: Buffer.alloc(0) });
            assert.equal(begin.op, mode === 'ram' ? 1 : 2);
            assert.equal(begin.offset, 0);
            assert.equal(begin.data.toString('ascii', 0, 4), 'DUP1');
            assert.equal(begin.data.length, 24);
            assert.deepEqual([4, 8, 12, 16, 20].map(i => begin.data.readUInt32LE(i)),
                [program.length, crc32(program), fabric.length, crc32(fabric), crc32(begin.data.subarray(0, 20))]);
            let offset = 0;
            for (const image of [program, fabric]) {
                for (let i = 0; i < image.length; i += 1024) {
                    const data = image.subarray(i, i + 1024);
                    assert.deepEqual(packets.shift(), { op: 3, data, offset });
                    offset += data.length;
                }
            }
            assert.deepEqual(packets, [{ op: 4, offset, data: Buffer.alloc(0) }]);
            assert.equal(progress[0], 0);
            assert.equal(progress.at(-1), 1);
        });
    }
}

for (const name of ['switch', 'embassy', 'micropython']) {
    test(`${name} installs the corresponding pair of flash images`, async () => {
        const program = await asset(name + '.bin');
        const fabric = await asset(name + (name === 'micropython' ? '-vm.bin' : '-lights.bin'));
        const link = loader();
        await upload(link, { program, fabric, mode: 'flash' });
        const [, begin, ...packets] = link.requests;
        assert.equal(begin.op, 2);
        assert.equal(begin.data.readUInt32LE(8), crc32(program));
        assert.equal(begin.data.readUInt32LE(16), crc32(fabric));
        assert.equal(packets.pop().op, 4);
        assert.deepEqual(Buffer.concat(packets.map(p => p.data)), Buffer.concat([program, fabric]));
    });
}

const tiny = { mode: 'ram', program: new Uint8Array(4), fabric: new Uint8Array() };
test('invalid layout, size or lesson digest fails before sending a packet', async () => {
    const link = loader();
    for (const image of [{ mode: 'other' }, { program: new Uint8Array(8196) },
        { program: new Uint8Array(3) }, { mode: 'flash', program: new Uint8Array(36868) },
        { fabric: new Uint8Array(99943) }]) {
        await assert.rejects(upload(link, { ...tiny, ...image }));
    }
    assert.equal(link.requests.length, 0);
    await assert.rejects(verifiedAsset(new URL('1-ram.bin', base), hashes['1-flash.bin']), /checksum/);
});

test('a different chip, stale sequence or wrong protocol never gets a write command', async () => {
    for (const index of [0, 4, 8, 12, 15]) {
        const link = loader(ack => { ack[index] ^= 1; });
        await assert.rejects(upload(link, { ...tiny, mode: 'flash' }), /Invalid response/);
        assert.deepEqual(link.requests.map(r => r.op), [0]);
    }
    const link = loader();
    const read = link.read;
    link.read = async () => {
        const part = await read();
        if (part.length === 1) part[0] ^= 1;
        return part;
    };
    await assert.rejects(identify(link), /Invalid response/);
});

test('an interrupted write and a failed final verification never report success', async () => {
    const link = loader();
    const read = link.read;
    link.read = () => {
        if (link.requests.length === 3) throw Error('unplugged');
        return read();
    };
    await assert.rejects(upload(link, tiny), /unplugged/);
    assert.deepEqual(link.requests.map(r => r.op), [0, 1, 3]);
    let fraction = 0;
    const refused = loader((ack, op) => { if (op === 4) ack[14] = 3; });
    await assert.rejects(upload(refused, tiny, progress => { fraction = progress; }), /verify/);
    assert.ok(fraction < 1);
});
