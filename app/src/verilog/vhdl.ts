import type { Item, Kind, Module, Source, Token } from './parse.ts'

const words = (text: string) => text.split(' ')
export const keywords = words(
  'abs access after alias all and architecture array assert assume attribute begin block body buffer bus case component configuration constant context cover default disconnect downto else elsif end entity exit file for force function generate generic group guarded if impure in inertial inout is label library linkage literal loop map mod nand new next nor not null of on open or others out package parameter port postponed procedure process protected pure range record register reject release rem report restrict return rol ror select severity shared signal sla sll sra srl subtype then to transport type unaffected units until use variable wait when while with xnor xor',
)
const known = new Set(keywords)

/** What the standard libraries declare, which every design uses. */
export const standard: [name: string, signature: string, kind: 'type' | 'function'][] = [
  ['std_logic', "type std_logic: '0', '1', 'Z', 'X', 'U', '-', 'L', 'H' or 'W'", 'type'],
  ['std_logic_vector', 'type std_logic_vector is array (natural range <>) of std_logic', 'type'],
  ['unsigned', 'type unsigned is array (natural range <>) of std_logic, a number', 'type'],
  ['signed', 'type signed is array (natural range <>) of std_logic, a number with a sign', 'type'],
  ['integer', 'type integer is range -2147483648 to 2147483647', 'type'],
  ['natural', "subtype natural is integer range 0 to integer'high", 'type'],
  ['positive', "subtype positive is integer range 1 to integer'high", 'type'],
  ['boolean', 'type boolean is (false, true)', 'type'],
  ['bit', "type bit is ('0', '1')", 'type'],
  ['bit_vector', 'type bit_vector is array (natural range <>) of bit', 'type'],
  ['character', 'type character is one letter of a string', 'type'],
  ['string', 'type string is array (positive range <>) of character', 'type'],
  ['real', 'type real is a number with a fraction, for simulations', 'type'],
  ['time', 'type time, such as 10 ns', 'type'],
  ['rising_edge', 'function rising_edge(signal s : std_logic) return boolean', 'function'],
  ['falling_edge', 'function falling_edge(signal s : std_logic) return boolean', 'function'],
  ['to_unsigned', 'function to_unsigned(value, length : natural) return unsigned', 'function'],
  ['to_signed', 'function to_signed(value : integer; length : natural) return signed', 'function'],
  ['to_integer', 'function to_integer(value : unsigned or signed) return integer', 'function'],
  ['resize', 'function resize(value : unsigned or signed; length : natural)', 'function'],
  ['shift_left', 'function shift_left(value : unsigned or signed; count : natural)', 'function'],
  ['shift_right', 'function shift_right(value : unsigned or signed; count : natural)', 'function'],
  ['rotate_left', 'function rotate_left(value : unsigned or signed; count : natural)', 'function'],
  [
    'rotate_right',
    'function rotate_right(value : unsigned or signed; count : natural)',
    'function',
  ],
  ['to_string', 'function to_string(value) return string', 'function'],
  ['to_hstring', 'function to_hstring(value : std_logic_vector) return string', 'function'],
  ['minimum', 'function minimum(a, b) returns the smaller one', 'function'],
  ['maximum', 'function maximum(a, b) returns the larger one', 'function'],
]

/** Statements to start from. */
export const snippets: [name: string, detail: string, snippet: string][] = [
  [
    'process',
    'Registers that change with a clock',
    'process (${1:clk})\nbegin\n  if rising_edge(${1:clk}) then\n    $0\n  end if;\nend process;',
  ],
  ['process all', 'Logic without registers', 'process (all)\nbegin\n  $0\nend process;'],
  ['if', 'A choice', 'if ${1:condition} then\n  $0\nend if;'],
  [
    'case',
    'A choice between values',
    'case ${1:value} is\n  when ${2:choice} => $0\n  when others => null;\nend case;',
  ],
  ['for', 'A loop', 'for ${1:i} in ${2:0} to ${3:7} loop\n  $0\nend loop;'],
  [
    'entity',
    'An entity with its architecture',
    'entity ${1:name} is\n  port (\n    clk : in std_logic$2\n  );\nend entity;\n\narchitecture rtl of ${1:name} is\nbegin\n  $0\nend architecture;',
  ],
  [
    'library',
    'The types that every design uses',
    'library ieee;\nuse ieee.std_logic_1164.all;\nuse ieee.numeric_std.all;\n',
  ],
]

/** Whether two names are the same, whatever their capitals. */
export const same = (a = '', b = '') => a.toLowerCase() === b.toLowerCase()

