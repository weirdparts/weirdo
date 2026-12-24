import {
  ArrowLeftFromLine,
  ArrowLeftRight,
  ArrowRightToLine,
  Box,
  ChevronDown,
  ChevronRight,
  Cpu,
  Hash,
  Parentheses,
  Spline,
  Type,
} from 'lucide-react'
import { useState, type KeyboardEvent } from 'react'
import type { Location } from '../QuickOpen'
import { parseFile, type Kind } from './parse'

const icons: Record<Kind, typeof Box> = {
  parameter: Hash,
  constant: Hash,
  input: ArrowRightToLine,
  output: ArrowLeftFromLine,
  inout: ArrowLeftRight,
  signal: Spline,
  type: Type,
  instance: Box,
  function: Parentheses,
  task: Parentheses,
}

function step(event: KeyboardEvent<HTMLElement>) {
  const move = { ArrowDown: 1, ArrowUp: -1 }[event.key]
  if (!move) return
  event.preventDefault()
  const buttons = Array.from(event.currentTarget.querySelectorAll('button'))
  buttons[buttons.indexOf(event.target as HTMLButtonElement) + move]?.focus()
}

/** The modules of a Verilog file, their ports, signals and instances. */
export default function Outline({
  path,
  text,
  go,
}: {
  path: string
  text: string
  go: (location: Location) => void
}) {
  const [open, setOpen] = useState(true)
  const [closed, setClosed] = useState<string[]>([])
  const { modules } = parseFile(path, text)
  const jump = ({ line, column, name }: { line: number; column: number; name: string }) =>
    go({ path, line, column, length: name.length })
  return (
    <section className="code-outline" aria-label="Outline">
      <button className="outline-title" aria-expanded={open} onClick={() => setOpen(!open)}>
        {open ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
        <h3>Outline</h3>
      </button>
      {open && (
        <div className="tree" onKeyDown={step}>
          {modules.map((module) => {
            const folded = closed.includes(module.name)
            return (
              <div key={module.line + ':' + module.column}>
                <div className="outline-module">
                  <button
                    aria-label={(folded ? 'Expand ' : 'Collapse ') + module.name}
                    aria-expanded={!folded}
                    onClick={() =>
                      setClosed(
                        folded ? closed.filter((n) => n !== module.name) : [...closed, module.name],
                      )
                    }
                  >
                    {folded ? <ChevronRight size={14} /> : <ChevronDown size={14} />}
                  </button>
                  <button title={module.signature} onClick={() => jump(module)}>
                    <Cpu size={15} className="icon-circuit" />
                    <span className="truncate">{module.name}</span>
                  </button>
                </div>
                {!folded && (
                  <div className="nested">
                    {module.items.map((item) => {
                      const Icon = icons[item.kind]
                      return (
                        <button
                          key={item.line + ':' + item.column}
                          title={item.signature}
                          onClick={() => jump(item)}
                        >
                          <Icon size={13} aria-label={item.kind} />
                          <span className="truncate">{item.name}</span>
                          <small className="truncate">{item.of ?? item.range ?? item.value}</small>
                        </button>
                      )
                    })}
                  </div>
                )}
              </div>
            )
          })}
          {!modules.length && <p>No modules in this file</p>}
        </div>
      )}
    </section>
  )
}
