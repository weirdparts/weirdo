import { useEffect, useState } from 'react'
import { listPrograms, loadCli } from '../cli'
import type { Diagnostic } from '../build'
import type { Files } from '../workspace'
import { hasProgram } from './program'
import { programFiles, type Programs } from './live'

const none: Programs = { programs: [], broken: {} }

/** Compile the PIOC programs of a project while the user types. */
export function usePrograms(files: Files, on: boolean): Programs {
  const [programs, setPrograms] = useState(none)
  // The other Rust files are not for this compiler.
  const own = Object.entries(on ? programFiles(files) : {}).filter(
    ([path, text]) => hasProgram(path, text) || !path.endsWith('.rs'),
  )
  const sources = own.length ? JSON.stringify(Object.fromEntries(own)) : ''
  useEffect(() => {
    if (!sources) return setPrograms(none)
    const timer = setTimeout(async () => {
      await loadCli()
      setPrograms(listPrograms(JSON.parse(sources)))
    }, 250)
    return () => clearTimeout(timer)
  }, [sources])
  return programs
}

/** What is wrong with the programs that don't compile. */
export const programProblems = ({ broken }: Programs): Diagnostic[] =>
  Object.values(broken).flatMap((text) =>
    [...text.matchAll(/^(.+?):(\d+):(?:(\d+):)? (?:error: )?(.+)/gm)].map(
      ([, path, line, column, message]) => ({
        path,
        line: +line,
        column: +(column ?? 1),
        message,
      }),
    ),
  )
