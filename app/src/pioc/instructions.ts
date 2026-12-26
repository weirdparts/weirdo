/** The instructions of the PIOC, for help in the editor. */
type Help = { use: string; about: string; clocks: string }

const one = '1 clock'
const two = '2 clocks'
const skip = '1 clock, or 2 when it skips'
const taken = '1 clock, or 2 when it jumps'

const table: [string, string, string, string?][] = [
  ['NOP', '', 'Do nothing.'],
  ['CLRA', '', 'Set A to 0.'],
  ['MOVL', 'k', 'Set A to the constant k.'],
  ['MOVA', 'f', 'Copy A to the register f.'],
  ['MOV', 'f, d', 'Copy f to A, or to itself to set Z. Changes Z.'],
  ['CLR', 'f', 'Set f to 0. Sets Z.'],
  ['MOVIP', 'k', 'Set SFR_INDIR_ADDR to k.'],
  ['MOVIA', 'k', 'Set SFR_INDIR_ADDR2 to k.'],
  ['MOVA1F', 'k', 'Set SFR_PORT_DIR to k.'],
  ['MOVA2F', 'k', 'Set SFR_PORT_IO to k, which changes both pins at once.'],
  ['MOVA1P', 'k', 'Set the register that SFR_INDIR_ADDR points to.'],
  ['MOVA2P', 'k', 'Set the register that SFR_INDIR_ADDR2 points to.'],
  ['INC', 'f, d', 'Add 1 to f. Changes Z.'],
  ['DEC', 'f, d', 'Subtract 1 from f. Changes Z.'],
  ['INCSZ', 'f, d', 'Add 1 to f, and skip the next instruction if that gives 0.', skip],
  ['DECSZ', 'f, d', 'Subtract 1 from f, and skip the next instruction if that gives 0.', skip],
  ['ADD', 'f, d', 'A + f. Changes Z and C.'],
  ['SUB', 'f, d', 'f - A. Changes Z, and sets C if A is larger.'],
  ['AND', 'f, d', 'A & f. Changes Z.'],
  ['IOR', 'f, d', 'A | f. Changes Z.'],
  ['XOR', 'f, d', 'A ^ f. Changes Z.'],
  ['SWAP', 'f, d', 'Exchange the two halves of f.'],
  ['RCL', 'f, d', 'Move the bits of f left. C comes in and bit 7 goes to C.'],
  ['RCR', 'f, d', 'Move the bits of f right. C comes in and bit 0 goes to C.'],
  ['ADDL', 'k', 'A + k. Changes Z and C.'],
  ['SUBL', 'k', 'k - A. Changes Z, and sets C if A is larger.'],
  ['ANDL', 'k', 'A & k. Changes Z.'],
  ['IORL', 'k', 'A | k. Changes Z.'],
  ['XORL', 'k', 'A ^ k. Changes Z.'],
  ['CMPL', 'k', 'Compare: Z if A is k, C if A is larger. A stays.'],
  ['CMPLN', 'k', 'Set Z and C as A + k would. A stays.'],
  ['BS', 'f, b', 'Set bit b of f to 1.'],
  ['BC', 'f, b', 'Set bit b of f to 0.'],
  ['BTSS', 'f, b', 'Skip the next instruction if bit b of f is 1.', skip],
  ['BTSC', 'f, b', 'Skip the next instruction if bit b of f is 0.', skip],
  ['BP1F', 'out, b', 'Copy bit b of SFR_INDIR_ADDR to C or a pin.'],
  ['BP2F', 'out, b', 'Copy bit b of SFR_DATA_EXCH to C or a pin.'],
  ['BG1F', 'in, b', 'Copy C or a pin to bit b of SFR_INDIR_ADDR.'],
  ['BG2F', 'in, b', 'Copy C or a pin to bit b of SFR_DATA_EXCH.'],
  ['BCTC', 'in', 'Copy a pin to C. BI_C_XOR_IN0 changes C if IO0 is 1.'],
  ['JMP', 'label', 'Go on at the label.', two],
  ['JZ', 'label', 'Jump if Z is 1.', taken],
  ['JNZ', 'label', 'Jump if Z is 0.', taken],
  ['JC', 'label', 'Jump if C is 1.', taken],
  ['JNC', 'label', 'Jump if C is 0.', taken],
  ['CMPZ', 'k, label', 'Jump if A is k, up to 127.', taken],
  ['CALL', 'label', 'Call the code at the label. Calls nest 6 deep at most.', two],
  ['RET', '', 'Return from a call.', two],
  ['RETZ', '', 'Return from a call, with Z set to 1.', two],
  ['RETL', 'k', 'Return from a call, with A set to k.', two],
  ['RETLN', 'k', 'Return from a call, with A set to k and Z to 0.', two],
  ['PUSHAS', '', 'Keep A, Z and C on the stack of the calls.'],
  ['POPAS', '', 'Get A, Z and C back.'],
  ['PUSHA2', '', 'Keep SFR_INDIR_ADDR2 on the stack of the calls.'],
  ['POPA2', '', 'Get SFR_INDIR_ADDR2 back.'],
  [
    'RDCODE',
    '',
    'Read the program word at A * 256 + SFR_INDIR_ADDR. The low byte goes to A, the high one to SFR_INDIR_ADDR.',
    two,
  ],
  ['WAITB', 'wait', 'Wait for the host, a pin or the bit codec.', 'any time'],
  ['SLEEP', '', 'Stop until a pin or the host wakes the PIOC.', 'any time'],
]
const directives: [string, string, string][] = [
  ['EQU', 'name EQU value', 'Give a value a name.'],
  ['DW', 'DW value', 'Put a word of data here.'],
  ['ORG', 'ORG address', 'Put the code after this at an address.'],
  ['INCLUDE', 'INCLUDE file', 'Put another file here. PIOC_INC.ASM is built in.'],
  ['END', 'END', 'The end of the program.'],
]
export const instructions: Record<string, Help> = Object.fromEntries(
  table.map(([name, operands, about, clocks]) => [
    name,
    { use: (name + ' ' + operands).trim(), about, clocks: clocks ?? one },
  ]),
)
for (const [name, use, about] of directives) instructions[name] = { use, about, clocks: '' }

