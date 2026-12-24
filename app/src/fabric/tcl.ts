// The Tcl that crates/weird-agrv2k/data/synth uses, so the browser runs the
// same synthesis script as the desktop toolchain. Browser Yosys has no Tcl.
// Each `yosys` command is yielded to the caller, which runs it and resumes.
export type Value = string | Value[]
export type Host = {
  env: Record<string, string>
  read: (path: string) => string
  write: (path: string, text: string) => void
  remove: (path: string) => void
  print: (text: string) => void
}
type Run<T = Value> = Generator<string[], T, void>
type Part = { text: string } | { name: Part[]; index?: Part[] } | { script: string }
type Word = { parts: Part[]; expand: boolean }
type Frame = { vars: Map<string, Value>; script: string }
type Expr = (frame: Frame) => Run

class Return {
  value: Value
  constructor(value: Value) {
    this.value = value
  }
}
const Continue = Symbol('continue')
const Break = Symbol('break')
const fail = (message: string): never => {
  throw Error(message)
}

const escapes: Record<string, string> = { n: '\n', t: '\t', r: '\r', '\n': ' ' }
const unescape = (c: string) => escapes[c] ?? c

function close(text: string, at: number, open: string, end: string) {
  let depth = 0
  for (let i = at; i < text.length; i++) {
    if (text[i] === '\\') i++
    else if (text[i] === open) depth++
    else if (text[i] === end && !--depth) return i
  }
  return fail('Unbalanced ' + open + ' in Tcl script')
}

// Substitutions in text[at..], up to a character `stop` accepts.
function substitute(text: string, at: number, stop: (c: string) => boolean): [Part[], number] {
  const parts: Part[] = []
  let plain = ''
  const flush = () => {
    if (plain) parts.push({ text: plain })
    plain = ''
  }
  let i = at
  while (i < text.length && !stop(text[i])) {
    const c = text[i]
    if (c === '\\') {
      plain += unescape(text[i + 1])
      i += 2
    } else if (c === '[') {
      const end = close(text, i, '[', ']')
      flush()
      parts.push({ script: text.slice(i + 1, end) })
      i = end + 1
    } else if (c === '$') {
      const name = /^\$(?:\{([^}]*)\}|((?:::)?\w+(?:::\w+)*))/.exec(text.slice(i, i + 200))
      if (!name) {
        plain += c
        i++
        continue
      }
      flush()
      i += name[0].length
      let index: Part[] | undefined
      if (name[2] && text[i] === '(') {
        ;[index, i] = substitute(text, i + 1, (c) => c === ')')
        i++
      }
      parts.push({ name: [{ text: name[1] ?? name[2] }], index })
    } else {
      plain += c
      i++
    }
  }
  flush()
  return [parts, i]
}

const parsed = new Map<string, Word[][]>()
function parse(text: string): Word[][] {
  const known = parsed.get(text)
  if (known) return known
  const commands: Word[][] = []
  let words: Word[] = []
  let i = 0
  const finish = () => {
    if (words.length) commands.push(words)
    words = []
  }
  while (i < text.length) {
    const c = text[i]
    if (c === '\n' || c === ';') {
      finish()
      i++
    } else if (c === '\\' && text[i + 1] === '\n') i += 2
    else if (/\s/.test(c)) i++
    else if (c === '#' && !words.length) {
      while (i < text.length && text[i] !== '\n') i += text[i] === '\\' ? 2 : 1
    } else {
      const expand = text.startsWith('{*}', i) && !/\s/.test(text[i + 3] ?? ' ')
      if (expand) i += 3
      let parts: Part[]
      if (text[i] === '{') {
        const end = close(text, i, '{', '}')
        parts = [{ text: text.slice(i + 1, end).replace(/\\\n\s*/g, ' ') }]
        i = end + 1
      } else if (text[i] === '"') {
        ;[parts, i] = substitute(text, i + 1, (c) => c === '"')
        i++
      } else [parts, i] = substitute(text, i, (c) => /[\s;]/.test(c))
      words.push({ parts, expand })
    }
  }
  finish()
  parsed.set(text, commands)
  return commands
}

