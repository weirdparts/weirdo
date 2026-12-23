import { claimLoader, command, identifyChip, requestLoader } from './wch.js';

async function inspect(device, wasm) {
    const id = await identifyChip(device);
    if (id[0] !== 0x56 || id[1] !== 0x23) {
        throw new Error('Expected Chiare’s CH32X035G8U6. No flash was changed.');
    }
    const config = await command(device, Uint8Array.of(0xa7, 2, 0, 0x1f, 0));
    new Uint8Array(wasm.memory.buffer, wasm.FRAME.value, 60).set(config);
    const mask = wasm.chiare_config(config.length);
    if (mask === -2) throw new Error('Flash protection is enabled. No flash was changed.');
    if (mask < 0) throw new Error('Invalid chip identity or configuration. No flash was changed.');
    return { mask, uid: config.slice(18, 26), options: config.slice(2, 14) };
}

async function flash(device, wasm, identity, image, progress) {
    const count = image instanceof Uint8Array && wasm.chiare_chunks(image.length);
    if (!count) throw new Error('Invalid Chiare application size.');
    new Uint8Array(wasm.memory.buffer, wasm.PROGRAM.value, image.length).set(image);
    const { mask, uid } = await inspect(device, wasm);
    if (!identity.uid.every((b, i) => uid[i] === b)) throw new Error('Chiare changed. Reconnect first.');
    const pages = Math.max(8, Math.ceil(image.length / 1024));
    const erased = await command(device, Uint8Array.of(0xa4, 4, 0, pages, 0, 0, 0));
    if (erased[0] !== 0) throw new Error('Chiare rejected the erase command.');
    for (const verify of [false, true]) {
        const seed = new Uint8Array(33);
        seed.set([0xa3, 30]);
        const result = await command(device, seed);
        if (result[0] !== ((mask * 8 + 0x56) & 255)) throw new Error('Invalid WCH session response.');
        for (let i = 0; i < count + (verify ? 0 : 1); ++i) {
            const size = wasm.chiare_packet(image.length, i, verify, mask);
            if (!size) throw new Error('Invalid Chiare packet.');
            const frame = new Uint8Array(wasm.memory.buffer, wasm.FRAME.value, size);
            const reply = await command(device, frame.slice());
            if (reply[0] !== 0) throw new Error(verify ? 'Verification failed.' : 'Programming failed.');
            progress((i + 1 + (verify ? count + 1 : 0)) / (2 * count + 1));
        }
    }
    // Some ROM versions disconnect before replying. Never repeat the write.
    try {
        const reply = await command(device, Uint8Array.of(0xa2, 1, 0, 1));
        return { resetAcknowledged: reply[0] === 0 };
    } catch {
        return { resetAcknowledged: false };
    }
}

// Chrome requires a user gesture for the loader picker. Start it before
// touching the selected sketch's serial port so the ROM window isn't spent
// waiting for a second click. Never guess which previously paired port to use.
// Capture exactly the chosen device. Identification alone never writes flash.
// Each connection permits at most one attempt, even after a partial failure.
export async function openChiare(protocol, { restartFrom } = {}) {
    if (restartFrom && !restartFrom.touch1200) {
        throw new Error('Select Chiare using Web Serial or use BOOT.');
    }
    const [device, wasm] = await Promise.all([
        requestLoader(),
        protocol(),
        restartFrom?.touch1200(),
    ]);
    let used = false;
    let offline;
    let closed = false;
    async function close() {
        if (closed) return;
        closed = true;
        used = true;
        if (offline) navigator.usb.removeEventListener('disconnect', offline);
        await device.close().catch(() => {});
    }
    try {
        await claimLoader(device);
        const identity = await inspect(device, wasm);
        return {
            close,
            options: identity.options,
            async erase(sectors) {
                if (used || sectors !== 62) throw new Error('Invalid Chiare erase session.');
                used = true;
                try {
                    const current = await inspect(device, wasm);
                    if (!identity.uid.every((b, i) => b === current.uid[i])) {
                        throw new Error('Chiare changed. No erase was sent.');
                    }
                    const reply = await command(device, Uint8Array.of(0xa4, 4, 0, sectors, 0, 0, 0));
                    if (reply[0] !== 0) throw new Error('Chiare rejected the erase command.');
                    // Reset may disconnect before the ROM can acknowledge it.
                    await command(device, Uint8Array.of(0xa2, 1, 0, 1)).catch(() => {});
                } finally {
                    await close();
                }
            },
            watchDisconnect(fn) {
                offline = event => { if (event.device === device) fn(); };
                navigator.usb.addEventListener('disconnect', offline);
            },
            async upload(image, progress = () => {}) {
                if (used) throw new Error('Reconnect Chiare before uploading.');
                used = true;
                try {
                    return await flash(device, wasm, identity, image, progress);
                } finally {
                    await close();
                }
            },
        };
    } catch (error) {
        await close();
        throw error;
    }
}