/** Registers, their bits and what `WAITB` waits for. */
export const names: Record<string, string> = {
  SFR_INDIR_PORT: 'The register that SFR_INDIR_ADDR points to.',
  SFR_INDIR_PORT2:
    'The register that SFR_INDIR_ADDR2 points to. MOV and MOVA then go on to the next one.',
  SFR_PRG_COUNT: 'The low byte of the address that runs. Writing it jumps.',
  SFR_STATUS_REG: 'The flags Z and C, and two bits for you.',
  SFR_INDIR_ADDR: 'The first pointer. BP1F, BG1F and RDCODE use it too.',
  SFR_TMR0_COUNT: 'What the timer has counted.',
  SFR_TIMER_CTRL: 'Settings of the timer, and which pins wake the PIOC.',
  SFR_TMR0_INIT: 'Where the timer starts again, or the length of its PWM pulse.',
  SFR_BIT_CYCLE: 'The length of a bit of the codec in clocks, and the next bit to send.',
  SFR_INDIR_ADDR2: 'The second pointer.',
  SFR_PORT_DIR: 'Which pins are outputs, and their pull-ups.',
  SFR_PORT_IO: 'The levels of the pins.',
  SFR_BIT_CONFIG: 'Settings of the bit codec.',
  SFR_SYS_CFG: 'Whether a byte from or to the host waits.',
  SFR_CTRL_RD: 'Write a byte for the host here.',
  SFR_CTRL_WR: 'The byte that the host sent.',
  SFR_DATA_EXCH: 'A byte that both sides can change, for BP2F and BG2F.',
  SB_FLAG_Z: 'The result was 0.',
  SB_FLAG_C: 'Carry, or a borrow after a subtraction.',
  SB_GP_BIT_X: 'A bit for you.',
  SB_GP_BIT_Y: 'A bit for you.',
  SB_STACK_USED: 'The stack has something on it.',
  SB_EN_TOUT_RST: 'Restart the PIOC if the timer runs out during WAITB.',
  SB_EN_LEVEL0: 'A change of IO0 wakes the PIOC.',
  SB_EN_LEVEL1: 'A change of IO1 wakes the PIOC.',
  SB_TMR0_ENABLE: 'The timer counts.',
  SB_TMR0_OUT_EN: 'The timer drives IO0.',
  SB_TMR0_MODE: '1 is PWM, 0 starts the timer again when it runs out.',
  SB_PORT_DIR0: 'IO0 is an output.',
  SB_PORT_DIR1: 'IO1 is an output.',
  SB_PORT_PU0: 'The host turns on the pull-up of IO0.',
  SB_PORT_PU1: 'The host turns on the pull-up of IO1.',
  SB_PORT_OUT0: 'The level that IO0 drives.',
  SB_PORT_OUT1: 'The level that IO1 drives.',
  SB_PORT_IN0: 'The level at IO0.',
  SB_PORT_IN1: 'The level at IO1.',
  SB_PORT_XOR0: 'IO0 has another level than SB_PORT_OUT0.',
  SB_PORT_XOR1: 'IO1 has another level than SB_PORT_OUT1.',
  SB_PORT_IN_XOR: 'IO0 and IO1 have different levels.',
  SB_BIT_RX_I0: 'The bit that the codec read from IO0.',
  SB_BIT_TX_O0: 'The next bit that the codec sends on IO0.',
  SB_BIT_TX_EN: 'The codec sends on IO0. Otherwise it reads.',
  SB_BIT_CODE_MOD: '1 is Manchester code, 0 is a short or a long pulse.',
  SB_BIT_CYC_TAIL: 'The last quarter of a bit.',
  SB_INT_REQ: 'Interrupt the host.',
  SB_DATA_SW_MR: 'The host has not read the byte in SFR_CTRL_RD yet.',
  SB_DATA_MW_SR: 'The host sent a byte to SFR_CTRL_WR.',
  BIO_FLAG_C: 'C, for BP1F, BP2F, BG1F and BG2F.',
  BI_C_XOR_IN0: 'C, changed if IO0 is 1.',
  BI_BIT_RX_I0: 'The bit that the codec read from IO0.',
  BI_PORT_IN0: 'The level at IO0.',
  BI_PORT_IN1: 'The level at IO1.',
  BO_BIT_TX_O0: 'The next bit that the codec sends on IO0.',
  BO_PORT_OUT0: 'The level that IO0 drives.',
  BO_PORT_OUT1: 'The level that IO1 drives.',
  WB_DATA_SW_MR_0: 'Wait until the host has read SFR_CTRL_RD.',
  WB_DATA_MW_SR_1: 'Wait for a byte from the host.',
  WB_BIT_CYC_TAIL_1: 'Wait for the last quarter of a bit of the codec.',
  WB_PORT_I0_FALL: 'Wait until IO0 goes low.',
  WB_PORT_I0_RISE: 'Wait until IO0 goes high.',
  WB_PORT_XOR0_0: 'Wait until IO0 has the level of SB_PORT_OUT0.',
  WB_PORT_XOR0_1: 'Wait until IO0 has another level than SB_PORT_OUT0.',
  WB_PORT_XOR1_1: 'Wait until IO1 has another level than SB_PORT_OUT1.',
}
const register = 'A byte that the program and the host share.'

