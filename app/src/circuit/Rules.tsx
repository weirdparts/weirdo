import { useSyncExternalStore } from 'react'
import { X } from 'lucide-react'
import type { TimingRule } from '../cli'
import type { Check } from '../prove/run'
import { bad, good, type Proof } from '../prove/store'
import type { Report } from './report'

export type RulesProps = {
  /** The rules in `weird.toml`. */
  rules: TimingRule[]
  setRule: (rule: Omit<TimingRule, 'line'>, remove?: boolean) => void
  /** Prove that the circuit waits as long as they say. Missing while something else runs. */
  check?: () => void
  proof: Proof
  /** Show the waves of a rule that fails. */
  open: (check: Check) => void
  go: (line: number) => void
}

type Ends = { from: string | null; to: string }
const same = (a: Ends, b: Ends) => a.from === b.from && a.to === b.to
const choices = [2, 3, 4, 5, 6, 7, 8, 16, 32]
/** `core.count[3]` is a bit of `core.count`. */
const whole = (name: string) => name.replace(/\[\d+\]$/, '')

/** Let the slowest path take more clocks. */
export function MoreClocks({ path, rules, setRule }: RulesProps & { path: Report['path'] }) {
  if (!path?.from || !path.to) return null
  const ends = { from: whole(path.from), to: whole(path.to) }
  const covers = (rule: string | null, name: string) =>
    !rule || rule === name || name.startsWith(rule + '.')
  const known = rules.find((rule) => covers(rule.from, ends.from) && covers(rule.to, ends.to))
  if (known)
    return <p>{known.clocks ? `A rule gives it ${known.clocks} clocks.` : 'A rule ignores it.'}</p>
  return (
    <button
      className="tool"
      title={`Let ${ends.from} take 2 clocks to reach ${ends.to}`}
      onClick={() => setRule({ ...ends, clocks: 2 })}
    >
      Give it more clocks
    </button>
  )
}

export function Rules({
  rules,
  setRule,
  check,
  proof,
  open,
  go,
  report,
}: RulesProps & { report: Report }) {
  const checks = useSyncExternalStore(proof.subscribe, proof.results)
  if (!rules.length) return null
  return (
    <section aria-label="Timing rules" className="capture rules">
      <h3>Timing rules</h3>
      <ol>
        {rules.map((rule) => {
          const { from, to, clocks, line } = rule
          const name = from ? `${from} → ${to}` : `Everything → ${to}`
          const result = checks.find(
            ({ rule }) => rule && same(rule, { from, to }) && rule.clocks === clocks,
          )
          const problem = report.rules.find((other) => same(other, rule))?.problem
          const text = result && result.text[0].toUpperCase() + result.text.slice(1) + '.'
          return (
            <li key={name}>
              <div>
                <button title={'weird.toml:' + line} onClick={() => go(line)}>
                  <span>{name}</span>
                </button>
                <button title={'Remove the rule for ' + name} onClick={() => setRule(rule, true)}>
                  <X size={13} />
                </button>
              </div>
              <div>
                <select
                  aria-label={'Clocks for ' + name}
                  value={clocks ?? ''}
                  onChange={(e) => setRule({ from, to, clocks: +e.target.value || null })}
                >
                  {[...new Set([...choices, ...(clocks ? [clocks] : [])])]
                    .sort((a, b) => a - b)
                    .map((n) => (
                      <option key={n} value={n}>
                        {n} {n > 1 ? 'clocks' : 'clock'}
                      </option>
                    ))}
                  <option value="">Not timed</option>
                </select>
                {result && good(result) && <small className="good">✓ Proved</small>}
              </div>
              {problem ? (
                <p className="bad">{problem}.</p>
              ) : result && !good(result) ? (
                <p className={bad(result) ? 'bad' : ''}>
                  {text}
                  {result.trace && (
                    <>
                      {' '}
                      <button onClick={() => open(result)}>Show the waves</button>
                    </>
                  )}
                </p>
              ) : null}
            </li>
          )
        })}
      </ol>
      {rules.some(({ clocks }) => clocks && clocks > 1) && (
        <div className="capture-row">
          <button className="tool" disabled={!check} onClick={check}>
            Check the rules
          </button>
        </div>
      )}
      <p>
        A path in a rule has more time. If the circuit uses the result sooner, it gets a wrong value
        now and then. A check proves that it waits.
      </p>
    </section>
  )
}
