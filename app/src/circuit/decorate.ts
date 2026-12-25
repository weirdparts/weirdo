import { monaco } from '../monaco'
import { isVerilog } from '../verilog/files'
import { spareText, type Spare } from './spare'

/** Show after each line that sets a signal how much time its circuit has left. */
export function decorate(editor: monaco.editor.IStandaloneCodeEditor, spare: Spare) {
  const shown = editor.createDecorationsCollection()
  let frame = 0
  function draw() {
    frame = 0
    const model = editor.getModel()
    const path = model?.uri.path.split('/').slice(2).join('/') ?? ''
    if (!model || !isVerilog(path)) return shown.clear()
    shown.set(
      spare.lines(path, model.getValue()).map(({ line, ns }) => {
        const column = model.getLineMaxColumn(line)
        return {
          range: new monaco.Range(line, column, line, column),
          options: {
            description: 'time to spare',
            showIfCollapsed: true,
            after: {
              content: spareText(ns),
              inlineClassName: 'spare-mark ' + spare.level(ns),
              cursorStops: monaco.editor.InjectedTextCursorStops.None,
            },
          },
        }
      }),
    )
  }
  const later = () => {
    frame ||= requestAnimationFrame(draw)
  }
  const unsubscribe = spare.subscribe(later)
  const listeners = [editor.onDidChangeModel(later), editor.onDidChangeModelContent(later)]
  later()
  return () => {
    cancelAnimationFrame(frame)
    unsubscribe()
    listeners.forEach((listener) => listener.dispose())
    shown.clear()
  }
}
