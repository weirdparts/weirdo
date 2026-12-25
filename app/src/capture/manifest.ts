import type { Files } from '../workspace'

const path = 'weird.toml'
const string = String.raw`(?:"[^"\n]*"|'[^'\n]*')`
/** The signals to record, and those that the IDE can set. */
export type List = 'signals' | 'controls'
const list = (name: List, after = '') =>
  new RegExp(String.raw`^[ \t]*${name}[ \t]*=[ \t]*\[(?:\s|,|#.*|${string})*\]${after}`, 'm')

/** Where `[env.<environment>.fabric.capture]` is, its header and up to the next table. */
function section(text: string, environment: string) {
  const name = environment.replace(/[^\w-]/g, '\\$&')
  const header = text.match(
    new RegExp(String.raw`^[ \t]*\[env\.${name}\.fabric\.capture\].*\n?`, 'm'),
  )
  if (!header) return
  const start = header.index!
  const body = start + header[0].length
  const next = text.slice(body).search(/^[ \t]*\[/m)
  return { start, body, end: next < 0 ? text.length : body + next }
}

/** The signals of a list in `weird.toml`. */
export function capturedSignals(files: Files, environment = '', name: List = 'signals'): string[] {
  const text = files[path] ?? ''
  const at = section(text, environment)
  const [found = ''] = (at && text.slice(at.body, at.end).match(list(name))) ?? []
  // Leave out comments, but not a # in a string.
  return [...found.matchAll(new RegExp(`#.*|(${string})`, 'g'))].flatMap(([, name]) =>
    name ? [name.slice(1, -1)] : [],
  )
}

/** `weird.toml` with these signals in one of its lists. */
export function captureSignals(
  files: Files,
  environment: string,
  signals: string[],
  name: List = 'signals',
): Files {
  const text = files[path]
  const at = section(text, environment)
  const line = `${name} = [${signals.map((name) => `"${name}"`).join(', ')}]`
  if (!at) {
    if (!signals.length) return files
    const header = `\n\n[env.${environment}.fabric.capture]\n`
    return { [path]: text.trimEnd() + header + line + '\n' }
  }
  const old = text.slice(at.body, at.end)
  const after = text.slice(at.end)
  const other: List = name === 'signals' ? 'controls' : 'signals'
  if (!signals.length && !capturedSignals(files, environment, other).length)
    return {
      [path]:
        [
          text.slice(0, at.start).trimEnd(),
          (old.replace(list(name), '').replace(list(other), '') + after).trim(),
        ]
          .filter(Boolean)
          .join('\n\n') + '\n',
    }
  const changed = !signals.length
    ? old.replace(list(name, String.raw`[ \t]*\n?`), '')
    : list(name).test(old)
      ? old.replace(list(name), () => line)
      : list(other).test(old)
        ? old.replace(list(other), (found) => found + '\n' + line)
        : line + '\n' + old
  return { [path]: text.slice(0, at.body) + changed + after }
}
