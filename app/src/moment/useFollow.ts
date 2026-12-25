import { useEffect, useRef } from 'react'
import { sameCircuit } from '../circuit/report'
import type { Files } from '../workspace'

/**
 * Do something again a moment after the circuit changes from what it was for
 * `done`, and once more if the circuit changed meanwhile.
 */
export function useFollow(
  files: Files,
  done: Files | undefined,
  run: () => Promise<void>,
  { benches = false, wait = 200 } = {},
) {
  const latest = useRef({ files, run })
  latest.current = { files, run }
  const running = useRef(false)
  // The last run may have failed, and then `done` is older.
  const last = useRef(done)
  useEffect(() => {
    last.current = done
  }, [done])
  useEffect(() => {
    if (!done || running.current || sameCircuit(last.current ?? done, files, benches)) return
    const timer = setTimeout(async () => {
      running.current = true
      try {
        for (;;) {
          const { files, run } = latest.current
          last.current = files
          await run()
          if (sameCircuit(files, latest.current.files, benches)) break
        }
      } finally {
        running.current = false
      }
    }, wait)
    return () => clearTimeout(timer)
  }, [files, done])
}
