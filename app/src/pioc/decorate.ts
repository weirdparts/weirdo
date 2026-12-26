import { monaco } from '../monaco'
import { notes, type Note } from './clocks'
import type { Programs } from './live'

const options = ({ text, detail, kind }: Note) => ({
  description: 'clocks',
  showIfCollapsed: true,
  hoverMessage: { value: detail },
  after: {
    content: text,
    inlineClassName: 'clock-note ' + kind,
    cursorStops: monaco.editor.InjectedTextCursorStops.None,
  },
})

/** Show beside each line of a PIOC program how long it takes. */
export function decorate(editor: monaco.editor.IStandaloneCodeEditor) {
  const shown = editor.createDecorationsCollection()
  let last = ''
  let lines: Note[] = []
  return (programs: Programs | undefined, path: string) => {
    const model = editor.getModel()
    const own = programs?.programs.filter((program) => program.path === path) ?? []
    if (!own.length && programs?.broken[path] && last === path) {
      // The clocks from before are still about most lines. The rules may not hold.
      const at = shown.getRanges().map((range) => range.startLineNumber)
      lines = lines.flatMap((note, n) =>
        note.kind === 'rule' || at.filter((line) => line === at[n]).length > 1
          ? []
          : [{ ...note, line: at[n] }],
      )
    } else {
      last = path
      lines = own.flatMap(notes)
    }
    const end = model?.getLineCount() ?? 0
    lines = lines.filter(({ line }) => line <= end)
    shown.set(
      lines.map((note) => {
        const column = model!.getLineMaxColumn(note.line)
        return {
          range: new monaco.Range(note.line, column, note.line, column),
          options: options(note),
        }
      }),
    )
  }
}
