// WCH ROM loaders share a USB identity. Check the chip before any
// part-specific command, even when the picker shows just one device.
const vendors = [0x1a86, 0x4348];
const productId = 0x55e0;
const filters = vendors.map(vendorId => ({ vendorId, productId }));

async function transfer(device, request) {
    const written = await device.transferOut(2, request);
    if (written.status !== 'ok' || written.bytesWritten !== request.length) {
        throw new Error('Incomplete USB write. Reconnect the board.');
    }
    const { status, data } = await device.transferIn(2, 64);
    if (status !== 'ok' || !data || data.byteLength < 4 || data.byteLength > 64
        || data.getUint8(0) !== request[0] || data.getUint8(1) !== 0
        || data.getUint16(2, true) !== data.byteLength - 4) {
        throw new Error('Unexpected WCH loader response. Check the board and reconnect.');
    }
    return new Uint8Array(data.buffer, data.byteOffset + 4, data.byteLength - 4);
}

export async function command(device, request) {
    let timer;
    try {
        return await Promise.race([
            transfer(device, request),
            new Promise((_, reject) => {
                timer = setTimeout(() => reject(new Error('The WCH loader stopped responding. Reconnect in BOOT mode.')), 8000);
            }),
        ]);
    } finally {
        clearTimeout(timer);
    }
}

export function requestLoader() {
    return navigator.usb.requestDevice({ filters });
}

export async function claimLoader(device) {
    if (!vendors.includes(device.vendorId) || device.productId !== productId) {
        throw new Error('Choose the WCH USB loader.');
    }
    await device.open();
    if (device.configuration?.configurationValue !== 1) await device.selectConfiguration(1);
    await device.claimInterface(0);
}

export async function identifyChip(device) {
    const id = await command(device, Uint8Array.of(0xa1, 18, 0, 0, 0,
        ...new TextEncoder().encode('MCU ISP & WCH.CN')));
    if (id.length !== 2) throw new Error('Invalid WCH chip ID.');
    return id;
}

// Identification only. No serial reset, configuration read or upload session.
export async function identifyAria() {
    const device = await requestLoader();
    try {
        await claimLoader(device);
        const [chip, family] = await identifyChip(device);
        if (chip !== 0x72 || family !== 0x13) {
            throw new Error('Expected a CH572. Check the board and select its USB loader.');
        }
        return 'CH572';
    } finally {
        await device.close().catch(() => {});
    }
}
