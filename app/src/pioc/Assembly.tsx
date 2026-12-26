import { Section } from '../debug/DebugView'
import type { Location } from '../QuickOpen'
import type { ProjectProgram } from './live'

const Use = ({ name, used, of }: { name: string; used: number; of: number }) => (
  <div className="live-value">
    <span>{name}</span>
    <code>
      {used} of {of}
    </code>
  </div>
)

/** How much of the PIOC a program needs, and the instructions that it became. */
export default function Assembly({
  program: { path, code, words, registers, stack },
  line,
  go,
}: {
  program: ProjectProgram
  /** The line at the cursor. */
  line?: number
  go: (location: Location) => void
}) {
  return (
    <>
      <Section title="Size">
        <Use name="Words" used={code.length} of={2048} />
        {registers !== undefined && <Use name="Registers" used={registers} of={32} />}
        {stack !== undefined && <Use name="Nested calls" used={stack} of={6} />}
      </Section>
      {!!words?.length && (
        <Section title="Assembly">
          <div className="pioc-words">
            {words.map(({ line: from, labels, text }, n) => {
              const first = from !== words[n - 1]?.line
              return (
                <div key={n}>
                  {labels.map((label) => (
                    <code key={label} className="pioc-label">
                      {label}:
                    </code>
                  ))}
                  <button
                    className={from === line && line ? 'on' : ''}
                    title={text + (from ? `\nGo to line ${from}` : '')}
                    disabled={!from}
                    onClick={() => go({ path, line: from!, column: 1 })}
                  >
                    <small>{first && from}</small>
                    <code>{text}</code>
                  </button>
                </div>
              )
            })}
          </div>
        </Section>
      )}
    </>
  )
}
