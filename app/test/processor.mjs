// Stands in for a board with a debug build: a RISC-V processor (RV32IMAC) that
// runs the program, and the requests of crates/weird-link/src/debug.rs.
// Peripherals read as 0 and ignore writes, except for `fixed` and `clock`.
const boards = {
  diretta: {
    flash: 0x80000000,
    clock: 0x0200bff8,
    /** The oscillator and PLL run, and the circuit is loaded. */
    fixed: { 0x0300000c: 0x50, 0x40010010: 0x000f0002 },
    /** There is nothing below the processor's own registers. */
    missing: (at) => at < 0x02000000,
    breakpoints: 6,
  },
  chiare: {
    flash: 0,
    clock: 0xe000f008,
    /** The oscillator runs, and the flash is idle. */
    fixed: { 0x40021000: 0x3 },
    missing: (at) => at >= 0x30000000 && at < 0x40000000,
    breakpoints: 3,
  },
}
const ram = 0x20000000
const hex = (n, digits = 8) => (n >>> 0).toString(16).padStart(digits, '0')
const signed = (n, bits) => (n << (32 - bits)) >> (32 - bits)

function segments(elf) {
  const view = new DataView(elf.buffer, elf.byteOffset, elf.byteLength)
  const start = view.getUint32(28, true)
  return Array.from({ length: view.getUint16(44, true) }, (_, i) => {
    const at = start + i * view.getUint16(42, true)
    const [type, offset, , physical, size] = [0, 4, 8, 12, 16].map((n) =>
      view.getUint32(at + n, true),
    )
    return { type, physical, bytes: elf.subarray(offset, offset + size) }
  }).filter((s) => s.type === 1 && s.bytes.length)
}

function symbol(elf, wanted) {
  const view = new DataView(elf.buffer, elf.byteOffset, elf.byteLength)
  const table = view.getUint32(32, true)
  const section = (i) => {
    const at = table + i * view.getUint16(46, true)
    const [, type, , , offset, size, link] = [0, 4, 8, 12, 16, 20, 24].map((n) =>
      view.getUint32(at + n, true),
    )
    return { type, offset, size, link }
  }
  for (let i = 0; i < view.getUint16(48, true); i++) {
    const { type, offset, size, link } = section(i)
    if (type !== 2) continue
    const names = section(link).offset
    for (let at = offset; at < offset + size; at += 16) {
      const from = names + view.getUint32(at, true)
      const name = Buffer.from(elf.subarray(from, elf.indexOf(0, from))).toString()
      if (name === wanted) return view.getUint32(at + 4, true)
    }
  }
}

