// Stands in for Chiare's USB driver: crates/weird-hal-wch/src/capture.rs.
// `levels(half, clock)` has the levels of half a port, `at` its clock at the start.
export function pinRecorder(board) {
  const capacity = board.capacity ?? 4096
  const hz = 48_000_000
  const hex = (n, digits) => n.toString(16).padStart(digits, '0')
  let state = 'i'
  let run
  /** Take samples, as many as the board would between two requests. */
  function take(count) {
    for (; count && 'wr'.includes(state); count--) {
      const levels = run.ports.map((half) => board.levels(half, run.clock))
      run.clock += run.every
      const place = run.place++ % run.size
      run.samples.forEach((samples, n) => (samples[place] = levels[n]))
      if (state === 'w') {
        const hit = (levels[run.port] & run.mask) === run.value
        if (hit && !run.held) {
          run.trigger = place
          // To the end of the next half.
          run.left = run.size - (place % (run.size / 2)) - 1
          state = 'r'
        }
        run.held = hit
      } else if (--run.left === 0) state = 'd'
    }
  }
  function answer(body) {
    const number = (at, digits) => parseInt(body.slice(at, at + digits), 16)
    if (body === 'q') {
      const about = 'q1' + state + hex(capacity, 4) + hex(hz, 8)
      if (state !== 'd') return about
      const full = run.place >= run.size
      const first = full ? run.place % run.size : 0
      return (
        about + hex(first, 4) + hex(full ? run.size : run.place, 4) + hex(run.trigger ?? 0xffff, 4)
      )
    }
    if (body === 'x') {
      if ('wr'.includes(state)) state = 'd'
      return 'x'
    }
    if (body[0] === 's') {
      if (board.busy) return 'sb'
      const count = number(1, 1)
      const [mask, value] = [number(6, 4), number(10, 4)]
      const [size, every] = [number(14, 4), number(18, 8)]
      if (body.length !== 26 || size * count > capacity || size % 4 || every < 24 * count)
        return '?'
      run = {
        ports: [...body.slice(2, 2 + count)].map(Number),
        port: number(5, 1),
        samples: Array.from({ length: count }, () => []),
        clock: board.at ?? 0,
        place: 0,
        held: true,
        ...{ mask, value, size, every },
        left: size,
      }
      state = mask ? 'w' : 'r'
      return 's' + hex(every, 8)
    }
    if (body[0] === 'd' && state === 'd') {
      const [port, from, count] = [number(1, 1), number(2, 4), number(6, 1)]
      const samples = run.samples[port].slice(from, from + count)
      while (samples.length < count) samples.push(0)
      return body + samples.map((sample) => hex(sample, 4)).join('')
    }
    return '?'
  }
  return Object.assign(board, {
    /** The board's answer, or undefined for the program's own input. */
    answer(packet) {
      const request = packet.match(/^\x1b_P(.*)\x1b\\$/s)?.[1]
      if (request === undefined) return
      take(1000)
      return `\x1b_P${answer(request)}\x1b\\`
    },
  })
}
