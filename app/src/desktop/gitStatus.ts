// Reads `git status --porcelain=v1 --branch -z`.
export type Change = { path: string; index: string; tree: string }
export type Status = { branch: string; tracking: string; changes: Change[] }

export function parseStatus(text: string): Status {
  const status: Status = { branch: '', tracking: '', changes: [] }
  for (const row of text.split('\0')) {
    if (row.startsWith('## ')) {
      const head = row.slice(3).replace(/^No commits yet on /, '')
      const [, branch, , tracking] = head.match(/^(.*?)(?:\.\.\.(\S+)(?: \[(.*)\])?)?$/) ?? []
      status.branch = branch ?? head
      status.tracking = tracking ?? ''
    } else if (row.length > 3)
      status.changes.push({ index: row[0], tree: row[1], path: row.slice(3) })
  }
  return status
}