/** The four bytes of a compressed instruction. */
function expand(i) {
  const bits = (from, count, to = 0) => ((i >> from) & ((1 << count) - 1)) << to
  const rd = bits(7, 5)
  const rs2 = bits(2, 5)
  const a = 8 + bits(7, 3)
  const b = 8 + bits(2, 3)
  const r = (op, f3, rd, rs1, rs2, f7 = 0) =>
    (f7 << 25) | (rs2 << 20) | (rs1 << 15) | (f3 << 12) | (rd << 7) | op
  const im = (op, f3, rd, rs1, imm) => (imm << 20) | (rs1 << 15) | (f3 << 12) | (rd << 7) | op
  const store = (rs1, rs2, imm) =>
    ((imm >> 5) << 25) | (rs2 << 20) | (rs1 << 15) | (2 << 12) | ((imm & 31) << 7) | 0x23
  const small = signed(bits(12, 1, 5) | bits(2, 5), 6)
  const jump = (rd) => {
    const to = signed(
      bits(12, 1, 11) |
        bits(11, 1, 4) |
        bits(9, 2, 8) |
        bits(8, 1, 10) |
        bits(7, 1, 6) |
        bits(6, 1, 7) |
        bits(3, 3, 1) |
        bits(2, 1, 5),
      12,
    )
    return (
      (((to >> 20) & 1) << 31) |
      (((to >> 1) & 0x3ff) << 21) |
      (((to >> 11) & 1) << 20) |
      (((to >> 12) & 0xff) << 12) |
      (rd << 7) |
      0x6f
    )
  }
  const branch = (f3) => {
    const to = signed(
      bits(12, 1, 8) | bits(10, 2, 3) | bits(5, 2, 6) | bits(3, 2, 1) | bits(2, 1, 5),
      9,
    )
    return (
      (((to >> 12) & 1) << 31) |
      (((to >> 5) & 0x3f) << 25) |
      (a << 15) |
      (f3 << 12) |
      (((to >> 1) & 15) << 8) |
      (((to >> 11) & 1) << 7) |
      0x63
    )
  }
  const word = bits(10, 3, 3) | bits(6, 1, 2) | bits(5, 1, 6)
  switch (((i & 3) << 3) | (i >> 13)) {
    case 0:
      return i && im(0x13, 0, b, 2, bits(11, 2, 4) | bits(7, 4, 6) | bits(6, 1, 2) | bits(5, 1, 3))
    case 2:
      return im(3, 2, b, a, word)
    case 6:
      return store(a, b, word)
    case 8:
      return im(0x13, 0, rd, rd, small)
    case 9:
      return jump(1)
    case 10:
      return im(0x13, 0, rd, 0, small)
    case 11:
      if (rd !== 2) return (small << 12) | (rd << 7) | 0x37
      return im(
        0x13,
        0,
        2,
        2,
        signed(bits(12, 1, 9) | bits(6, 1, 4) | bits(5, 1, 6) | bits(3, 2, 7) | bits(2, 1, 5), 10),
      )
    case 12:
      if (bits(10, 2) < 2) return im(0x13, 5, a, a, rs2 | (bits(10, 2) << 10))
      if (bits(10, 2) === 2) return im(0x13, 7, a, a, small)
      return r(0x33, [0, 4, 6, 7][bits(5, 2)], a, a, b, bits(5, 2) ? 0 : 0x20)
    case 13:
      return jump(0)
    case 14:
      return branch(0)
    case 15:
      return branch(1)
    case 16:
      return im(0x13, 1, rd, rd, rs2)
    case 18:
      return im(3, 2, rd, 2, bits(12, 1, 5) | bits(4, 3, 2) | bits(2, 2, 6))
    case 20:
      if (!rs2 && rd) return im(0x67, 0, bits(12, 1), rd, 0)
      if (!rs2) return 0x00100073
      return r(0x33, 0, rd, bits(12, 1) ? rd : 0, rs2)
    case 22:
      return store(2, rs2, bits(9, 4, 2) | bits(7, 2, 6))
  }
  return 0
}

