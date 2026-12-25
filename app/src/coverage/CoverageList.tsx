import { X } from 'lucide-react'
import type { Location } from '../QuickOpen'
import { percent, type Coverage, type CoverageReport } from './store'

/** How much the simulation covered, and each thing that it did not. */
export function CoverageList({
  coverage,
  report,
  go,
}: {
  coverage: Coverage
  report: CoverageReport
  go: (location: Location) => void
}) {
  const totals = (
    [
      ['Lines', report.lines],
      ['Branches', report.branches],
      ['Signal bits', report.bits],
    ] as const
  ).filter(([, [, all]]) => all)
  const gaps = report.files.flatMap(({ path, gaps }) => gaps.map((gap) => ({ ...gap, path })))
  const signals = report.files.flatMap(({ path, signals }) => signals.map((s) => ({ ...s, path })))
  const unread = report.files.flatMap(({ path, unread }) =>
    unread.map((line) => ({ path, line, text: 'Weirdo can’t measure this block' })),
  )
  const list = (title: string, items: { path: string; line: number; text: string }[]) =>
    items.length > 0 && (
      <section aria-label={title}>
        <h3>{title}</h3>
        {items.map(({ path, line, text }) => (
          <button key={path + line + text} onClick={() => go({ path, line, column: 1, length: 0 })}>
            <span>{text}</span>
            <code>
              {path.split('/').at(-1)}:{line}
            </code>
          </button>
        ))}
      </section>
    )
  return (
    <div className="cover" role="group" aria-label="Coverage">
      <div className="cover-totals">
        {totals.map(([name, count]) => (
          <span key={name} title={`${count[0]} of ${count[1]}`}>
            {name} <strong>{percent(count)}%</strong>
            <i>
              <i style={{ width: percent(count) + '%' }} />
            </i>
          </span>
        ))}
        <button className="ml-auto" title="Close coverage" onClick={coverage.toggle}>
          <X size={15} />
        </button>
      </div>
      <div className="cover-gaps">
        {list('Never happened', gaps)}
        {list('Never changed', signals)}
        {list('Not measured', unread)}
        {!gaps.length && !signals.length && !unread.length && (
          <p>{totals.length ? 'The testbench covers everything.' : 'No circuit ran.'}</p>
        )}
      </div>
    </div>
  )
}
