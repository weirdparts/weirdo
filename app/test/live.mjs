// Stands in for Chiare's USB driver: crates/weird-hal-wch/src/pioc/live.rs.
// `run(code, registers)` does what the program does when it starts.
export function liveBoard(board = {}) {
  const hex = (n, digits) => (n >>> 0).toString(16).padStart(digits, '0')
  Object.assign(board, {
    used: true,
    running: true,
    reset: false,
    memory: Array(2048).fill(0),
    registers: Array(32).fill(0),
    commands: [],
    loads: 0,
    ...board,
  })
  let resume = false
  function answer(body) {
    const number = (at, digits) => parseInt(body.slice(at, at + digits), 16)
    if (!board.used) return 'n'
    switch (body[0]) {
      case 'q':
        return 'q1' + hex(12 + (board.reset ? 2 : 0) + +board.running, 2) + '10'
      case 'h': {
        const words = board.memory.slice(0, number(1, 3))
        return (
          'h' +
          hex(
            words.reduce((h, word) => Math.imul(h ^ word, 0x01000193) >>> 0, 0x811c9dc5),
            8,
          )
        )
      }
      case 'l':
        resume ||= board.running
        board.running = false
        board.reset = true
        board.loads++
        return 'l'
      case 'w': {
        const words = body.slice(4).match(/.{4}/g)
        if (!board.reset || words.length > 12) return '?'
        words.forEach((word, n) => (board.memory[number(1, 3) + n] = parseInt(word, 16)))
        return body.slice(0, 4)
      }
      case 'g':
        if (resume) {
          board.running = true
          board.reset = false
          board.run?.(board.memory, board.registers)
        }
        resume = false
        return 'g'
      case 'd':
        return (
          body +
          board.registers
            .slice(16 * number(1, 1), 16 * number(1, 1) + 16)
            .map((byte) => hex(byte, 2))
            .join('')
        )
      case 'e':
        if (!board.reset)
          for (let at = 3, n = number(1, 2); at < body.length; at += 2, n++)
            board.registers[n] = number(at, 2)
        return body.slice(0, 3)
      case 'c':
        board.commands.push(number(1, 2))
        board.reply = (number(1, 2) + 1) & 255
        return 'c'
      case 'r': {
        const { reply } = board
        board.reply = undefined
        return reply === undefined ? 'rx' : 'r' + hex(reply, 2)
      }
    }
    return '?'
  }
  /** The board's answer, or undefined for the program's own input. */
  board.answer = (packet) => {
    const request = packet.match(/^\x1b_C(.*)\x1b\\$/s)?.[1]
    if (request !== undefined) return `\x1b_C${answer(request)}\x1b\\`
  }
  return board
}