const quote = (text: string) =>
  text === '' || (/[\s{}[\]$"\;]/.test(text) && !/[{}\\]/.test(text))
    ? '{' + text + '}'
    : text.replace(/[\s{}[\]$"\;]/g, (c) => (c === '\n' ? '\\n' : '\\' + c))
export const string = (value: Value): string =>
  typeof value === 'string' ? value : value.map((v) => quote(string(v))).join(' ')
export function list(value: Value): Value[] {
  if (typeof value !== 'string') return value
  const items: string[] = []
  let i = 0
  while (true) {
    while (/\s/.test(value[i] ?? '')) i++
    if (i >= value.length) return items
    if (value[i] === '{') {
      const end = close(value, i, '{', '}')
      items.push(value.slice(i + 1, end))
      i = end + 1
      continue
    }
    const quoted = value[i] === '"'
    if (quoted) i++
    let item = ''
    while (i < value.length && !(quoted ? value[i] === '"' : /\s/.test(value[i]))) {
      if (value[i] === '\\') item += unescape(value[++i] ?? '')
      else item += value[i]
      i++
    }
    if (quoted) i++
    items.push(item)
  }
}

// `lsort -dictionary`: case-insensitive, with runs of digits as numbers.
export function dictionary(a: string, b: string) {
  const digit = (c: string | undefined) => c !== undefined && c >= '0' && c <= '9'
  const code = (c: string | undefined) => c?.codePointAt(0) ?? 0
  let i = 0
  let j = 0
  let tie = 0
  while (true) {
    if (digit(a[i]) && digit(b[j])) {
      let zeros = 0
      for (; b[j] === '0' && digit(b[j + 1]); j++) zeros--
      for (; a[i] === '0' && digit(a[i + 1]); i++) zeros++
      tie ||= zeros
      let difference = 0
      while (true) {
        difference ||= code(a[i]) - code(b[j])
        i++
        j++
        if (!digit(b[j])) {
          if (digit(a[i])) return 1
          if (difference) return difference
          break
        }
        if (!digit(a[i])) return -1
      }
      continue
    }
    if (i >= a.length || j >= b.length) return code(a[i]) - code(b[j]) || tie
    const left = a[i].toLowerCase()
    const right = b[j].toLowerCase()
    if (left !== right) return code(left) - code(right)
    if (a[i] !== b[j]) tie ||= a[i] !== left ? -1 : 1
    i++
    j++
  }
}

const numeric = (value: Value) => {
  const text = string(value).trim()
  return text !== '' && !Number.isNaN(Number(text)) ? Number(text) : undefined
}
const truth = (value: Value) => {
  const number = numeric(value)
  if (number !== undefined) return number !== 0
  const text = string(value)
  if (text === 'true' || text === 'false') return text === 'true'
  return fail('Expected a boolean, got ' + text)
}
const flag = (value: boolean) => (value ? '1' : '0')
const levels = [
  ['||'],
  ['&&'],
  ['eq', 'ne', 'in', 'ni'],
  ['==', '!='],
  ['<=', '>=', '<', '>'],
  ['+', '-'],
  ['*', '/', '%'],
]

export class Tcl {
  private globals: Frame = { vars: new Map(), script: '' }
  private procs = new Map<string, { params: string[]; body: string }>()
  private files = new Map<string, { path: string; lines?: string[]; text: string }>()
  private expressions = new Map<string, Expr>()
  private opened = 0
  private host: Host
  constructor(host: Host) {
    this.host = host
    for (const [name, value] of Object.entries(host.env))
      this.globals.vars.set('env(' + name + ')', value)
  }

  *source(path: string): Run {
    const outer = this.globals.script
    this.globals.script = path
    try {
      return yield* this.run(this.host.read(path), this.globals)
    } finally {
      this.globals.script = outer
    }
  }

  private slot(name: string, frame: Frame): [Map<string, Value>, string] {
    return name.startsWith('::') ? [this.globals.vars, name.slice(2)] : [frame.vars, name]
  }
  private get(name: string, frame: Frame): Value {
    const [vars, key] = this.slot(name, frame)
    return vars.get(key) ?? fail('Can\'t read "' + name + '": no such variable')
  }
  private set(name: string, value: Value, frame: Frame) {
    const [vars, key] = this.slot(name, frame)
    vars.set(key, value)
    return value
  }

  private *join(parts: Part[], frame: Frame): Run {
    const values: Value[] = []
    for (const part of parts) {
      if ('text' in part) values.push(part.text)
      else if ('script' in part) values.push(yield* this.run(part.script, frame))
      else {
        const name = string(yield* this.join(part.name, frame))
        const index = part.index && string(yield* this.join(part.index, frame))
        values.push(this.get(index === undefined ? name : name + '(' + index + ')', frame))
      }
    }
    return values.length === 1 ? values[0] : values.map(string).join('')
  }

  private *run(script: string, frame: Frame): Run {
    let result: Value = ''
    for (const words of parse(script)) {
      const args: Value[] = []
      for (const word of words) {
        const value = yield* this.join(word.parts, frame)
        if (word.expand) args.push(...list(value))
        else args.push(value)
      }
      if (args.length) result = yield* this.command(string(args[0]), args.slice(1), frame)
    }
    return result
  }

  private *loop(body: Value, frame: Frame): Run<boolean> {
    try {
      yield* this.run(string(body), frame)
    } catch (signal) {
      if (signal === Break) return false
      if (signal !== Continue) throw signal
    }
    return true
  }

  private *expr(text: string, frame: Frame): Run {
    let expression = this.expressions.get(text)
    if (!expression) this.expressions.set(text, (expression = this.compile(text)))
    return yield* expression(frame)
  }

  private compile(text: string): Expr {
    const self = this
    let i = 0
    const space = () => {
      while (/\s/.test(text[i] ?? '')) i++
    }
    function operator(names: string[]) {
      space()
      const name = names.find((n) => text.startsWith(n, i))
      if (!name || (/[a-z]/.test(name) && /\w/.test(text[i + name.length] ?? ''))) return
      i += name.length
      return name
    }
    function binary(level: number): Expr {
      if (level === levels.length) return unary()
      let left = binary(level + 1)
      for (let name; (name = operator(levels[level]));) {
        const a = left
        const b = binary(level + 1)
        const op = name
        left = function* (frame) {
          const x = yield* a(frame)
          if (op === '&&') return flag(truth(x) && truth(yield* b(frame)))
          if (op === '||') return flag(truth(x) || truth(yield* b(frame)))
          return apply(op, x, yield* b(frame))
        }
      }
      return left
    }
    function unary(): Expr {
      const name = operator(['!', '-'])
      if (!name) return primary()
      const value = unary()
      return function* (frame) {
        const x = yield* value(frame)
        return name === '!' ? flag(!truth(x)) : String(-(numeric(x) ?? fail('Expected a number')))
      }
    }
    function primary(): Expr {
      space()
      if (text[i] === '(') {
        i++
        const inner = binary(0)
        space()
        if (text[i++] !== ')') fail('Expected ) in ' + text)
        return inner
      }
      if (text[i] === '{') {
        const end = close(text, i, '{', '}')
        const value = text.slice(i + 1, end)
        i = end + 1
        return function* () {
          return value
        }
      }
      let parts: Part[]
      if (text[i] === '"') {
        ;[parts, i] = substitute(text, i + 1, (c) => c === '"')
        i++
        if (!parts.length) parts = [{ text: '' }]
      } else {
        const number = /^(?:\d+\.?\d*|true|false)/.exec(text.slice(i))
        if (number) {
          parts = [{ text: number[0] }]
          i += number[0].length
        } else {
          if (text[i] !== '$' && text[i] !== '[') fail('Unexpected expression: ' + text)
          const start = i
          ;[parts] = substitute(text, i, () => false)
          parts = parts.slice(0, 1)
          // One variable or command. Find where it ends.
          if (text[i] === '[') i = close(text, i, '[', ']') + 1
          else {
            i += /^\$(?:\{[^}]*\}|(?:::)?\w+(?:::\w+)*)/.exec(text.slice(start))![0].length
            if (text[i] === '(') i = close(text, i, '(', ')') + 1
          }
        }
      }
      return (frame) => self.join(parts, frame)
    }
    function apply(op: string, a: Value, b: Value): Value {
      if (op === 'eq') return flag(string(a) === string(b))
      if (op === 'ne') return flag(string(a) !== string(b))
      if (op === 'in') return flag(list(b).some((v) => string(v) === string(a)))
      if (op === 'ni') return flag(!list(b).some((v) => string(v) === string(a)))
      const x = numeric(a)
      const y = numeric(b)
      if (x === undefined || y === undefined) {
        if (op === '==') return flag(string(a) === string(b))
        if (op === '!=') return flag(string(a) !== string(b))
        return fail('Expected numbers around ' + op)
      }
      switch (op) {
        case '==':
          return flag(x === y)
        case '!=':
          return flag(x !== y)
        case '<':
          return flag(x < y)
        case '>':
          return flag(x > y)
        case '<=':
          return flag(x <= y)
        case '>=':
          return flag(x >= y)
        case '+':
          return String(x + y)
        case '-':
          return String(x - y)
        case '*':
          return String(x * y)
        case '%':
          return String(x - y * Math.floor(x / y))
        default:
          return String(Number.isInteger(x) && Number.isInteger(y) ? Math.floor(x / y) : x / y)
      }
    }
    const expression = binary(0)
    space()
    if (i < text.length) fail('Unexpected text in expression: ' + text)
    return expression
  }

  private *command(name: string, args: Value[], frame: Frame): Run {
    const text = args.map((v) => (typeof v === 'string' ? v : ''))
    const s = (index: number) => string(args[index] ?? '')
    switch (name) {
      case 'yosys':
        yield args.map(string)
        return ''
      case 'set':
        return args.length > 1 ? this.set(s(0), args[1], frame) : this.get(s(0), frame)
      case 'if': {
        let i = 0
        while (true) {
          if (truth(yield* this.expr(s(i), frame))) return yield* this.run(s(i + 1), frame)
          i += 2
          if (i >= args.length) return ''
          if (text[i] === 'else') return yield* this.run(s(i + 1), frame)
          i++
        }
      }
      case 'expr':
        return yield* this.expr(args.map(string).join(' '), frame)
      case 'while':
        while (truth(yield* this.expr(s(0), frame))) if (!(yield* this.loop(args[1], frame))) break
        return ''
      case 'for':
        yield* this.run(s(0), frame)
        while (truth(yield* this.expr(s(1), frame))) {
          if (!(yield* this.loop(args[3], frame))) break
          yield* this.run(s(2), frame)
        }
        return ''
      case 'foreach':
        for (const item of list(args[1])) {
          this.set(s(0), item, frame)
          if (!(yield* this.loop(args[2], frame))) break
        }
        return ''
      case 'continue':
        throw Continue
      case 'break':
        throw Break
      case 'proc':
        this.procs.set(s(0), { params: list(args[1]).map(string), body: s(2) })
        return ''
      case 'return':
        throw new Return(args[0] ?? '')
      case 'error':
        return fail(s(0))
      case 'try': {
        const end = args.findIndex((_, i) => text[i] === 'finally')
        try {
          return yield* this.run(s(0), frame)
        } finally {
          if (end > 0) yield* this.run(s(end + 1), frame)
        }
      }
      case 'source':
        return yield* this.source(s(0))
      case 'incr':
        return this.set(
          s(0),
          String(Number(this.get(s(0), frame)) + Number(args.length > 1 ? s(1) : 1)),
          frame,
        )
      case 'list':
        return args
      case 'concat':
        return args.flatMap(list)
      case 'lappend': {
        const [vars, key] = this.slot(s(0), frame)
        return this.set(s(0), [...list(vars.get(key) ?? ''), ...args.slice(1)], frame)
      }
      case 'lindex':
        return list(args[0])[Number(s(1))] ?? ''
      case 'llength':
        return String(list(args[0]).length)
      case 'lassign': {
        const items = list(args[0])
        args.slice(1).forEach((v, i) => this.set(string(v), items[i] ?? '', frame))
        return items.slice(args.length - 1)
      }
      case 'lsearch':
        if (text[0] !== '-exact') break
        return String(list(args[1]).findIndex((v) => string(v) === s(2)))
      case 'lsort': {
        const items = list(args.at(-1)!).map(string)
        if (text[0] === '-dictionary' && args.length === 2) return items.sort(dictionary)
        if (args.length === 1) return items.sort((a, b) => (a < b ? -1 : a > b ? 1 : 0))
        break
      }
      case 'split': {
        const separators = args.length > 1 ? s(1) : ' \t\n\r'
        const items = ['']
        for (const c of s(0)) {
          if (separators.includes(c)) items.push('')
          else items[items.length - 1] += c
        }
        return s(0) ? items : []
      }
      case 'join':
        return list(args[0])
          .map(string)
          .join(args.length > 1 ? s(1) : ' ')
      case 'string':
        if (text[0] === 'trim') return s(1).trim()
        if (text[0] === 'length') return String(s(1).length)
        if (text[0] === 'is' && text[1] === 'integer')
          return flag(/^\s*[+-]?(\d+|0x[\da-f]+)\s*$/i.test(s(args.length - 1)))
        if (text[0] === 'map') {
          const pairs = list(args[1]).map(string)
          let result = ''
          for (let i = 0; i < s(2).length;) {
            const at = pairs.findIndex((from, n) => !(n % 2) && s(2).startsWith(from, i))
            result += at < 0 ? s(2)[i] : pairs[at + 1]
            i += at < 0 ? 1 : pairs[at].length
          }
          return result
        }
        break
      case 'info': {
        if (text[0] === 'script') return this.globals.script
        if (text[0] !== 'exists') break
        const [vars, key] = this.slot(s(1), frame)
        return flag(vars.has(key))
      }
      case 'array':
        if (text[0] === 'set') {
          const items = list(args[2])
          for (let i = 0; i < items.length; i += 2)
            this.set(s(1) + '(' + string(items[i]) + ')', items[i + 1], frame)
          return ''
        }
        if (text[0] === 'unset') {
          for (const key of [...frame.vars.keys()])
            if (key.startsWith(s(1) + '(')) frame.vars.delete(key)
          return ''
        }
        break
      case 'dict': {
        const items = text[0] === 'set' ? (this.slot(s(1), frame)[0].get(s(1)) ?? '') : args[1]
        const pairs = new Map<string, Value>()
        const values = list(items)
        for (let i = 0; i < values.length; i += 2) pairs.set(string(values[i]), values[i + 1])
        if (text[0] === 'keys') return [...pairs.keys()]
        if (text[0] !== 'set') break
        pairs.set(s(2), args[3])
        return this.set(s(1), [...pairs].flat(), frame)
      }
      case 'file':
        switch (text[0]) {
          case 'normalize':
            return s(1)
          case 'dirname':
            return s(1).replace(/\/[^/]*$/, '') || '/'
          case 'join': {
            const parts: string[] = []
            for (const part of args.slice(1).map(string).join('/').split('/')) {
              if (part === '..') parts.pop()
              else if (part && part !== '.') parts.push(part)
            }
            return '/' + parts.join('/')
          }
          case 'delete':
            for (const path of args.slice(1).map(string))
              if (path !== '-force') this.host.remove(path)
            return ''
          case 'tempfile': {
            const path = '/tcl-' + ++this.opened + '.tmp'
            this.set(s(1), path, frame)
            return this.open(path, 'w')
          }
        }
        break
      case 'open':
        return this.open(s(0), text[1] || 'r')
      case 'read':
        return this.files.get(s(0))?.lines?.join('\n') ?? fail('File is not open for reading')
      case 'gets': {
        const lines = this.files.get(s(0))?.lines ?? fail('File is not open for reading')
        const line = lines.length > 1 || lines[0] ? lines.shift() : undefined
        if (args.length < 2) return line ?? ''
        this.set(s(1), line ?? '', frame)
        return String(line?.length ?? -1)
      }
      case 'close': {
        const file = this.files.get(s(0))
        if (file && !file.lines) this.host.write(file.path, file.text)
        this.files.delete(s(0))
        return ''
      }
      case 'puts': {
        const file = args.length > 1 ? this.files.get(s(0)) : undefined
        if (file) file.text += s(1) + '\n'
        else this.host.print(s(args.length - 1))
        return ''
      }
      default: {
        const proc = this.procs.get(name)
        if (!proc) break
        const local: Frame = { vars: new Map(), script: '' }
        proc.params.forEach((param, i) =>
          local.vars.set(param, args[i] ?? fail('Missing ' + param)),
        )
        try {
          return yield* this.run(proc.body, local)
        } catch (signal) {
          if (signal instanceof Return) return signal.value
          throw signal
        }
      }
    }
    return fail('Unsupported Tcl: ' + name + ' ' + args.map(string).join(' '))
  }

  private open(path: string, mode: string) {
    const id = 'file' + ++this.opened
    this.files.set(id, {
      path,
      text: '',
      lines: mode === 'r' ? this.host.read(path).split('\n') : undefined,
    })
    return id
  }
}
