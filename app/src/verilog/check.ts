import type { Diagnostic } from '../build'
import { check, type Tools } from '../simulation/icarus.ts'
import { isHdl, isUnit, isVhdl } from './files.ts'
import { parseFile } from './parse.ts'
import { dependencies, withIncludes } from './uses.ts'

type Files = Record<string, string>
type Checked = { key: string; found: Diagnostic[] }

/** Problems in every Verilog file. VHDL is Verilog here. `last` keeps the results of files that did not change. */
export function checkFiles(
  tools: Tools,
  files: Files,
  last: Map<string, Checked>,
  library = '',
): Diagnostic[] {
  const paths = Object.keys(files).filter((path) => isUnit(path) && !isVhdl(path))
  for (const path of last.keys()) if (!paths.includes(path)) last.delete(path)
  for (const path of paths) {
    const sources = dependencies(files, path)
    const headers = sources.flatMap((s) => withIncludes(files, s))
    const names = Object.keys(files).filter(
      (p) => !isHdl(p) && sources.some((s) => files[s].includes(p.split('/').at(-1)!)),
    )
    const key = JSON.stringify(
      [...new Set([...sources, ...headers, ...names])].map((p) => [p, files[p]]),
    )
    if (last.get(path)?.key === key) continue
    last.set(path, { key, found: checkFile(tools, files, path, sources, library) })
  }
  // A mistake also shows up where its module is used. Keep what its own file says.
  const seen = new Set<string>()
  return paths
    .flatMap((path) => last.get(path)!.found.map((d) => ({ d, own: d.path === path })))
    .sort((a, b) => +b.own - +a.own)
    .map(({ d }) => d)
    .filter((d) => {
      const id = d.path + ':' + d.line
      return !seen.has(id) && seen.add(id)
    })
}

function checkFile(tools: Tools, files: Files, path: string, sources: string[], library: string) {
  const tops = parseFile(path, files[path])
    .modules.filter((m) => m.kind === 'module')
    .map((m) => m.name)
  const found: Diagnostic[] = []
  for (const line of check(tools, { files, sources, tops: [...new Set(tops)] }, library)) {
    const [, file, number, severity, message] =
      line.match(/^((?:src|fabric)\/[^:]+):(\d+): (error|warning): (.*)$/) ?? []
    // Nothing drives the inputs of a module that is checked on its own.
    if (!file || /^Port \S+ of \S+ has no drivers/.test(message)) continue
    // The first message about a line explains it. The rest follow from it.
    if (found.some((d) => d.path === file && d.line === +number)) continue
    if (/^Invalid module instantiation/.test(message) && found.length) continue
    const code = files[file]?.split('\n')[+number - 1] ?? ''
    const name = message.match(/[`'"]+([a-zA-Z_][\w$]*)'/)?.[1] ?? message.match(/: (\w+)$/)?.[1]
    const at = name ? code.search(new RegExp('\\b' + name.replaceAll('$', '\\$') + '\\b')) : -1
    found.push({
      path: file,
      line: +number,
      column: (at < 0 ? code.search(/\S|$/) : at) + 1,
      message: message
        .replace(
          /^Instantiating module (\S+) with dangling input port \d+ \((\S+)\) floating\.$/,
          'Input $2 of $1 is not connected',
        )
        .replaceAll('``', '`')
        .replaceAll("''", "'"),
      ...(severity === 'warning' && { severity: 'warning' as const }),
    })
  }
  return found
}
