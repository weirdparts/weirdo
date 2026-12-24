const open = '\x1b_W'
const close = '\x1b\\'
/** The longest answer fits one USB packet. */
const longest = 64

/** Send a request to the board's recorder and get its answer. */
export type Ask = (request: string) => Promise<string>

/**
 * Talks to the recorder over the serial port that the program also uses. The
 * driver in the firmware answers, in application strings such as `ESC _ W r0 ESC \`.
 * See `crates/weird-hal-agm/src/capture.rs`.
 */
export class Link {
  private held = ''
  private waiting?: { request: string; done: (answer?: string) => void; fail: (e: Error) => void }
  private closed?: Error
  private send: (text: string) => Promise<unknown>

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

  ask: Ask = async (request) => {
    for (let attempt = 0; attempt < 3; attempt++) {
      if (this.closed) throw this.closed
      let timer: ReturnType<typeof setTimeout> | undefined
      const answer = new Promise<string | undefined>((done, fail) => {
        this.waiting = { request, done, fail }
        timer = setTimeout(() => done(undefined), 500)
      })
      try {
        const [, text] = await Promise.all([this.send(open + request + close), answer])
        if (text !== undefined) return text
      } finally {
        clearTimeout(timer)
        this.waiting = undefined
      }
    }
    throw Error('No answer from Diretta. Build and upload this project, then try again.')
  }

  private expected() {
    const { held } = this
    return held.length <= open.length
      ? open.startsWith(held)
      : held.length <= longest && /^[0-9a-z?]*(\x1b\\?)?$/.test(held.slice(open.length))
  }

  private answer(text: string) {
    const { waiting } = this
    if (!waiting) return
    // A late answer to an earlier request has another start.
    const echo = waiting.request.slice(0, waiting.request[0] === 's' ? 5 : 2)
    if (text === 'n' || text === '?' || text.startsWith(echo)) waiting.done(text)
  }
}
