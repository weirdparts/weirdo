// Application firmware only. WCH's immutable ROM has its own filter.
const vendorId = 0x16d0;
const productIds = new Map([['logica', 0x1600], ['diretta', 0x1601], ['aria', 0x1602]]);
const delay = ms => new Promise(resolve => setTimeout(resolve, ms));

// Older firmware capitalizes the name.
const productName = device => device.productName?.toLowerCase();

export function capabilities() {
    const secure = globalThis.isSecureContext === true;
    return {
        serial: secure && !!navigator.serial?.requestPort,
        usb: secure && !!navigator.usb?.requestDevice,
    };
}

class SerialPort {
    constructor(port) {
        this.port = port;
    }
    watchDisconnect(fn) {
        this.offline = fn;
        this.port.addEventListener('disconnect', fn, { once: true });
    }
    async open(baudRate = 115200) {
        await this.port.open({ baudRate });
        this.reader = this.port.readable.getReader();
        this.writer = this.port.writable.getWriter();
    }
    // Logica resets as soon as SET_LINE_CODING completes. Don't start
    // streams on an interface that may have disappeared by the next task.
    async touch1200() {
        await this.port.open({ baudRate: 1200 });
        await this.port.close().catch(() => {});
    }
    async dtr(value) {
        await this.port.setSignals({ dataTerminalReady: value });
    }
    async read() {
        const { value, done } = await this.reader.read();
        if (done) throw new Error('Serial port closed.');
        return value;
    }
    async write(data) {
        await this.writer.write(data);
    }
    async close() {
        if (this.offline) this.port.removeEventListener('disconnect', this.offline);
        const { reader, writer } = this;
        this.reader = this.writer = null;
        await Promise.allSettled([reader?.cancel(), writer?.abort()]);
        reader?.releaseLock();
        writer?.releaseLock();
        await this.port.close().catch(() => {});
    }
}

function check(result) {
    if (result.status !== 'ok') throw new Error('USB transfer failed. Reconnect the board.');
    return result;
}

// CDC ACM over WebUSB for hosts where no system driver owns the interfaces.
class UsbPort {
    constructor(device) {
        this.device = device;
        this.product = productName(device);
    }
    watchDisconnect(fn) {
        this.offline = event => { if (event.device === this.device) fn(); };
        navigator.usb.addEventListener('disconnect', this.offline);
    }
    async open(baudRate = 115200) {
        const d = this.device;
        await d.open();
        if (!d.configuration) await d.selectConfiguration(1);
        const interfaces = d.configuration.interfaces;
        const control = interfaces.find(i => i.alternate.interfaceClass === 2
            && i.alternate.interfaceSubclass === 2);
        const data = interfaces.find(i => i.alternate.interfaceClass === 10);
        const endpoint = direction => data?.alternate.endpoints.find(e =>
            e.type === 'bulk' && e.direction === direction)?.endpointNumber;
        this.input = endpoint('in');
        this.output = endpoint('out');
        if (!control || !this.input || !this.output) throw new Error('Choose a USB serial device.');
        this.control = control.interfaceNumber;
        await d.claimInterface(this.control);
        await d.claimInterface(data.interfaceNumber);
        const coding = new Uint8Array([0, 0, 0, 0, 0, 0, 8]);
        new DataView(coding.buffer).setUint32(0, baudRate, true);
        await this.command(0x20, 0, coding);
    }
    async command(request, value, data = new Uint8Array()) {
        check(await this.device.controlTransferOut({
            requestType: 'class', recipient: 'interface', index: this.control, request, value,
        }, data));
    }
    dtr(value) {
        return this.command(0x22, Number(value));
    }
    async read() {
        const { data } = check(await this.device.transferIn(this.input, 64));
        return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
    }
    async write(bytes) {
        const result = check(await this.device.transferOut(this.output, bytes));
        if (result.bytesWritten !== bytes.length) throw new Error('Incomplete USB write.');
    }
    async close() {
        if (this.offline) navigator.usb.removeEventListener('disconnect', this.offline);
        await this.device.close().catch(() => {});
    }
}

// Reuse only the user's original permission. VID/PID alone identifies a
// board model, not an individual unit. Never prompt or reset from this path.
async function authorizedPort(selected) {
    if (selected instanceof SerialPort && navigator.serial?.getPorts) {
        const ports = await navigator.serial.getPorts();
        if (ports.includes(selected.port) && selected.port.connected !== false) {
            return new SerialPort(selected.port);
        }
    } else if (selected instanceof UsbPort && navigator.usb?.getDevices) {
        const d = selected.device;
        const matches = (await navigator.usb.getDevices()).filter(candidate =>
            candidate.vendorId === d.vendorId && candidate.productId === d.productId &&
            productName(candidate) === 'diretta' &&
            (candidate === d || (d.serialNumber && candidate.serialNumber === d.serialNumber)));
        if (matches.length === 1) return new UsbPort(matches[0]);
    }
}

// A successful upload resets USB. Give the application time to enumerate.
// A denied permission or changed port is a manual reconnect, not a failed upload.
export async function returningPort(selected, active = () => true) {
    if (!selected) return;
    for (const ms of [750, 250, 400, 600, 1000]) {
        await delay(ms);
        if (!active()) return;
        try {
            const port = await authorizedPort(selected);
            if (port && active()) return port;
        } catch {
            return;
        }
    }
}

// Call directly from a click. Never silently switch to another board.
export async function choosePort(board = 'diretta') {
    const productId = productIds.get(board);
    if (productId === undefined) throw new Error('Select a supported board.');
    const { serial, usb } = capabilities();
    if (serial) {
        return new SerialPort(await navigator.serial.requestPort({
            filters: [{ usbVendorId: vendorId, usbProductId: productId }],
        }));
    }
    if (usb) return new UsbPort(await navigator.usb.requestDevice({ filters: [{ vendorId, productId }] }));
    throw new Error('This browser cannot open the board. Use the terminal instructions below.');
}

// Web Serial does not expose the product string. A 1200-baud open/close
// leaves a waiting Diretta loader alone. A running application re-enumerates.
export async function enterLoader(link, { restart = true } = {}) {
    if (link.product && !['diretta', 'diretta boot'].includes(link.product)) {
        throw new Error('Select Diretta or Diretta Boot.');
    }
    const reset = restart && link.product !== 'diretta boot';
    if (reset) {
        try {
            await link.open(1200);
            await link.dtr(true);
            await delay(50);
            // Re-enumeration can interrupt this final control transfer.
            await link.dtr(false).catch(() => {});
        } finally {
            await link.close();
        }
        await delay(650);
    }
    try {
        await link.open();
    } catch (error) {
        // The loader may have a new port even at the same physical USB
        // address. A fresh picker needs another user gesture.
        if (reset && error.name === 'NetworkError') {
            throw new Error('Diretta may have switched USB ports after reset.', { cause: error });
        }
        throw error;
    }
}
