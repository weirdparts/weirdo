import { capabilities, chooseChiare, choosePort, enterLoader, identify, upload, verifiedAsset } from '../../../web/index.js';
import hashes from '../lessons/sha256.json';

const assets = import.meta.glob('../lessons/*.bin', { eager: true, query: '?url', import: 'default' });
const lesson = name => verifiedAsset(assets['../lessons/' + name], hashes[name]);

class BoardLab extends HTMLElement {
    connectedCallback() {
        const { serial, usb } = capabilities();
        const example = this.dataset.lesson;
        const python = example === 'micropython';
        const blink = example === 'blink';
        const diretta = this.dataset.board === 'diretta';
        if (!serial && !usb) return;
        this.hidden = false;
        const get = selector => this.querySelector(selector);
        const field = key => get('[data-' + key + ']');
        const chiare = !diretta && !this.hasAttribute('data-keyboard');
        if (chiare && !serial) {
            field('auto').hidden = true;
            get('details').open = true;
        }
        if (chiare && !usb) {
            field('upload').hidden = true;
            field('setup').textContent = 'Installing the lesson needs WebUSB. Use Chrome or Edge on desktop, or follow the terminal instructions below.';
            field('message').textContent = 'If the lesson is already installed, open serial and choose Chiare.';
        }
        const message = field('message');
        const initial = message.textContent;
        const meter = get('progress');
        const abort = new AbortController();
        const listen = (target, event, fn) => target?.addEventListener(event, fn, { signal: abort.signal });
        const click = (key, fn) => listen(field(key), 'click', fn);
        let link;
        let mode = 'idle';
        let busy = false;
        let reconnect = false;

        function render(text) {
            if (text) message.textContent = text;
            field('state').textContent = busy ? 'Working…' : {
                idle: 'Disconnected', selected: 'Port selected', loader: 'Loader ready', monitor: 'Serial open',
            }[mode];
            field('state').toggleAttribute('data-online', mode !== 'idle');
            field('monitor').textContent = mode === 'monitor' ? 'Close serial' : 'Open serial';
            field('terminal').hidden = mode !== 'monitor';
            for (const control of get('.panel').querySelectorAll('button, input, select')) {
                control.disabled = busy;
            }
            if (diretta || chiare) {
                field('connect').hidden = mode === 'loader';
                if (diretta) {
                    field('connect').textContent = reconnect ? 'Choose loader' : 'Connect Diretta';
                    if (blink) field('run').hidden = mode !== 'loader';
                } else {
                    field('connect').hidden ||= !serial;
                    field('connect').textContent = mode === 'selected' ? 'Start loader' : 'Connect Chiare';
                    field('boot').hidden = mode !== 'idle';
                }
                field('save').hidden = mode !== 'loader';
                field('disconnect').hidden = mode !== 'loader' && mode !== 'selected';
                field('monitor').disabled ||= mode === 'loader' || mode === 'selected';
                field('connect').disabled ||= mode === 'monitor';
            }
            if (field('on')) {
                if (chiare) field('slow').disabled = field('fast').disabled = busy || mode !== 'monitor';
                field('on').disabled = field('off').disabled = busy || mode !== 'monitor';
            }
        }

        async function close() {
            const current = link;
            link = undefined;
            mode = 'idle';
            if (diretta || chiare) field('confirm').hidden = true;
            await current?.close();
        }

        // Keep the picker call synchronous with the click, before fetching
        // assets or waiting on the loader. Only one operation owns the port.
        async function operate(action) {
            if (busy) return;
            busy = true;
            render();
            try {
                await action();
            } catch (error) {
                const choosingLoader = action === manualBoot || (action === connect && mode === 'selected');
                await close();
                const reason = {
                    NotFoundError: choosingLoader
                        ? 'No loader selected. Wait for Chiare to restart, then try again or use BOOT.'
                        : chiare && action === connect ? 'No serial port selected. If Chiare is missing, select Use BOOT.'
                        : 'No board selected. Choose your board to try again.',
                    SecurityError: 'The browser blocked device access. Use the terminal instead.',
                    NetworkError: 'The port is unavailable. Close other monitors and check the cable.',
                    InvalidStateError: 'Close other programs using this port and reconnect.',
                }[error.name] || error.message;
                render(reconnect ? reason + ' Choose Diretta Boot. If missing, double-tap RESET first.' : reason);
            } finally {
                meter.hidden = true;
                busy = false;
                render();
            }
        }

        listen(window, 'pagehide', () => {
            void close();
            render(initial);
        });
        this.release = () => { abort.abort(); void close(); };
        function manualBoot() {
            return connect(true);
        }
        async function connect(manual = false) {
            if (chiare) {
                if (!manual && mode === 'idle') {
                    link = await choosePort('chiare');
                    mode = 'selected';
                    render('Start loader restarts the selected board. Choose the WCH USB device as soon as it appears. You have about ten seconds.');
                    return;
                }
                render(manual ? 'Hold BOOT while plugging in Chiare, release it and choose the WCH USB device.'
                    : 'Starting the loader. Choose the WCH device now. Chrome may call it “Unknown device from QinHeng Electronics”.');
                link = await chooseChiare({ restartFrom: manual ? undefined : link });
            } else {
                link = await choosePort('diretta');
                const restart = !reconnect;
                reconnect = true;
                render('Waiting for Diretta Boot…');
                await enterLoader(link, { restart });
                await identify(link);
                reconnect = false;
            }
            mode = 'loader';
            link.watchDisconnect(() => {
                // Reboot after a successful upload normally disconnects USB.
                if (busy || mode !== 'loader') return;
                void close();
                render('Board disconnected. Reconnect the cable to continue.');
            });
            render(chiare ? 'CH32X035G8U6 detected. Check that you selected Chiare before installing.'
                : !blink ? 'Ready. Install the lesson to replace your saved project.'
                : 'Ready. Run in RAM to try this speed until the next reset.');
        }
        click('connect', () => operate(connect));
        click('boot', () => operate(manualBoot));
        click('disconnect', () => operate(async () => {
            const selected = mode === 'selected';
            await close();
            render(selected ? initial : 'Disconnected. Press RESET once to restart your saved project.');
        }));

        function program(target) {
            return operate(async () => {
                if (mode !== 'loader') throw new Error('Connect the board first.');
                field('confirm').hidden = true;
                if (chiare) {
                    render('Checking the sketch…');
                    const image = await lesson('chiare.bin');
                    meter.hidden = false;
                    const { resetAcknowledged } = await link.upload(image, value => {
                        meter.value = value;
                        render('Installing · ' + Math.floor(value * 100) + '% · Keep Chiare connected.');
                    });
                    await close();
                    render('Sketch verified. ' + (resetAcknowledged ? '' : 'If D1 stays off, press RESET. ') +
                        'Open serial and choose Chiare to control D1.');
                    return;
                }
                if (!blink && target !== 'flash') throw new Error('This lesson requires flash.');
                const hz = field('rate')?.value;
                render('Checking the program and circuit…');
                const [program, fabric] = await Promise.all([
                    lesson(blink ? hz + '-' + target + '.bin' : example + '.bin'),
                    lesson(blink ? hz + '-blink.bin' : python ? 'micropython-vm.bin' : example + '-lights.bin'),
                ]);
                meter.hidden = false;
                await upload(link, { program, fabric, mode: target }, value => {
                    meter.value = value;
                    render((target === 'ram' ? 'Uploading' : 'Saving') + ' · ' + Math.floor(value * 100) + '% · Keep Diretta connected.');
                });
                await close();
                if (!blink) {
                    render('Saved and verified. Open serial and choose Diretta. ' +
                        (python ? 'After three blinks, try led.on().' : example === 'switch' ?
                            'Send 1 for light or 0 for dark.' : 'Send a message while D2 blinks.'));
                    return;
                }
                render((target === 'ram' ? 'Running until reset. ' : 'Saved and verified. ') +
                    'Watch D2 blink ' + (hz === '1' ? 'once' : 'twice') +
                    ' per second. Open serial and choose Diretta to try the echo.');
            });
        }
        click('run', () => program('ram'));
        click('save', () => {
            field('confirm').hidden = false;
            field('cancel').focus();
        });
        click('cancel', () => {
            field('confirm').hidden = true;
            field('save').focus();
        });
        listen(field('rate'), 'change', () => { field('confirm').hidden = true; });
        click('replace', () => program('flash'));

        const log = field('log');
        async function receive(current) {
            const decoder = new TextDecoder();
            try {
                while (link === current) {
                    const bytes = await current.read();
                    if (link !== current) return;
                    log.textContent = (log.textContent + decoder.decode(bytes, { stream: true })).slice(-16384);
                    log.scrollTop = log.scrollHeight;
                }
            } catch {
                if (link !== current) return;
                await close();
                render('Serial connection lost. Check the cable and open serial again.');
            }
        }
        click('monitor', () => operate(async () => {
            if (mode === 'monitor') {
                await close();
                render(initial);
                return;
            }
            link = await choosePort(chiare ? 'chiare' : 'diretta');
            if (link.product === 'Diretta Boot') throw new Error('Choose the running app for serial output.');
            await link.open(115200);
            // Some USB serial drivers already assert DTR on open. Pulsing
            // it low here makes the lesson send its greeting twice.
            await link.dtr(true);
            mode = 'monitor';
            reconnect = false;
            log.textContent = '';
            render(python ? 'Enter one Python line at a time. Restart Python runs main.py again.' :
                example === 'switch' ? 'Use the buttons to send 1 or 0. Watch D2 on Diretta.' :
                diretta ? 'Send a message to the running program. Close serial before uploading.' :
                chiare ? 'Pick a speed or switch D1 on and off. Watch for a reply below.' :
                'Use the buttons to send 1 or 0. Watch D1 on Chiare.');
            void receive(link);
            if (python) await link.write(Uint8Array.of(13));
        }));
        const send = text => operate(async () => {
            await link.write(new TextEncoder().encode(text));
        });
        click('interrupt', () => send('\x03'));
        click('reboot', () => send('\x04'));
        click('slow', () => send('s'));
        click('fast', () => send('f'));
        click('on', () => send('1'));
        click('off', () => send('0'));
        click('clear', () => { log.textContent = ''; });
        listen(get('form'), 'submit', async event => {
            event.preventDefault();
            const input = get('input');
            await send(input.value + (python ? '\r' : '\n'));
            input.value = '';
            input.focus();
        });
        render();
    }

    disconnectedCallback() {
        this.release?.();
    }
}

customElements.define('weirdo-lab', BoardLab);
