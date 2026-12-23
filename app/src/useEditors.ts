import { useState, useEffect } from 'react'
import type { Workspace } from './workspace'

type Editors = { tabs: string[]; path: string; preview?: string }
function restore(key: string, files: Workspace['files'], main: string): Editors {
  try {
    const saved = JSON.parse(sessionStorage.getItem(key) ?? 'null') as Editors | null
    if (saved && Array.isArray(saved.tabs)) {
      const tabs = [
        ...new Set(saved.tabs.filter((k) => typeof k === 'string' && Object.hasOwn(files, k))),
      ]
      if (tabs.length)
        return {
          tabs,
          path: tabs.includes(saved.path) ? saved.path : tabs[0],
          preview: saved.preview && tabs.includes(saved.preview) ? saved.preview : undefined,
        }
    }
  } catch {
    // Tab layout is optional. The draft is stored independently in IndexedDB.
  }
  return { path: main, tabs: [main] }
}

export function useEditors(ws: Workspace, main: string) {
  const key = 'weirdo:tabs:' + ws.id
  const [state, set] = useState(() => restore(key, ws.files, main))
  const [history, remember] = useState<string[]>([])
  useEffect(() => {
    try {
      sessionStorage.setItem(key, JSON.stringify(state))
    } catch {
      /* Layout storage can be disabled. */
    }
  }, [key, state])
  function select(path: string, preview = false) {
    remember((old) => old.filter((k) => k !== path))
    set((old) => {
      const exists = old.tabs.includes(path)
      const replace = preview && !exists && old.preview
      const tabs = exists
        ? old.tabs
        : replace
          ? old.tabs.map((t) => (t === replace ? path : t))
          : [...old.tabs, path]
      return {
        path,
        tabs,
        preview:
          preview && !exists ? path : !preview && old.preview === path ? undefined : old.preview,
      }
    })
  }
  function close(file: string) {
    remember((old) => [file, ...old.filter((f) => f !== file)].slice(0, 30))
    set((old) => {
      const tabs = old.tabs.filter((t) => t !== file)
      const path =
        old.path === file ? (tabs[old.tabs.indexOf(file)] ?? tabs.at(-1) ?? main) : old.path
      return { path, tabs, preview: old.preview === file ? undefined : old.preview }
    })
  }
  function pin(file: string) {
    if (state.preview === file) set((old) => ({ ...old, preview: undefined }))
  }
  function move(from: string, to: string) {
    set((old) => {
      const tabs = [...old.tabs]
      const index = tabs.indexOf(to)
      if (index === -1 || !tabs.includes(from) || from === to) return old
      tabs.splice(tabs.indexOf(from), 1)
      tabs.splice(index, 0, from)
      return { ...old, tabs }
    })
  }
  return {
    ...state,
    select,
    close,
    pin,
    move,
    lastClosed: history.find((k) => Object.hasOwn(ws.files, k)) ?? '',
  }
}
