import { openChiare } from './chiare.js';

export { identifyAria } from './wch.js';
export const chooseChiare = (options) => openChiare(protocol, options);

// One isolated WASM instance per transfer. No board traffic on module import.
export { capabilities, choosePort, enterLoader, returningPort } from './transport.js';

let compiled;
async function protocol() {
    if (!compiled) {
        const response = await fetch(new URL('./weirdo.wasm', import.meta.url));
        if (!response.ok) throw new Error('Could not download the Weirdo upload library.');
        compiled = await WebAssembly.compile(await response.arrayBuffer());
    }
    return (await WebAssembly.instantiate(compiled)).exports;
}

export async function verifiedAsset(url, sha256) {
    const response = await fetch(url);
    if (!response.ok) throw new Error('Could not download the lesson. Check your connection.');
    const bytes = await response.arrayBuffer();
    const hash = new Uint8Array(await crypto.subtle.digest('SHA-256', bytes));
    const hex = Array.from(hash, b => b.toString(16).padStart(2, '0')).join('');
    if (hex !== sha256) throw new Error('Lesson checksum mismatch. Reload the page before uploading.');
    return new Uint8Array(bytes);
}

// The loader sends one fixed-length acknowledgement after each request.
// An echo from an application, a stale response or another chip is an error.
async function exchange(wasm, link, seq, lengths) {
    const size = wasm.request(seq, ...lengths);
    if (!size) throw new Error('Invalid Diretta packet.');
    const bytes = new Uint8Array(wasm.memory.buffer, wasm.FRAME.value, size);
    await link.write(bytes.slice());
    const response = bytes.subarray(0, wasm.response_size());
    for (let pos = 0; pos < response.length;) {
        const chunk = await link.read();
        if (!chunk?.length || pos + chunk.length > response.length) {
            throw new Error('Unexpected response. Select Diretta Boot.');
        }
        response.set(chunk, pos);
        pos += chunk.length;
    }
    const status = wasm.acknowledge(seq);
    if (status !== 0) {
        throw new Error(({
            1: 'The loader rejected this program.',
            2: 'Diretta could not write its memory.',
            3: 'Diretta could not verify the program. Upload it again.',
        })[status] ?? 'Invalid response. Check that you selected Diretta Boot.');
    }
}

async function send(wasm, link, seq, lengths) {
    let timer;
    try {
        // Never retry a write on timeout. The caller closes the transport
        // to cancel any outstanding read, including after a lost FINISH.
        await Promise.race([
            exchange(wasm, link, seq, lengths),
            new Promise((_, reject) => {
                timer = setTimeout(() => reject(new Error(seq === 0
                    ? 'No response from Diretta Boot.'
                    : 'Upload timed out. Reconnect Diretta and try again.')), seq === 0 ? 2500 : 12000);
            }),
        ]);
    } finally {
        clearTimeout(timer);
    }
}

export async function identify(link) {
    await send(await protocol(), link, 0, [0, 0, false]);
}

// Only use images built for the requested layout. The browser tutorial
// supplies checked, prebuilt assets, never user-provided file paths.
export async function upload(link, { program, fabric, mode }, progress = () => {}) {
    if (!(program instanceof Uint8Array) || !(fabric instanceof Uint8Array)
        || !['ram', 'flash'].includes(mode)) throw new Error('Invalid Diretta image.');
    const wasm = await protocol();
    const lengths = [program.length, fabric.length, mode === 'flash'];
    const end = wasm.finish_seq(...lengths);
    if (!end) throw new Error('Image does not fit the selected Diretta layout.');
    const memory = new Uint8Array(wasm.memory.buffer);
    memory.set(program, wasm.PROGRAM.value);
    memory.set(fabric, wasm.FABRIC.value);
    for (let seq = 0; seq <= end; seq++) {
        await send(wasm, link, seq, lengths);
        progress(seq / end);
    }
}
