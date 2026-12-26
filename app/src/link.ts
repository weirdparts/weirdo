const open = '\x1b_'
const close = '\x1b\\'
/** The longest answer fits one USB packet. */
const longest = 64

/** Who answers a request: the recorder in the circuit, or one of the tools in the program. */
export type Service = 'recorder' | 'debugger' | 'pins' | 'live'
const letters = { recorder: 'W', debugger: 'D', pins: 'P', live: 'C' }
/** Characters of a request that its answer starts with. One without a number has 1. */
const echoes: Record<Service, Record<string, number>> = {
  recorder: { r: 2, w: 2, s: 5 },
  debugger: { m: 9, u: 9, g: 3, b: 2, c: 3 },
  pins: { d: 7 },
  live: { w: 4, d: 2, e: 3 },
}

/** Send a request and get its answer. */
export type Ask = (request: string) => Promise<string>

/**
 * Talks to the board over the serial port that the program also uses. The
 * driver in the firmware answers, in application strings such as `ESC _ W r0 ESC \`.
 * See `crates/weird-link` and `capture.rs` in `crates/weird-hal-agm/src` and
 * `crates/weird-hal-wch/src`.
 */
export class Link {
  private held = ''
  private waiting?: { echo: string; done: (answer?: string) => void; fail: (e: Error) => void }
  private closed?: Error
  private send: (text: string) => Promise<unknown>
  private last: Promise<unknown> = Promise.resolve()

  constructor(send: (text: string) => Promise<unknown>) {
    this.send = send
  }

  /** Take the answers out of what the board sent, and return the rest: the program's output. */
  receive(bytes: Uint8Array): Uint8Array {
    let rest = ''
    for (const byte of bytes) {
      this.held += String.fromCharCode(byte)
      while (this.held && !this.expected()) {
        rest += this.held[0]
        this.held = this.held.slice(1)
      }
      if (this.held.length > open.length && this.held.endsWith(close)) {
        this.answer(this.held.slice(open.length, -close.length))
        this.held = ''
      }
    }
    return Uint8Array.from(rest, (c) => c.charCodeAt(0))
  }

  close(error: Error) {
    this.closed = error
    this.waiting?.fail(error)
  }

  /** One request is under way at a time. */
  ask(service: Service, request: string): Promise<string> {
    const answer = this.last.then(() => this.exchange(service, request))
    this.last = answer.catch(() => {})
    return answer
  }

  private async exchange(service: Service, request: string) {
    const packet = letters[service] + request
    const echo = packet.slice(0, 1 + (echoes[service][request[0]] ?? 1))
    for (let attempt = 0; attempt < 3; attempt++) {
      if (this.closed) throw this.closed
      let timer: ReturnType<typeof setTimeout> | undefined
      const answer = new Promise<string | undefined>((done, fail) => {
        this.waiting = { echo, done, fail }
        timer = setTimeout(() => done(undefined), 500)
      })
      try {
        const [, text] = await Promise.all([this.send(open + packet + close), answer])
        if (text !== undefined) return text
      } finally {
        clearTimeout(timer)
        this.waiting = undefined
      }
    }
    throw Error('No answer from the board. Build and upload this project, then try again.')
  }

  private expected() {
    const { held } = this
    return held.length <= open.length
      ? open.startsWith(held)
      : held.length <= longest && /^[WDPC][0-9a-z?]*(\x1b\\?)?$/.test(held.slice(open.length))
  }

  private answer(text: string) {
    const { waiting } = this
    if (!waiting) return
    const body = text.slice(1)
    // A late answer to an earlier request has another start.
    if (text.startsWith(waiting.echo) || (text[0] === waiting.echo[0] && /^[n?]$/.test(body)))
      waiting.done(body)
  }
}
