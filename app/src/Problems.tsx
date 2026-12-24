import { CircleAlert, CircleCheck, TriangleAlert } from 'lucide-react'
import type { Diagnostic } from './build'
import { FileIcon } from './Explorer'
import type { Location } from './QuickOpen'

export default function Problems({
  problems,
  go,
}: {
  problems: Diagnostic[]
  go: (location: Location) => void
}) {
  if (!problems.length)
    return (
      <div className="output">
        <p>
          <CircleCheck size={15} /> No compiler errors
        </p>
        <span>Build the project to check it. Errors and warnings link to their source line.</span>
      </div>
    )
  const paths = [...new Set(problems.map((p) => p.path))]
  return (
    <div className="output problems">
      {paths.map((path) => (
        <section key={path}>
          <h4>
            <FileIcon path={path} /> {path}{' '}
            <small>{problems.filter((p) => p.path === path).length}</small>
          </h4>
          {problems
            .filter((p) => p.path === path)
            .map((p, i) => (
              <button
                key={i}
                className={p.severity === 'warning' ? 'warning' : 'failure'}
                title={path + ':' + p.line + ':' + p.column}
                onClick={() => go(p)}
              >
                {p.severity === 'warning' ? <TriangleAlert size={14} /> : <CircleAlert size={14} />}
                <b>{p.message}</b>
                <small>
                  {p.line}:{p.column}
                </small>
              </button>
            ))}
        </section>
      ))}
    </div>
  )
}
