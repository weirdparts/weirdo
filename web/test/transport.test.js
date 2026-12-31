import assert from 'node:assert/strict';
import { test } from 'node:test';
import { capabilities, choosePort, enterLoader, returningPort } from '../index.js';

function browser(t, devices, secure = true) {
    for (const [name, value] of Object.entries({ navigator: devices, isSecureContext: secure })) {
        const original = Object.getOwnPropertyDescriptor(globalThis, name);
        Object.defineProperty(globalThis, name, { configurable: true, value });
        t.after(() => {
            if (original) Object.defineProperty(globalThis, name, original);
            else delete globalThis[name];
        });
    }
}

test('no chooser on an insecure origin', async t => {
    browser(t, { serial: { requestPort: assert.fail }, usb: { requestDevice: assert.fail } }, false);
    assert.deepEqual(capabilities(), { usb: false, serial: false });
    await assert.rejects(choosePort(), /browser/);
});

test('canceling the serial picker never opens a second chooser', async t => {
    browser(t, {
        serial: { requestPort: async options => {
            assert.deepEqual(options.filters, [{ usbVendorId: 0x16d0, usbProductId: 0x1601 }]);
            throw new DOMException('Cancelled', 'NotFoundError');
        } },
        usb: { requestDevice: assert.fail },
    });
    await assert.rejects(choosePort(), { name: 'NotFoundError' });
});

test('Logica reset never starts serial streams on the disappearing device', async t => {
    const calls = [];
    const port = {
        async open({ baudRate }) { calls.push(baudRate); },
        get readable() { assert.fail('unexpected reader'); },
        get writable() { assert.fail('unexpected writer'); },
        async close() {
            calls.push('close');
            throw new DOMException('Already disconnected', 'NetworkError');
        },
    };
    browser(t, { serial: { requestPort: async () => port } });
    const link = await choosePort();
    await link.touch1200();
    assert.deepEqual(calls, [1200, 'close']);
});

test('Web Serial touches the selected port, releases both locks and reopens at 115200', async t => {
    const calls = [];
    const port = new EventTarget();
    port.open = async ({ baudRate }) => {
        calls.push(baudRate);
        port.readable = new ReadableStream();
        port.writable = new WritableStream();
    };
    port.close = async () => {
        assert.ok(!port.readable.locked && !port.writable.locked);
        calls.push('closed');
    };
    port.setSignals = async ({ dataTerminalReady }) => calls.push(dataTerminalReady);
    browser(t, { serial: { requestPort: async () => port } });
    const link = await choosePort();
    await enterLoader(link);
    let disconnected = 0;
    link.watchDisconnect(() => disconnected++);
    port.dispatchEvent(new Event('disconnect'));
    await link.close();
    assert.deepEqual(calls, [1200, true, false, 'closed', 115200, 'closed']);
    assert.equal(disconnected, 1);
});

test('only a failed reopen after reset suggests choosing the new port', async () => {
    const unavailable = new DOMException('Port unavailable', 'NetworkError');
    const link = {
        async open(baud) { if (baud !== 1200) throw unavailable; },
        async dtr() {},
        async close() {},
    };
    await assert.rejects(enterLoader(link), { message: /switched USB ports/, cause: unavailable });
    await assert.rejects(enterLoader(link, { restart: false }), error => error === unavailable);
    link.open = async () => { throw unavailable; };
    await assert.rejects(enterLoader(link), error => error === unavailable);
});

test('WebUSB rejects retired Diretta names before opening the device', async () => {
    for (const product of ['Diretta App', 'Diretta Loader']) {
        await assert.rejects(enterLoader({ product, open: assert.fail }), /Select Diretta or Diretta Boot/);
    }
});

test('WebUSB finds the CDC interfaces and bulk endpoints without resetting a loader', async t => {
    const claimed = [];
    const device = {
        productName: 'diretta boot',
        open: async () => {},
        close: async () => {},
        configuration: { interfaces: [
            { interfaceNumber: 3, alternate: { interfaceClass: 2, interfaceSubclass: 2 } },
            { interfaceNumber: 4, alternate: { interfaceClass: 10, endpoints: [
                { type: 'bulk', direction: 'in', endpointNumber: 5 },
                { type: 'bulk', direction: 'out', endpointNumber: 6 },
            ] } },
        ] },
        claimInterface: async n => claimed.push(n),
        async controlTransferOut(setup, data) {
            assert.equal(setup.index, 3);
            assert.equal(setup.request, 0x20);
            assert.deepEqual([...data], [0, 0xc2, 1, 0, 0, 0, 8]);
            return { status: 'ok' };
        },
        async transferIn(n) {
            assert.equal(n, 5);
            return { status: 'ok', data: new DataView(Uint8Array.of(4, 5, 6).buffer, 1, 1) };
        },
        async transferOut(n, data) {
            assert.equal(n, 6);
            return { status: 'ok', bytesWritten: data.length - 1 };
        },
    };
    browser(t, { usb: { requestDevice: async ({ filters }) => {
        assert.deepEqual(filters, [{ vendorId: 0x16d0, productId: 0x1601 }]);
        return device;
    } } });
    const link = await choosePort();
    await enterLoader(link);
    assert.deepEqual(claimed, [3, 4]);
    assert.deepEqual([...await link.read()], [5]);
    await assert.rejects(link.write(Uint8Array.of(1, 2)), /Incomplete/);
    await link.close();
    device.productName = 'Other';
    await assert.rejects(enterLoader(await choosePort()), /Select Diretta/);
});

test('serial chooser only lists the requested product', async t => {
    const seen = [];
    browser(t, { serial: { requestPort: async ({ filters }) => { seen.push(filters); return {}; } } });
    for (const name of ['logica', 'diretta', 'aria']) await choosePort(name);
    assert.deepEqual(seen, [0x1600, 0x1601, 0x1602].map(usbProductId => [{ usbVendorId: 0x16d0, usbProductId }]));
    await assert.rejects(choosePort('unknown'), /supported board/);
});

test('after upload reuse only the original serial permission, including Logica', async t => {
    const selected = {};
    const other = {};
    let available = [other, selected];
    let picks = 0;
    browser(t, { serial: {
        requestPort: async () => { picks++; return selected; },
        getPorts: async () => available,
    } });
    const port = await choosePort('logica');
    assert.equal((await returningPort(port)).port, selected);
    available = [other];
    let checks = 0;
    assert.equal(await returningPort(port, () => ++checks === 1), undefined);
    assert.equal(picks, 1);
});

test('WebUSB follows the same serial number only into one Diretta application', async t => {
    for (const names of [['diretta boot', 'diretta'], ['Diretta Boot', 'Diretta']]) {
    const boot = { vendorId: 0x16d0, productId: 0x1601, serialNumber: 'A', productName: names[0] };
    const app = { ...boot, productName: names[1] };
    let devices = [boot, { ...app, serialNumber: 'B' }, app];
    browser(t, { usb: { requestDevice: async () => boot, getDevices: async () => devices } });
    const selected = await choosePort();
    assert.equal((await returningPort(selected)).device, app);
    devices.push({ ...app });
    let checks = 0;
    assert.equal(await returningPort(selected, () => ++checks < 2), undefined);
    }
});