/** Words, numbers and symbols without comments and texts. */
function scan(text: string) {
  const tokens: Token[] = []
  let line = 1
  let start = 0
  const pattern =
    /\n|--.*|\/\*[^]*?(?:\*\/|$)|(?:\d*[sSuU]?[xXbBoOdD])?"(?:""|[^"\n])*"?|\\[^\\\n]+\\|[a-zA-Z]\w*|\d[\w.#]*(?:[eE][+-]?\d+)?|\*\*|:=|<=|=>|\/=|>=|<>|\?\/?[=<>]+|'|[^\s]/g
  for (let match = pattern.exec(text); match; match = pattern.exec(text)) {
    let [word] = match
    const at = match.index
    // `'1'` is a value, and `clk'event` is about the clock.
    if (
      word === "'" &&
      text[at + 2] === "'" &&
      !/^([\w\\].*|\))$/.test(tokens.at(-1)?.text ?? '')
    ) {
      word = text.slice(at, at + 3)
      pattern.lastIndex = at + 3
    }
    if (!/^(\n|--|\/\*|(\d*[suSU]?[xbodXBOD])?")/.test(word))
      tokens.push({ text: word, at, line, column: at - start + 1 })
    for (let i = word.indexOf('\n'); i >= 0; i = word.indexOf('\n', i + 1)) {
      line++
      start = at + i + 1
    }
  }
  return tokens
}

const directions: Record<string, Kind> = {
  in: 'input',
  out: 'output',
  buffer: 'output',
  inout: 'inout',
}