export function processor(elf) {
  const entry = new DataView(elf.buffer, elf.byteOffset).getUint32(24, true)
  const { flash, clock, fixed, missing, ...board } = boards[entry ? 'diretta' : 'chiare']
  const memory = new Map([
    [flash >>> 16, Buffer.alloc(1 << 18)],
    [ram >>> 16, Buffer.alloc(1 << 17)],
  ])
  const area = (at) => {
    at >>>= 0
    if (at >= flash && at < flash + (1 << 18)) return [memory.get(flash >>> 16), at - flash]
    if (at >= ram && at < ram + (1 << 17)) return [memory.get(ram >>> 16), at - ram]
    return []
  }
  for (const { physical, bytes } of segments(elf)) {
    const [bytes_, at] = area(physical)
    bytes_.set(bytes, at)
  }
  const x = new Int32Array(32)
  const csr = {}
  let pc = entry
  let time = 0
  const ready = symbol(elf, 'weird_debug_ready')

  function load(at, size, unsigned) {
    const [bytes, offset] = area(at)
    if (!bytes) {
      if (at >>> 0 === clock) return (time += 997) | 0
      return fixed[at >>> 0] ?? 0
    }
    if (size === 4) return bytes.readInt32LE(offset)
    if (size === 2) return unsigned ? bytes.readUInt16LE(offset) : bytes.readInt16LE(offset)
    return unsigned ? bytes[offset] : bytes.readInt8(offset)
  }
  function save(at, size, value) {
    const [bytes, offset] = area(at)
    if (!bytes || bytes === memory.get(flash >>> 16)) return
    if (size === 4) bytes.writeInt32LE(value | 0, offset)
    else if (size === 2) bytes.writeUInt16LE(value & 0xffff, offset)
    else bytes[offset] = value
  }
  // Exceptions and breakpoints have a vector each on Chiare's processor.
  if (!entry && ready)
    for (const vector of [3, 9])
      if (load(4 * vector, 4) !== symbol(elf, 'weird_debug_entry'))
        throw Error(`Vector ${vector} does not lead to the debugger`)
  function fetch(at) {
    const low = load(at, 2, true)
    return (low & 3) === 3 ? [low | (load(at + 2, 2, true) << 16), 4] : [expand(low), 2]
  }
  const multiply = (f3, a, b) => {
    const [ua, ub] = [BigInt(a >>> 0), BigInt(b >>> 0)]
    const [sa, sb] = [BigInt(a), BigInt(b)]
    const high = (n) => Number(BigInt.asIntN(32, n >> 32n))
    return [
      () => Math.imul(a, b),
      () => high(sa * sb),
      () => high(sa * ub),
      () => high(ua * ub),
      () => (b ? (a === -2147483648 && b === -1 ? a : (a / b) | 0) : -1),
      () => (b ? ((a >>> 0) / (b >>> 0)) | 0 : -1),
      () => (b ? (a === -2147483648 && b === -1 ? 0 : a % b) : a),
      () => (b ? ((a >>> 0) % (b >>> 0)) | 0 : a),
    ][f3]()
  }
  /** Execute one instruction. Returns the cause and address when it cannot. */
  function step() {
    const [i, size] = fetch(pc)
    const rd = (i >> 7) & 31
    const f3 = (i >> 12) & 7
    const a = x[(i >> 15) & 31]
    const b = x[(i >> 20) & 31]
    const imm = i >> 20
    let next = pc + size
    let out
    switch (i & 0x7f) {
      case 0x37:
        out = i & ~0xfff
        break
      case 0x17:
        out = pc + (i & ~0xfff)
        break
      case 0x6f:
        out = next
        next =
          pc +
          signed(
            ((i >>> 31) << 20) |
              (((i >> 12) & 0xff) << 12) |
              (((i >> 20) & 1) << 11) |
              (((i >> 21) & 0x3ff) << 1),
            21,
          )
        break
      case 0x67:
        out = next
        next = (a + imm) & ~1
        break
      case 0x63: {
        const taken = [a === b, a !== b, , , a < b, a >= b, a >>> 0 < b >>> 0, a >>> 0 >= b >>> 0]
        if (taken[f3])
          next =
            pc +
            signed(
              ((i >>> 31) << 12) |
                (((i >> 7) & 1) << 11) |
                (((i >> 25) & 0x3f) << 5) |
                (((i >> 8) & 15) << 1),
              13,
            )
        break
      }
      case 0x03:
        if (missing((a + imm) >>> 0)) return [5, a + imm]
        out = load(a + imm, [1, 2, 4][f3 & 3], f3 > 3)
        break
      case 0x23:
        if (missing((a + (((i >> 25) << 5) | rd)) >>> 0)) return [7, a + (((i >> 25) << 5) | rd)]
        save(a + (((i >> 25) << 5) | rd), [1, 2, 4][f3], b)
        break
      case 0x13:
      case 0x33: {
        const register = (i & 0x7f) === 0x33
        if (register && i >>> 25 === 1) {
          out = multiply(f3, a, b)
          break
        }
        const other = register ? b : imm
        const alternate = (i >> 30) & 1
        out = [
          register && alternate ? a - other : a + other,
          a << (other & 31),
          +(a < other),
          +(a >>> 0 < other >>> 0),
          a ^ other,
          alternate ? a >> (other & 31) : a >>> (other & 31),
          a | other,
          a & other,
        ][f3]
        break
      }
      case 0x2f: {
        const old = load(a, 4)
        const kind = i >>> 27
        if (kind === 3) out = (save(a, 4, b), 0)
        else out = old
        const next = {
          0: old + b,
          1: b,
          4: old ^ b,
          8: old | b,
          12: old & b,
          16: Math.min(old, b),
          20: Math.max(old, b),
          24: Math.min(old >>> 0, b >>> 0),
          28: Math.max(old >>> 0, b >>> 0),
        }[kind]
        if (next !== undefined) save(a, 4, next)
        break
      }
      case 0x0f:
        break
      case 0x73: {
        if (!f3) {
          if (imm === 0x105) break // wfi
          if (imm !== 0x302) return [imm === 1 ? 3 : 11, 0]
          next = csr[0x341] // mret
          break
        }
        const name = i >>> 20
        out = name === 0xb00 ? (time += 1000003) : (csr[name] ?? 0)
        const value = f3 & 4 ? (i >> 15) & 31 : a
        if ((f3 & 3) === 1) csr[name] = value
        else if (value) csr[name] = (f3 & 3) === 2 ? out | value : out & ~value
        break
      }
      default:
        return [2, i]
    }
    if (rd && out !== undefined) x[rd] = out
    pc = next >>> 0
  }
  const call = () => {
    const [i, size] = fetch(pc)
    const op = i & 0x7f
    const links = [1, 5].includes((i >> 7) & 31)
    return links && (op === 0x6f || op === 0x67) ? (pc + size) >>> 0 : undefined
  }

  // The debugger.
  const breakpoints = Array(board.breakpoints).fill(undefined)
  let halted = false
  let stops = 0
  let reason = 'e'
  let detail = [0, 0]
  let go
  let pause = false
  const stop = (why, about = [0, 0]) => {
    halted = true
    reason = why
    detail = about
    stops = (stops + 1) & 255
    go = undefined
    pause = false
  }
  const at = () => breakpoints.some((b) => b?.kind === 'c' && b.at === pc)

  /** Run up to the next stop or for some instructions. */
  function run(count = 200000) {
    for (; count && !halted; count--) {
      if (!go && pc === ready) {
        // It returns after the IDE lets the program go.
        pc = x[1] >>> 0
        stop('e')
        return
      }
      const { returns } = go ?? {}
      const leaves = go?.kind === 'o' && !returns && call()
      const sp = x[2] >>> 0
      const before = breakpoints.map((b) => b?.kind === 'd' && load(b.at, 4))
      const cause = step()
      if (cause) return stop('f', cause)
      const changed = breakpoints.findIndex(
        (b, i) => b?.kind === 'd' && load(b.at, 4) !== before[i],
      )
      if (changed >= 0) return stop('w', [breakpoints[changed].at, before[changed]])
      if (pause) return stop('p')
      if (go) {
        const { kind } = go
        const inside = go.ranges?.some(([from, to]) => pc >= from && pc < to)
        if (kind === 'i') return stop('s')
        if (kind === 'u' && pc === go.address && x[2] >>> 0 >= go.sp) return stop('s')
        if (returns) {
          if (pc === returns.at && x[2] >>> 0 >= returns.sp) {
            go.returns = undefined
            if (!inside) return stop('s')
          }
        } else if (leaves && !inside) go.returns = { at: leaves, sp }
        else if (go.ranges && !inside) return stop(at() ? 'b' : 's')
        else if (inside) continue
      }
      if (at()) return stop('b')
    }
  }
  const word = (text) => parseInt(text, 16)
  return {
    /** The program's memory, for a test. */
    read: (at) => load(at, 4),
    /** The board's answer, or undefined for the program's own input. */
    answer(packet) {
      const request = packet.match(/^\x1b_D(.*)\x1b\\$/s)?.[1]
      if (request === undefined) return
      // A board has started by the time that the IDE can talk to it.
      run(stops ? 200000 : 3e7)
      let body = request[0]
      const rest = request.slice(1)
      switch (request[0]) {
        case 'q':
          body += '1' + (halted ? 'h' : 'r') + hex(stops, 2) + reason
          if (halted) body += hex(pc) + detail.map((n) => hex(n)).join('')
          break
        case 'm': {
          body += rest.slice(0, 8)
          for (let i = 0; i < Math.min(6, word(rest[8])); i++) {
            const at = word(rest.slice(0, 8)) + 4 * i
            if (!area(at)[0]) {
              body += 'x'
              break
            }
            body += hex(load(at, 4))
          }
          break
        }
        case 'u':
          body += rest.slice(0, 8)
          save(word(rest.slice(0, 8)), 4, word(rest.slice(8)))
          break
        case 'g': {
          const from = word(rest)
          body += rest
          for (let i = from; i < Math.min(33, from + 6); i++) body += hex(i === 32 ? pc : x[i])
          break
        }
        case 'b':
          body += rest[0]
          breakpoints[+rest[0]] = rest[1] && { kind: rest[1], at: word(rest.slice(2)) }
          break
        case 'c': {
          body += rest.slice(0, 2)
          if (!halted || word(rest.slice(0, 2)) !== stops) break
          const kind = rest[2]
          const text = rest.slice(3)
          go = { kind }
          if (kind === 'u')
            Object.assign(go, { address: word(text.slice(0, 8)), sp: word(text.slice(8)) })
          if (kind === 'o' || kind === 'n')
            go.ranges = text
              .slice(8)
              .match(/.{8}/g)
              .map((range) =>
                [range.slice(0, 4), range.slice(4)].map((n) => word(text.slice(0, 8)) + word(n)),
              )
          halted = false
          break
        }
        case 'p':
          pause = !halted
      }
      return `\x1b_D${body}\x1b\\`
    },
  }
}
