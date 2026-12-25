import { monaco } from '../monaco'
import type { Coverage } from './store'

/** Show beside each line whether the last simulation ran it, and what never happened. */
export function decorate(editor: monaco.editor.IStandaloneCodeEditor, coverage: Coverage) {
  const shown = editor.createDecorationsCollection()
  function draw() {
    const model = editor.getModel()
    const file = coverage.of(model?.uri.path.split('/').slice(2).join('/') ?? '')
    if (!model || !file) return shown.clear()
    const last = model.getLineCount()
    const lines = Object.entries(file.lines).map(([line, state]) => ({
      range: new monaco.Range(+line, 1, +line, 1),
      options: { description: 'coverage', linesDecorationsClassName: 'cover-line ' + state },
    }))
    const texts = new Map<number, { text: string; quiet: boolean }>()
    for (const [gaps, quiet] of [
      [file.gaps, false],
      [file.signals, true],
    ] as const)
      for (const { line, text } of gaps) {
        const old = texts.get(line)
        texts.set(line, old ? { ...old, text: old.text + ' · ' + text } : { text, quiet })
      }
    const marks = Array.from(texts, ([line, { text, quiet }]) => {
      const column = line <= last ? model.getLineMaxColumn(line) : 1
      return {
        range: new monaco.Range(line, column, line, column),
        options: {
          description: 'coverage gap',
          showIfCollapsed: true,
          after: {
            content: text,
            inlineClassName: 'cover-mark' + (quiet ? '' : ' missed'),
            cursorStops: monaco.editor.InjectedTextCursorStops.None,
          },
        },
      }
    })
    shown.set([...lines, ...marks].filter(({ range }) => range.startLineNumber <= last))
  }
  draw()
  const unsubscribe = coverage.subscribe(draw)
  const listener = editor.onDidChangeModel(draw)
  return () => {
    unsubscribe()
    listener.dispose()
    shown.clear()
  }
}
