import { isSource, type Files } from './workspace'
import type { Location } from './QuickOpen'

export type SymbolInfo = Location & { name: string; signature: string }
const declaration =
  /^\s*(?:(?:pub(?:\(crate\))?|async|static|inline|extern|const|unsafe|unsigned|long)\s+)*(?:fn|def|class|struct|enum|mod|trait|module|function|task|let(?:\s+mut)?|void|int|bool|char|float|double|size_t|u(?:8|16|32|64)|uint(?:8|16|32|64)_t|wire|reg|logic|#define)\s+([a-zA-Z_]\w*)\b/
export function symbols(files: Files) {
  const out: SymbolInfo[] = []
  for (const [path, source] of Object.entries(files)) {
    if (!isSource(path)) continue
    let line = 0
    for (const text of source.split('\n')) {
      line++
      const match = declaration.exec(text)
      if (match)
        out.push({
          path,
          line,
          column: match[0].length - match[1].length + 1,
          name: match[1],
          signature: text
            .trim()
            .replace(/\s*\{.*/, '')
            .slice(0, 240),
        })
      if (out.length === 1500) return out
    }
  }
  return out
}
