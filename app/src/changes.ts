import type { Files, Workspace } from './workspace'

export type Staged = Record<string, string | null>
export const patch = (files: Files, delta: Staged) => {
  const result = { ...files }
  for (const [k, v] of Object.entries(delta))
    if (v === null) delete result[k]
    else result[k] = v
  return result
}
export function changes(base: Files, files: Files) {
  return [...new Set([...Object.keys(base), ...Object.keys(files)])]
    .filter((path) => base[path] !== files[path])
    .sort()
}
export function pendingChanges({ git, files }: Workspace) {
  if (!git) return 0
  return new Set([...Object.keys(git.staged), ...changes(patch(git.base, git.staged), files)]).size
}
