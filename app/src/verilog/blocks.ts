import { parseFile, type Token } from './parse.ts'

export type Block = {
  name: string
  /** Where a project keeps it. */
  path: string
  text: string
  /** What it does, in one sentence. */
  summary: string
}

/** A ready-made module from its file, whose first comment says what it does. */
export function block(name: string, text: string): Block {
  const comment = text.match(/^(\/\/.*\n)+/)![0].replace(/^\/\/ ?/gm, '')
  const summary = comment.replace(/[\n`]/g, (c) => (c === '`' ? '' : ' ')).match(/^.*?\.(?= )/)![0]
  return { name, path: `fabric/${name}.sv`, text, summary }
}

const nest = ['begin', 'fork', 'case', 'casex', 'casez', '(', '[', '{']
const unnest = ['end', 'join', 'join_any', 'join_none', 'endcase', ')', ']', '}']

/** The index after the bracket or block that starts at `i`. */
function past(tokens: Token[], i: number) {
  let depth = 0
  for (; i < tokens.length; i++) {
    if (nest.includes(tokens[i].text)) depth++
    else if (unnest.includes(tokens[i].text) && --depth <= 0) return i + 1
  }
  return i
}
/** The index after the statement that starts at `i`. */
function statement(tokens: Token[], i: number): number {
  const text = tokens[i]?.text
  if (['unique', 'unique0', 'priority'].includes(text)) return statement(tokens, i + 1)
  if (nest.includes(text) && !'([{'.includes(text)) return past(tokens, i)
  if (text === '@')
    return statement(tokens, tokens[i + 1]?.text === '(' ? past(tokens, i + 1) : i + 2)
  if (['if', 'for', 'while', 'repeat', 'foreach'].includes(text)) {
    const after = statement(tokens, past(tokens, i + 1))
    return text === 'if' && tokens[after]?.text === 'else' ? statement(tokens, after + 1) : after
  }
  while (i < tokens.length && tokens[i].text !== ';')
    i = '([{'.includes(tokens[i].text) ? past(tokens, i) : i + 1
  return i + 1
}

export type Change = { from: number; to: number; text: string }

/**
 * Pass the signal that `line` reads through a `sync` block. All of the module's
 * registers on that clock read what comes out. Only one bit can cross like this.
 */
export function synchronize(path: string, text: string, line: number, name: string) {
  const { tokens, modules } = parseFile(path, text)
  const here = tokens.find((t) => t.line === line && t.text === name)
  const module = here && modules.find((m) => m.from <= here.at && here.at <= m.to)
  const signal = module?.items.find((i) => i.name === name)
  if (!module || !signal || signal.range || /\[/.test(signal.signature)) return
  const blocks: { from: number; to: number; clock?: string }[] = []
  tokens.forEach((token, from) => {
    if (token.at < module.from || token.at > module.to) return
    if (!/^always(_ff)?$/.test(token.text) || tokens[from + 1]?.text !== '@') return
    const events = tokens.slice(from + 2, past(tokens, from + 2)).map((t) => t.text)
    const clock = events[0] === '(' && events[1] === 'posedge' ? events[2] : undefined
    blocks.push({ from, to: statement(tokens, from + 1), clock })
  })
  const index = tokens.indexOf(here)
  const clock = blocks.find(({ from, to }) => from <= index && index < to)?.clock
  if (!clock) return
  const own = blocks.filter((b) => b.clock === clock)
  const synced = name + '_synced'
  const changes: Change[] = own.flatMap(({ from, to }) =>
    tokens
      .slice(from, to)
      .filter((t, i) => t.text === name && tokens[from + i - 1].text !== '.')
      .map((t) => ({ from: t.at, to: t.at + name.length, text: synced })),
  )
  if (!module.items.some((i) => i.name === synced)) {
    const lines = text.split('\n')
    let above = tokens[own[0].from].line - 1
    const indent = lines[above].match(/^\s*/)![0]
    while (/^\s*\/\//.test(lines[above - 1] ?? '')) above--
    const at = lines.slice(0, above).join('\n').length + (above ? 1 : 0)
    changes.unshift({
      from: at,
      to: at,
      text:
        `${indent}wire ${synced};\n` +
        `${indent}sync sync_${name} (.clk(${clock}), .in(${name}), .out(${synced}));\n`,
    })
  }
  return changes
}
