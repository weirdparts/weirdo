import { monaco } from '../monaco'
import { isVerilog } from '../verilog/files'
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
  function draw() {
    frame = 0
    const { run, time, signal, radix, names } = moment.state
    const model = editor.getModel()
    const path = file()
    const [view] = editor.getVisibleRanges()
    if (!run || !model || !view || !isVerilog(path)) return shown.clear()
    const last = editor.getVisibleRanges().at(-1)!.endLineNumber
    const state = { time, before: moment.before(), signal, radix, names }
    const lines = lineValues(
      path,
      model.getValue(),
      [view.startLineNumber, last],
      run.waves,
      run.instances,
      state,
    )
    shown.set(
      lines.flatMap(({ line, signals }) => {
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
    )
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
        if (!isVerilog(path)) return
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
