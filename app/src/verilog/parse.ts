import { isRaw } from './files.ts'
import { parseVhdl } from './vhdl.ts'

export type Kind =
  | 'parameter'
  | 'input'
  | 'output'
  | 'inout'
  | 'signal'
  | 'type'
  | 'constant'
  | 'instance'
  | 'function'
  | 'task'
export type Item = {
  kind: Kind
  name: string
  line: number
  column: number
  /** Its declaration, such as "output reg [7:0] count". */
  signature: string
  /** The bits of a vector, as written, such as "[WIDTH-1:0]". */
  range?: string
  /** What a parameter is set to. */
  value?: string
  /** The type of something in VHDL, such as "unsigned(7 downto 0)". */
  type?: string
  /** The module that an instance is made of. */
  of?: string
  /** An instance's connections, from its name to the closing parenthesis. */
  body?: [number, number]
}
export type Module = {
  kind: 'module' | 'interface' | 'package'
  name: string
  line: number
  column: number
  signature: string
  /** Where it starts and ends in the text. */
  from: number
  to: number
  items: Item[]
}
export type Macro = { name: string; line: number; column: number; signature: string }
export type Source = { tokens: Token[]; modules: Module[]; macros: Macro[] }
export type Token = { text: string; at: number; line: number; column: number }

const words = (text: string) => new Set(text.split(' '))
const directions = words('input output inout ref')
const parameters = words('parameter localparam')
const types = words(
  'wire reg logic bit byte int shortint longint integer time real shortreal realtime string event tri tri0 tri1 triand trior trireg wand wor uwire supply0 supply1 genvar var chandle',
)
const modifiers = words('signed unsigned automatic static const virtual packed scalared vectored')
const ends: Record<string, string> = {
  module: 'endmodule',
  macromodule: 'endmodule',
  interface: 'endinterface',
  package: 'endpackage',
  function: 'endfunction',
  task: 'endtask',
  covergroup: 'endgroup',
  property: 'endproperty',
  sequence: 'endsequence',
  specify: 'endspecify',
  primitive: 'endprimitive',
  class: 'endclass',
  clocking: 'endclocking',
}
const close: Record<string, string> = { '(': ')', '[': ']', '{': '}' }
const reserved = words(
  'alias always always_comb always_ff always_latch assert assign assume begin bind buf bufif0 bufif1 case casex casez cover deassign default defparam disable do edge else end endcase endgenerate final for force foreach forever fork generate if import export initial inside join join_any join_none modport and nand nor not or xor xnor notif0 notif1 negedge posedge pulldown pullup release repeat return typedef enum struct union unique unique0 priority wait while timeunit timeprecision break continue',
)
export const keywords = [
  ...directions,
  ...parameters,
  ...types,
  ...modifiers,
  ...Object.keys(ends),
  ...new Set(Object.values(ends)),
  ...reserved,
]
const known = new Set(keywords)
const name = /^(?:[a-zA-Z_][\w$]*|\\\S+)$/
const isName = (token?: Token) => !!token && name.test(token.text) && !known.has(token.text)

