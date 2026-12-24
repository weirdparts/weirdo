import type { Diagnostic } from '../build'

export const diagnose = (line: string): Diagnostic[] => {
  const plain = line.replace(/\x1b\[[0-9;]*m/g, '')
  const match = plain.match(
    /(?:^|[\\/\s"'])((?:src|boards|libraries|include|examples|fabric)[\\/][^:"'\n]+?|(?:weird|Cargo)\.toml|build\.rs)(?::(\d+)(?::(\d+))?|\((\d+)(?:,(\d+))?\)|", line (\d+))(?::?\s*(.*))?/,
  )
  const message = match?.[7]?.replace(/^(?:fatal )?(?:error|warning)(?:\[\w+\])?:\s*/, '')
  return match
    ? [
        {
          path: match[1].replaceAll('\\', '/'),
          line: +(match[2] || match[4] || match[6]),
          column: +(match[3] || match[5] || 1),
          message: message ?? '',
          ...(/^warning\b/.test(match[7] ?? '') && { severity: 'warning' as const }),
        },
      ]
    : []
}