/** Names from the start of a line of the program itself. */
export function ownNames(text: string) {
  const own = new Map<string, { line: number; code: string }>()
  text.split('\n').forEach((code, n) => {
    const [, name, rest] = code.match(/^\s*([A-Za-z_]\w*)\s*(:|\s+EQU\b|$)?/i) ?? []
    if (!name || instructions[name.toUpperCase()]) return
    if (rest || /^\S/.test(code)) own.set(name.toUpperCase(), { line: n + 1, code: code.trim() })
  })
  return own
}

/** What a word means, as Markdown. */
export function help(word: string, text: string): string | undefined {
  const name = word.toUpperCase()
  const fence = '\x60\x60\x60'
  const code = (text: string) => [fence + 'pioc', text, fence].join('\n')
  const found = instructions[name]
  if (found)
    return [code(found.use), found.about, found.clocks && `Takes ${found.clocks}.`]
      .filter(Boolean)
      .join('\n\n')
  if (names[name]) return code(name) + '\n\n' + names[name]
  if (/^SFR_DATA_REG([12]?\d|3[01])$/.test(name)) return code(name) + '\n\n' + register
  const own = ownNames(text).get(name)
  return own && code(own.code.replace(/\s+/g, ' '))
}

export type Suggestion = {
  name: string
  detail: string
  kind: 'instruction' | 'register' | 'bit' | 'own'
}
/** What can come after `before`, the line up to the cursor. */
export function suggestions(before: string, text: string): Suggestion[] {
  if (/;/.test(before)) return []
  const code = before.replace(/^\s*\w+:/, ' ')
  const [, verb, operands] = code.match(/^\s*(\w+)\s+(.*)$/) ?? []
  const of = (wanted: RegExp, kind: Suggestion['kind']): Suggestion[] =>
    Object.entries(names)
      .filter(([name]) => wanted.test(name))
      .map(([name, detail]) => ({ name, detail, kind }))
  const own = () =>
    Array.from(ownNames(text), ([name, { code }]): Suggestion => ({
      name: code.match(/^\w+/)?.[0] ?? name,
      detail: code.replace(/\s+/g, ' '),
      kind: 'own',
    }))
  const help = verb && instructions[verb.toUpperCase()]
  if (!help)
    return Object.entries(instructions).map(([name, { use, about }]) => ({
      name,
      detail: use + '  ' + about,
      kind: 'instruction',
    }))
  const operand = help.use.split(' ').slice(1).join(' ').split(', ')[operands.split(',').length - 1]
  if (operand === 'wait') return of(/^WB_/, 'bit')
  if (operand === 'out') return of(/^BO_|^BIO_/, 'bit')
  if (operand === 'in') return of(/^BI_|^BIO_/, 'bit')
  if (operand === 'label') return own().filter(({ detail }) => !/\bEQU\b/i.test(detail))
  if (operand === 'd')
    return [
      { name: 'A', detail: 'The result goes to A.', kind: 'register' },
      { name: 'F', detail: 'The result goes to the register.', kind: 'register' },
    ]
  if (operand === 'b') {
    const bits = bitsOf[operands.split(',')[0].trim().toUpperCase()]
    return bits ? of(bits, 'bit') : own()
  }
  if (operand === 'f')
    return [
      ...of(/^SFR_/, 'register'),
      ...Array.from({ length: 32 }, (_, n): Suggestion => ({
        name: 'SFR_DATA_REG' + n,
        detail: register,
        kind: 'register',
      })),
      ...own(),
    ]
  return own()
}
const bitsOf: Record<string, RegExp> = {
  SFR_STATUS_REG: /^SB_(FLAG|GP|STACK|EN_TOUT)/,
  SFR_TIMER_CTRL: /^SB_(EN_LEVEL|TMR0)/,
  SFR_PORT_DIR: /^SB_PORT_(DIR|PU)/,
  SFR_PORT_IO: /^SB_(PORT_(OUT|IN\d|IN_XOR|XOR)|BIT_RX)/,
  SFR_BIT_CYCLE: /^SB_BIT_TX_O0/,
  SFR_BIT_CONFIG: /^SB_(BIT_TX_EN|BIT_CODE|BIT_CYC)/,
  SFR_SYS_CFG: /^SB_(INT|DATA)/,
}

/** What a PIOC program in Rust can use beside its own names. */
export const builtins = [
  'timing!{ IO0 high: 250..=550 ns; }',
  'mark!(name)',
  'delay_ns(ns)',
  'delay_us(us)',
  'delay_ms(ms)',
  'delay_cycles(clocks)',
  'nop()',
  'sleep()',
  'host::recv()',
  'host::try_recv()',
  'host::send(byte)',
  'host::reply(byte)',
  ...['set_output', 'set_input', 'set_high', 'set_low', 'toggle', 'is_high', 'is_low'].map(
    (name) => `IO0.${name}()`,
  ),
  ...['wait_high', 'wait_low', 'wait_rise', 'wait_fall'].map((name) => `IO0.${name}()`),
  'IO0.set(level)',
  'IO0.set_pull_up(true)',
]
