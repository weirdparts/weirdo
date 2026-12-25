import { isBench, isUnit } from './files.ts'
import { parseFile, type Token } from './parse.ts'

type Files = Record<string, string>

const includes = /^[ \t]*`include[ \t]+"([^"\n]+)"/gm
const plain = (path: string) => {
  const parts: string[] = []
  for (const part of path.split('/'))
    if (part === '..') parts.pop()
    else if (part && part !== '.') parts.push(part)
  return parts.join('/')
}

/** The file that `path` includes as `name`: beside it, in fabric/ or from the project folder. */
export function included(files: Files, path: string, name: string) {
  const folder = path.split('/').slice(0, -1).join('/')
  return [folder, 'fabric', '']
    .map((at) => plain(at + '/' + name))
    .find((file) => Object.hasOwn(files, file))
}

/** A file with the files that it includes, directly or not. */
export function withIncludes(files: Files, path: string) {
  const all = [path]
  for (const file of all)
    for (const [, name] of files[file].matchAll(includes)) {
      const found = included(files, file, name)
      if (found && !all.includes(found)) all.push(found)
    }
  return all
}

// `fifo #(...)`, `fifo buffer (`, `bus.host port` or `types::word`.
const isUse = (tokens: Token[], n: number) =>
  tokens[n - 1]?.text !== '.' && /^([a-zA-Z_].*|#|\.|::)$/.test(tokens[n + 1]?.text ?? '')

/**
 * A file with the files whose modules and packages it uses, directly or not.
 * The build finds the same ones in crates/weird-board-config/src/fabric/sources.rs.
 */
export function dependencies(files: Files, path: string) {
  const owners = new Map<string, { path: string; package: boolean }[]>()
  for (const [other, text] of Object.entries(files))
    if (isUnit(other) && !isBench(other))
      for (const { name, kind } of parseFile(other, text).modules)
        owners.set(name, [
          ...(owners.get(name) ?? []),
          { path: other, package: kind === 'package' },
        ])
  const packages = new Map<string, string[]>()
  const sources = [path]
  for (const source of sources) {
    const needs: string[] = []
    const parts = withIncludes(files, source).map((part) => parseFile(part, files[part]))
    const own = new Set(parts.flatMap((part) => part.modules.map((m) => m.name)))
    for (const { tokens } of parts)
      tokens.forEach(({ text }, n) => {
        const found = owners.get(text)
        if (!found || own.has(text) || !isUse(tokens, n)) return
        needs.push(...found.filter((f) => f.package).map((f) => f.path))
        if (!found.some((f) => sources.includes(f.path))) sources.push(...found.map((f) => f.path))
      })
    packages.set(source, needs)
  }
  // A package comes before what imports it.
  const order: string[] = []
  const visit = (path: string, inside: string[]) => {
    if (order.includes(path) || inside.includes(path)) return
    for (const other of packages.get(path) ?? []) visit(other, [...inside, path])
    order.push(path)
  }
  for (const source of sources) for (const other of packages.get(source)!) visit(other, [])
  return [...order, ...sources.filter((s) => !order.includes(s))]
}
