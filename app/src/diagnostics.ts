import type { Diagnostic } from './build'

// Cargo prints the message first and its location on a following "-->" line.
// GCC and Clang print both on one line.
export function diagnosticReader(diagnose: (line: string) => Diagnostic[]) {
  const found: Diagnostic[] = []
  let heading: { text: string; warning: boolean } | undefined
  return {
    found,
    read(line: string) {
      const plain = line.replace(/\x1b\[[0-9;]*m/g, '')
      const title = plain.match(/^(error|warning)(?:\[\w+\])?: (.*)/)
      if (title) heading = { text: title[2], warning: title[1] === 'warning' }
      const [point] = diagnose(line)
      if (!point) return
      const pointer = /^\s*(-->|:::)/.test(plain)
      if (pointer && !heading) return
      const item: Diagnostic = pointer
        ? {
            ...point,
            message: heading!.text,
            severity: heading!.warning ? 'warning' : undefined,
          }
        : { ...point, message: point.message || plain.trim() }
      heading = undefined
      if (
        !found.some(
          (d) => d.path === item.path && d.line === item.line && d.message === item.message,
        )
      )
        found.push(item)
    },
  }
}