/** Words, numbers and symbols without comments. Directives are left out too. */
function scan(text: string) {
  const tokens: Token[] = []
  const macros: Macro[] = []
  let line = 1
  let start = 0
  const pattern =
    /\n|\/\/.*|\/\*[^]*?(?:\*\/|$)|"(?:\\[^]|[^"\\\n])*"?|\(\*(?!\s*\))[^]*?\*\)|`[a-zA-Z_]\w*|\\\S+|[a-zA-Z_$][\w$]*|\d*\s*'[sS]?[bodhBODH]\s*[\w?]+|'[01xzXZ]\b|\d[\w.]*|::|[^\s]/g
  for (const match of text.matchAll(pattern)) {
    const [word] = match
    const at = match.index
    const token = { text: word, at, line, column: at - start + 1 }
    if (word[0] === '`') {
      if (word === '`define') {
        const rest = text.slice(at).match(/^`define\s+([a-zA-Z_]\w*)(?:[^\\\n]|\\[^])*/)
        if (rest)
          macros.push({
            name: rest[1],
            line,
            column: token.column + rest[0].indexOf(rest[1]),
            signature: rest[0].trim(),
          })
      }
      tokens.push(token)
    } else if (!/^(\n|\/\/|\/\*|"|\(\*)/.test(word)) tokens.push(token)
    for (let i = word.indexOf('\n'); i >= 0; i = word.indexOf('\n', i + 1)) {
      line++
      start = at + i + 1
    }
  }
  return { tokens, macros }
}

const lines = new Set([
  '`define',
  '`include',
  '`timescale',
  '`ifdef',
  '`ifndef',
  '`elsif',
  '`undef',
  '`default_nettype',
  '`line',
  '`pragma',
])

/** The modules of a Verilog file and what they declare, also while it is unfinished. */
export function parse(text: string): Source {
  const { tokens, macros } = scan(text)
  // Directives take the rest of their line.
  const code: Token[] = []
  let skip = 0
  for (const token of tokens) {
    if (token.line === skip) continue
    if (lines.has(token.text)) skip = token.line
    else if (!/^`(?:else|endif|resetall|celldefine|endcelldefine|\w+_keywords)$/.test(token.text))
      code.push(token)
  }
  const modules: Module[] = []
  let i = 0
  let module: Module | undefined
  const word = (n = 0) => code[i + n]?.text

  /** Skip a bracketed group. `i` is at its opening bracket. */
  function group() {
    const stack: string[] = []
    do {
      const text = word()
      if (close[text]) stack.push(close[text])
      else if (text === stack.at(-1)) stack.pop()
      else if (/^end(module|function|task|package|interface)$/.test(text)) return
      i++
    } while (stack.length && i < code.length)
  }
  /** Skip to after the next `;`. */
  function rest() {
    while (i < code.length && word() !== ';' && !/^end(module|package|interface)$/.test(word()))
      if (close[word()]) group()
      else i++
    if (word() === ';') i++
  }
  function statement() {
    while (word() === '@' || word() === '#') {
      i++
      if (word() === '(') group()
      else i++
    }
    const start = word()
    if (start === 'begin' || start === 'fork') {
      let depth = 0
      do {
        if (/^(begin|fork|case[xz]?)$/.test(word())) depth++
        else if (/^(end|join|join_any|join_none|endcase)$/.test(word())) depth--
        else if (/^end(module|function|task)$/.test(word())) return
        i++
      } while (depth && i < code.length)
      if (word() === ':') i += 2
    } else if (/^(if|for|while|repeat|foreach|wait)$/.test(start)) {
      i++
      if (word() === '(') group()
      statement()
      if (start === 'if' && word() === 'else') {
        i++
        statement()
      }
    } else if (/^case[xz]?$/.test(start)) {
      while (i < code.length && !/^end(case|module)$/.test(word())) i++
      if (word() === 'endcase') i++
    } else if (/^(unique0?|priority|forever)$/.test(start)) {
      i++
      statement()
    } else rest()
  }
  const slice = (from: number, to: number) =>
    code[from] && code[to]
      ? text
          .slice(code[from].at, code[to].at + code[to].text.length)
          .replace(/\s+/g, ' ')
          .slice(0, 240)
      : ''

  /**
   * Read one list of declared names, up to `end` or the closing bracket.
   * In a port list a direction or type lasts until the next one.
   */
  function declarations(into: Item[], kind: Kind) {
    let from = i
    let prefix = ''
    let range: string | undefined
    while (i < code.length && ![';', ')'].includes(word())) {
      if (/^end(module|package|interface)$/.test(word())) return
      let last: Token | undefined
      let vector: string | undefined
      let sized = false
      let typed = false
      let own = kind
      const start = i
      while (
        i < code.length &&
        ![',', ';', ')', '='].includes(word()) &&
        !/^end(module|package|interface)$/.test(word())
      ) {
        const token = code[i]
        if (token.text === '[') {
          const open = i
          group()
          if (!last) {
            vector ??= slice(open, i - 1)
            sized = true
          }
          continue
        }
        if (close[token.text]) {
          group()
          continue
        }
        if (directions.has(token.text)) {
          own = token.text === 'ref' ? 'inout' : (token.text as Kind)
          typed = true
        } else if (parameters.has(token.text)) {
          own = token.text === 'parameter' ? 'parameter' : 'constant'
          typed = true
        } else if (types.has(token.text) || modifiers.has(token.text)) typed = true
        else if (isName(token)) {
          // `state_t next`: the first name was a type.
          if (last) typed = true
          last = token
        }
        i++
      }
      if (typed || sized) {
        kind = own
        range = vector
        from = start
      }
      let value: string | undefined
      let end = i - 1
      if (word() === '=') {
        const first = i + 1
        while (i < code.length && ![',', ';', ')'].includes(word()))
          if (close[word()]) group()
          else i++
        value = slice(first, i - 1)
        end = i - 1
      }
      if (last) {
        if (from === start) prefix = text.slice(code[start].at, last.at)
        into.push({
          kind,
          name: last.text,
          line: last.line,
          column: last.column,
          signature: (prefix.replace(/\s+/g, ' ') + slice(code.indexOf(last, start), end)).trim(),
          ...(range && { range: range.replace(/\s+/g, '') }),
          ...(value !== undefined && { value }),
        })
      }
      if (word() === ',') i++
    }
  }
  function declare(items: Item[], kind: Kind) {
    declarations(items, kind)
    if (word() === ';' || word() === ')') i++
  }
  function typedef(items: Item[]) {
    const start = i++
    let end = i
    while (i < code.length && word() !== ';' && !/^end(module|package)$/.test(word())) {
      if (word() === '{') {
        const enumeration = code.slice(start, i).some((t) => t.text === 'enum')
        const open = i
        group()
        if (enumeration)
          for (let k = open + 1, depth = 0; k < i - 1; k++) {
            const { text } = code[k]
            if (close[text]) depth++
            else if (Object.values(close).includes(text)) depth--
            else if (!depth && isName(code[k]) && ['{', ','].includes(code[k - 1].text))
              items.push({ kind: 'constant', ...pick(code[k]), signature: slice(start, i - 1) })
          }
        continue
      }
      if (isName(code[i])) end = i
      i++
    }
    if (isName(code[end]) && start !== end)
      items.push({ kind: 'type', ...pick(code[end]), signature: slice(start, end) })
    i++
  }
  const pick = (token: Token) => ({ name: token.text, line: token.line, column: token.column })

  while (i < code.length) {
    const token = code[i]
    const { text: at } = token
    if (/^(macromodule|module|interface|package)$/.test(at)) {
      const start = i++
      while (modifiers.has(word())) i++
      const named = code[i]
      if (!isName(named)) continue
      module = {
        kind: at === 'macromodule' ? 'module' : (at as Module['kind']),
        ...pick(named),
        signature: slice(start, i),
        from: token.at,
        to: text.length,
        items: [],
      }
      modules.push(module)
      i++
      while (word() === 'import') rest()
      if (word() === '#') {
        i++
        if (word() === '(') {
          i++
          declare(module.items, 'parameter')
        }
      }
      if (word() === '(') {
        i++
        const ports: Item[] = []
        declare(ports, 'signal')
        // A list of bare names: the body declares their directions.
        if (ports.some((p) => p.kind !== 'signal' || p.signature !== p.name))
          module.items.push(...ports)
      }
      if (word() === ';') i++
    } else if (/^end(module|interface|package)$/.test(at)) {
      if (module) module.to = token.at + at.length
      module = undefined
      i++
    } else if (at === 'function' || at === 'task') {
      const start = i
      while (i < code.length && word() !== ';' && word() !== '(' && word() !== ends[at]) i++
      const named = code[i - 1]
      if (word() === '(') group()
      if (isName(named))
        module?.items.push({ kind: at, ...pick(named), signature: slice(start, i - 1) })
      while (i < code.length && word() !== ends[at] && word() !== 'endmodule') i++
      if (word() === ends[at]) i++
    } else if (ends[at]) {
      while (i < code.length && word() !== ends[at] && word() !== 'endmodule') i++
      if (word() === ends[at]) i++
    } else if (!module) i++
    else if (at === 'typedef') typedef(module.items)
    else if (directions.has(at) || parameters.has(at) || types.has(at)) {
      const ports: Item[] = []
      declare(ports, 'signal')
      for (const item of ports) {
        // `output q; reg q;` declares one port.
        const port = module.items.find((p) => p.name === item.name)
        if (port && /put$|^inout$/.test(port.kind)) port.signature += ', ' + item.signature
        else module.items.push(item)
      }
    } else if (/^(always(_comb|_ff|_latch)?|initial|final)$/.test(at)) {
      i++
      statement()
    } else if (/^(if|for|case[xz]?)$/.test(at)) {
      // Blocks of a generate can declare and instantiate too.
      i++
      if (word() === '(') group()
    } else if (at === 'begin' || at === 'end') {
      i++
      if (word() === ':') i += 2
    } else if (isName(token)) {
      const start = i++
      if (word() === '#') {
        i++
        if (word() === '(') group()
        else i++
      }
      if (word() === '::') {
        i += 2
      }
      const named = code[i]
      if (isName(named) && (word(1) === '(' || word(1) === '[')) {
        i++
        const array = i
        if (word() === '[') group()
        if (word() === '(') {
          const from = code[i].at
          group()
          module.items.push({
            kind: 'instance',
            ...pick(named),
            signature: slice(start, array - 1),
            of: at,
            body: [token.at, code[i - 1].at],
          })
          // `edges a (...), b (...);`
          while (word() === ',' && isName(code[i + 1]) && word(2) === '(') {
            const next = code[++i]
            i++
            group()
            module.items.push({
              kind: 'instance',
              ...pick(next),
              signature: at + ' ' + next.text,
              of: at,
              body: [from, code[i - 1].at],
            })
          }
          continue
        }
        i = start
        declare(module.items, 'signal')
      } else if (isName(named)) {
        i = start
        declare(module.items, 'signal')
      } else if (word() !== ':') rest()
    } else if (reserved.has(at) && !/^(generate|endgenerate|else|endcase|default)$/.test(at)) rest()
    else i++
  }
  return { tokens, modules, macros }
}

const parsed = new Map<string, { text: string; source: Source }>()
/** `parse`, which remembers the last text of each file. */
export function parseFile(path: string, text: string) {
  let last = parsed.get(path)
  if (last?.text !== text) {
    const source = isRaw(path, text) ? parseVhdl(text) : parse(text)
    parsed.set(path, (last = { text, source }))
  }
  return last!.source
}
