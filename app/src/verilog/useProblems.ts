import { useEffect, useRef, useState } from 'react'
import type { Diagnostic } from '../build'
import { checkVerilog } from '../simulation/run'
import type { Files } from '../workspace'
import { isVerilog } from './files'

const none: Diagnostic[] = []

/** Problems in the project's Verilog a moment after typing stops. */
export function useProblems(files: Files, enabled: boolean, load: () => Promise<Files>) {
  const [found, setFound] = useState(none)
  const checked = useRef<Files>({})
  const running = useRef(false)
  const sources = useRef(files)
  sources.current = files
  useEffect(() => {
    if (!enabled) return setFound(none)
    const names = (all: Files) =>
      Object.keys(all).filter((p) => isVerilog(p) || /^fabric\//.test(p))
    const changed = () => {
      const now = sources.current
      const before = checked.current
      return [...new Set([...names(now), ...names(before)])].some((p) => now[p] !== before[p])
    }
    async function check() {
      if (running.current) return
      running.current = true
      try {
        while (changed()) {
          checked.current = sources.current
          const all = await load()
          const problems = await checkVerilog(
            Object.fromEntries(names(all).map((path) => [path, all[path]])),
          )
          if (!changed()) setFound(problems)
        }
      } catch {
        // The build reports the same errors.
        checked.current = {}
      } finally {
        running.current = false
      }
    }
    const timer = setTimeout(check, 300)
    return () => clearTimeout(timer)
  }, [files, enabled])
  return found
}
