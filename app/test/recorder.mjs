// Stands in for Diretta's USB driver and its circuit: crates/weird-hal-agm/src/capture.rs
// in front of crates/weird-board-config/fabric/capture.v.
export function recorder(board) {
  const size = 512
  const memory = Array(size).fill(0)
  const registers = Array(8).fill(0)
  let armed = false
  let triggered = false
  let done = false
  let place = 0
  let trigger = 0
  let wrapped = false
  let left = 0
  let before = true
  let clock = 0
  let selected = 0
  const hex = (n) => (n >>> 0).toString(16).padStart(8, '0')
  /** Take samples, as many as the circuit would between two requests. */
  function run(count) {
    const [, mask, value, timing] = registers
    for (; count && armed && !done; count--) {
      const sample = board.probes(clock, registers[6])
      clock += (timing & 0xffff) + 1
      memory[place] = sample
      const hit = ((sample ^ value) & mask) === 0
      if (triggered) done = --left === 0
      else if (!mask || (hit && !before)) {
        triggered = true
        trigger = place
        left = timing >>> 16
        done = !left
      }
      before = hit
      place = (place + 1) % size
      wrapped ||= !place
    }
  }
  function read(register) {
    if (register === 0) return 0xca970000 + 4 * done + 2 * triggered + armed
    if (register === 1) return board.key
    if (register === 4) return memory[registers[4] % size]
    if (register === 5) return ((wrapped << 31) | (trigger << 16) | place) >>> 0
    if (register === 6) return board.held?.reduce((bits, set, n) => bits + (set ? 2 ** n : 0), 0)
    if (register === 7) return board.controls[selected] ?? 0
    return registers[register]
  }
  function write(register, value) {
    if (register === 0) {
      armed = !!(value & 1)
      if (armed) {
        triggered = done = wrapped = false
        before = true
        place = 0
      }
    } else if (register === 5) {
      selected = value & 31
      if (!(value & 256) && board.held?.[selected]) board.held[selected] = false
    } else if (register === 7) {
      board.held[selected] = true
      board.controls[selected] = value
    } else registers[register] = value
  }
  return Object.assign(board, {
    /** The board's answer, or undefined for the program's own input. */
    answer(packet) {
      const request = packet.match(/^\x1b_W(.*)\x1b\\$/s)?.[1]
      if (request === undefined) return
      run(100)
      const register = parseInt(request[1], 16)
      let body = request.slice(0, 2)
      if (request[0] === 'r') body += hex(read(register))
      else if (request[0] === 'w') write(register, parseInt(request.slice(2), 16))
      else {
        const from = parseInt(request.slice(1, 4), 16)
        body = request.slice(0, 5)
        for (let i = 0; i < Math.min(6, parseInt(request[4], 16)); i++)
          body += hex(memory[(from + i) % size])
      }
      return `\x1b_W${body}\x1b\\`
    },
  })
}
