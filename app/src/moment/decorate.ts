import { monaco } from '../monaco'
import { lineAt, programValues, signalsOf } from '../pioc/program'
import { isHdl } from '../verilog/files'
import { parseFile } from '../verilog/parse'
import { instanceOf } from './scopes'
import type { Moment } from './store'
import { lineValues } from './values'

/** Values after more signals than this would be out of view. */
const most = 6

/** Show what each line's signals are at the moment, and select the signal at the cursor. */
export function decorate(editor: monaco.editor.IStandaloneCodeEditor, moment: Moment) {
  const shown = editor.createDecorationsCollection()
  const file = () => editor.getModel()?.uri.path.split('/').slice(2).join('/') ?? ''
  let frame = 0
  let runs: number | undefined
  function draw() {
    frame = 0
    const { run, time, signal, radix, names, base } = moment.state
    const model = editor.getModel()
    const path = file()
    const [view] = editor.getVisibleRanges()
    const program = run?.program?.path === path ? run.program : undefined
    if (!run || !model || !view || !(program || isHdl(path))) return shown.clear()
    const last = editor.getVisibleRanges().at(-1)!.endLineNumber
    const state = { time, before: moment.before(), signal, radix, names, base }
    const text = model.getValue()
    const range: [number, number] = [view.startLineNumber, last]
    const lines = program
      ? programValues(program, text, range, run.waves, state)
      : lineValues(path, text, range, run.waves, run.instances, state)
    const next = program && lineAt(program, run.waves, time)
    const known = next && next <= model.getLineCount() ? next : undefined
    if (known && known !== runs) editor.revealLineInCenterIfOutsideViewport(known)
    runs = known
    const running = known
      ? [
          {
            range: new monaco.Range(known, 1, known, 1),
            options: { description: 'running', isWholeLine: true, className: 'debug-line next' },
          },
        ]
      : []
    shown.set([
      ...running,
      ...lines.flatMap(({ line, signals }) => {
        const column = model.getLineMaxColumn(line)
        const range = new monaco.Range(line, column, line, column)
        return signals.slice(0, most).flatMap(({ name, path, value, changed }, i) => {
          const on = path === signal ? ' on' : ''
          const text = (content: string, inlineClassName: string) => ({
            range,
            options: {
              description: 'signal value',
              showIfCollapsed: true,
              after: {
                content,
                inlineClassName,
                cursorStops: monaco.editor.InjectedTextCursorStops.None,
              },
            },
          })
          return [
            text((i ? '  ' : '    ') + name + ' ', 'line-value-name' + on),
            text(value, 'line-value' + on + (changed ? ' changed' : '')),
          ]
        })
      }),
    ])
  }
  const later = () => {
    frame ||= requestAnimationFrame(draw)
  }
  const stops = [
    moment.subscribe(later),
    ...[
      editor.onDidScrollChange(later),
      editor.onDidChangeModel(later),
      editor.onDidChangeModelContent(later),
      editor.onDidLayoutChange(later),
      editor.onDidChangeCursorPosition(({ position, reason }) => {
        const { run, signal } = moment.state
        const model = editor.getModel()
        const path = file()
        if (!run || !model || reason !== monaco.editor.CursorChangeReason.Explicit) return
        if (run.program?.path === path) {
          const word = model.getWordAtPosition(position)?.word
          const [found] = word ? signalsOf(run.program, run.waves, word) : []
          if (found && found.path !== signal) moment.set({ signal: found.path })
          return
        }
        if (!isHdl(path)) return
        const word = model.getWordAtPosition(position)?.word
        const at = model.getOffsetAt(position)
        const module = parseFile(path, model.getValue()).modules.find(
          (m) => at >= m.from && at < m.to,
        )
        const instance = module && instanceOf(run.instances, module.name, signal)
        const found = word && instance?.signals.get(word)
        if (found && found.path !== signal) moment.set({ signal: found.path })
      }),
    ].map((listener) => () => listener.dispose()),
  ]
  later()
  return () => {
    cancelAnimationFrame(frame)
    shown.clear()
    stops.forEach((stop) => stop())
  }
}
