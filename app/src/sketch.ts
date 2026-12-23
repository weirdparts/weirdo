import type { Files } from './workspace'

// Join sketch tabs into a single translation unit. Only infer declarations for
// simple, top-level functions. Complex signatures need explicit prototypes.
export function sketch(files: Files): Files {
  const tabs = Object.keys(files)
    .filter((k) => k.endsWith('.ino'))
    .sort()
  if (!tabs.length) return files
  const main = tabs.indexOf('src/main.ino')
  if (main > 0) tabs.unshift(...tabs.splice(main, 1))
  const out = { ...files }
  const declarations = new Set<string>()
  let code = ''
  for (const path of tabs) {
    const text = files[path]
    delete out[path]
    let depth = 0
    const stripped = text.replace(
      /\/\*[\s\S]*?\*\/|\/\/[^\n]*|"(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*'/g,
      (m) => m.replace(/[^\n]/g, ' '),
    )
    for (const line of stripped.split('\n')) {
      if (!depth) {
        const fn = line.match(
          /^\s*((?:static\s+)?(?:unsigned\s+)?(?:void|int|long|bool|byte|char|float|double|size_t|u?int(?:8|16|32|64)_t)\s+\w+\s*\([^(){};=]*\))\s*\{/,
        )
        if (fn) declarations.add(fn[1] + ';')
      }
      for (const c of line)
        if (c === '{') depth++
        else if (c === '}') depth--
    }
    code += '#line 1 "' + path + '"\n' + text + '\n'
  }
  const name = Object.hasOwn(files, 'src/main.cpp') ? 'src/weirdo_sketch.cpp' : 'src/main.cpp'
  if (Object.hasOwn(files, name)) throw Error('Rename ' + name + ' before building Arduino tabs.')
  out[name] = '#include <Arduino.h>\n' + [...declarations].join('\n') + '\n' + code
  return out
}