/** The entities and packages of a VHDL file and what they declare, also while it is unfinished. */
export function parseVhdl(text: string): Source {
  const tokens = scan(text)
  const modules: Module[] = []
  let module: Module | undefined
  let i = 0
  const word = (n = 0) => tokens[i + n]?.text.toLowerCase() ?? ''
  const isName = (token?: Token) =>
    !!token && /^[a-zA-Z\\]/.test(token.text) && !known.has(token.text.toLowerCase())
  const pick = (token: Token) => ({ name: token.text, line: token.line, column: token.column })
  const slice = (from: number, to: number) =>
    tokens[from] && tokens[to]
      ? text
          .slice(tokens[from].at, tokens[to].at + tokens[to].text.length)
          .replace(/--.*/g, '')
          .replace(/\s+/g, ' ')
          .slice(0, 240)
      : ''
  /** Skip a group in parentheses. `i` is at the first one. */
  function group() {
    let depth = 0
    do {
      if (word() === '(') depth++
      else if (word() === ')') depth--
      i++
    } while (depth && i < tokens.length)
  }
  /** Skip to one of `ends`, outside parentheses. */
  function until(...ends: string[]) {
    while (i < tokens.length && !ends.includes(word()) && word() !== 'end')
      if (word() === '(') group()
      else i++
  }
  /** `a, b : in std_logic := '0'` up to `;` or the closing parenthesis. */
  function declaration(into: Item[], kind: Kind) {
    const start = i
    if (/^(signal|constant|variable|shared|file)$/.test(word())) i++
    if (word() === 'variable') i++
    const names: Token[] = []
    while (isName(tokens[i])) {
      names.push(tokens[i++])
      if (word() !== ',') break
      i++
    }
    if (word() !== ':') return until(';', ')')
    i++
    const direction = Object.hasOwn(directions, word()) ? directions[word()] : undefined
    if (direction) i++
    const first = i
    until(';', ')', ':=')
    const type = slice(first, i - 1)
    let value: string | undefined
    if (word() === ':=') {
      const from = ++i
      until(';', ')')
      value = slice(from, i - 1)
    }
    const head = names[0] && slice(start, tokens.indexOf(names[0]) - 1)
    for (const name of names) {
      const mode = direction ? slice(first - 1, first - 1).toLowerCase() + ' ' : ''
      const start = value === undefined ? '' : ' := ' + value
      into.push({
        kind: direction ?? kind,
        ...pick(name),
        signature: `${head ? head + ' ' : ''}${name.text} : ${mode}${type}${start}`,
        type,
        ...(/^\w+ ?\(.*\)$/.test(type) && { range: type.replace(/^\w+ ?/, '') }),
        ...(value !== undefined && { value }),
      })
    }
  }
  /** A list in parentheses. `i` is at the first one. */
  function list(into: Item[], kind: Kind) {
    i++
    while (i < tokens.length && word() !== ')' && word() !== 'end') {
      const before = i
      declaration(into, kind)
      if (word() === ';' || i === before) i++
    }
    if (word() === ')') i++
  }
  /** Skip the declarations and statements of a function. `i` is after `is`. */
  function body() {
    let depth = 0
    for (; i < tokens.length; i++) {
      const at = word()
      if (at === 'end') {
        if (!depth--) return
        i++
      } else if (/^(if|case|loop|record|units|protected)$/.test(at)) depth++
      else if (/^(architecture|entity|package)$/.test(at) && word(-1) === ';') return
    }
  }
  /** The entity that an architecture or a package body belongs to. */
  function open(kind: Module['kind'], name: Token, signature: string, from: Token) {
    const same = modules.find((m) => m.name.toLowerCase() === name.text.toLowerCase())
    if (module && module !== same) module.to = from.at
    if (same) {
      same.to = text.length
      return (module = same)
    }
    module = { kind, ...pick(name), signature, from: from.at, to: text.length, items: [] }
    modules.push(module)
  }

  while (i < tokens.length) {
    const token = tokens[i]
    const at = word()
    if (word(-1) === 'end') {
      // `end entity fifo;`
      if (/^(entity|architecture|package)$/.test(at) || !module)
        while (i < tokens.length && word() !== ';') i++
      i++
    } else if (at === 'entity' && isName(tokens[i + 1]) && word(2) === 'is') {
      open('module', tokens[i + 1], slice(i, i + 1), token)
      i += 3
    } else if (at === 'architecture' && word(2) === 'of' && isName(tokens[i + 3])) {
      open('module', tokens[i + 3], slice(i, i + 3), token)
      i += 5
    } else if (at === 'package') {
      const name = i + (word(1) === 'body' ? 2 : 1)
      if (isName(tokens[name])) open('package', tokens[name], slice(i, name), token)
      i = name + 2
    } else if (!module) i++
    else if (at === 'generic' && word(1) === '(') {
      i++
      list(module.items, 'parameter')
    } else if (at === 'port' && word(1) === '(') {
      i++
      list(module.items, 'signal')
    } else if (/^(signal|constant|variable|shared)$/.test(at))
      declaration(module.items, at === 'constant' ? 'constant' : 'signal')
    else if ((at === 'type' || at === 'subtype') && isName(tokens[i + 1])) {
      const start = i
      const name = tokens[i + 1]
      i += 3
      const values: Token[] = []
      if (word() === '(')
        for (let k = i + 1; k < tokens.length && tokens[k].text !== ')'; k++)
          if (isName(tokens[k])) values.push(tokens[k])
      if (word() === 'record') {
        while (i < tokens.length && word() !== 'end') i++
        i += 2
      } else until(';')
      const signature = slice(start, i - 1)
      module.items.push({ kind: 'type', ...pick(name), signature })
      for (const value of values)
        module.items.push({ kind: 'constant', ...pick(value), signature, type: name.text })
    } else if (at === 'component' || (at === 'attribute' && isName(tokens[i + 1]))) {
      // The entity has the same ports.
      if (at === 'component') while (i < tokens.length && word() !== 'end') i++
      else until(';')
      i += at === 'component' ? 2 : 0
    } else if (at === 'alias' && isName(tokens[i + 1])) {
      const start = i
      until(';')
      module.items.push({
        kind: 'signal',
        ...pick(tokens[start + 1]),
        signature: slice(start, i - 1),
      })
    } else if (at === 'function' || at === 'procedure') {
      const start = i++
      const name = tokens[i++]
      if (word() === '(') group()
      until(';', 'is')
      const kind = at === 'function' ? 'function' : 'task'
      if (
        isName(name) &&
        !module.items.some((item) => item.name === name.text && item.kind === kind)
      )
        module.items.push({ kind, ...pick(name), signature: slice(start, i - 1) })
      if (word() === 'is' && word(1) !== 'new') {
        i++
        body()
        until(';')
        while (i < tokens.length && word() !== ';') i++
      }
    } else if (isName(token) && word(1) === ':' && word(-1) !== ',') {
      // `buffer_1 : entity work.fifo generic map (...) port map (...);`
      const start = i
      i += 2
      if (/^(entity|component|configuration)$/.test(word())) i++
      else if (!isName(tokens[i])) continue
      let name = tokens[i++]
      while (word() === '.') {
        name = tokens[i + 1]
        i += 2
      }
      if (word() === '(') group()
      const maps = /^(generic|port)$/.test(word()) && word(1) === 'map'
      if (!name || (!maps && word() !== ';')) continue
      while (/^(generic|port)$/.test(word()) && word(1) === 'map') {
        i += 2
        if (word() === '(') group()
      }
      const last = tokens[Math.min(i, tokens.length) - 1]
      module.items.push({
        kind: 'instance',
        ...pick(token),
        signature: `${token.text} : entity work.${name.text}`,
        of: name.text,
        body: [tokens[start].at, last.at],
      })
    } else i++
  }
  // Capitals don't matter, so every name gets those of its declaration.
  const shared = [...modules, ...modules.flatMap((m) => (m.kind === 'package' ? m.items : []))]
  const spelled = (items: { name: string }[]) =>
    new Map(items.map(({ name }) => [name.toLowerCase(), name] as const))
  const everywhere = spelled(shared)
  let n = 0
  for (const module of [...modules].sort((a, b) => a.from - b.from)) {
    const own = spelled(module.items)
    for (; n < tokens.length && tokens[n].at < module.to; n++) {
      const name = tokens[n].text.toLowerCase()
      tokens[n].text = own.get(name) ?? everywhere.get(name) ?? tokens[n].text
    }
  }
  return { tokens, modules, macros: [] }
}

/** The lines that make the libraries' names visible, before the first design. */
export const context = (text: string) =>
  text
    .replace(/--.*/g, '')
    .match(/^\s*((library|use|context)\b[^;]*;\s*)+/i)?.[0]
    .trim()
    .replace(/[^\S\n]+/g, ' ')
