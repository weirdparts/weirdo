import type { Value } from './program.ts'

/** Whether a value says enough on its own at the end of a line. */
const short = (value: Value) =>
  value.value !== null && value.value.length <= 40 && !/^\{|^0x/.test(value.value)

/** Where names are used in a line, without its comment and texts. */
function names(line: string) {
  const code = line.replace(/"(\\.|[^"\\])*"/g, '""').replace(/\/\/.*$/, '')
  return code.match(/(?<![\w.])[A-Za-z_]\w*(?:(?:\.|->)\w+)*/g) ?? []
}

/** The variable or member with a name such as `now.raw`. */
function find(name: string, known: Map<string, Value>): Value | undefined {
  const [first, ...rest] = name.split(/\.|->/)
  let value = known.get(first)
  for (const part of rest) {
    const member = value?.children?.find((child) => child.name === part)
    // The last part can be a function, which has no value.
    if (!member) return value && short(value) ? value : undefined
    value = member
  }
  return value && short(value) ? { ...value, name } : undefined
}

/** The first line of the function that `line` is in: the last one that is not indented. */
function start(lines: string[], line: number) {
  let at = line
  while (at > 1 && !/^[A-Za-z_#]/.test(lines[at - 1] ?? '')) at--
  return at
}

export type Shown = { line: number; values: Value[] }

/** What the variables hold, next to the lines that use them, up to the line in view. */
export function inline(source: string, line: number, variables: Value[], globals: Value[]) {
  const lines = source.split('\n')
  const known = new Map([...globals, ...variables].map((v) => [v.name, v]))
  const out: Shown[] = []
  for (let at = start(lines, line); at <= Math.min(line, lines.length); at++) {
    const values = [...new Set(names(lines[at - 1]))].flatMap((name) => find(name, known) ?? [])
    if (values.length) out.push({ line: at, values })
  }
  return out
}
