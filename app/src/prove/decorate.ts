import { monaco } from '../monaco'
import type { Check } from './run'
import { bad, good, type Proof } from './store'

/** Show the result of a proof behind each assertion. A failure opens its waves. */
export function decorate(
  editor: monaco.editor.IStandaloneCodeEditor,
  proof: Proof,
  open: (check: Check) => void,
) {
  const shown = editor.createDecorationsCollection()
  let marks = new Map<number, Check>()
  function draw() {
    const model = editor.getModel()
    marks = proof.marks(model?.uri.path.split('/').slice(2).join('/') ?? '')
    shown.set(
      [...marks]
        .filter(([line]) => line <= (model?.getLineCount() ?? 0))
        .map(([line, check]) => {
          const column = model!.getLineMaxColumn(line)
          const kind = good(check) ? ' good' : bad(check) ? ' bad' : ''
          return {
            range: new monaco.Range(line, column, line, column),
            options: {
              description: 'proof result',
              showIfCollapsed: true,
              after: {
                content: (good(check) ? '✓ ' : bad(check) ? '✕ ' : '') + check.text,
                inlineClassName: 'proof-mark' + kind + (check.trace ? ' open' : ''),
                cursorStops: monaco.editor.InjectedTextCursorStops.None,
              },
            },
          }
        }),
    )
  }
  draw()
  const unsubscribe = proof.subscribe(draw)
  const listeners = [
    editor.onDidChangeModel(draw),
    editor.onMouseDown(({ target, event }) => {
      if (!event.leftButton || !target.element?.classList.contains('proof-mark')) return
      const check = marks.get(target.position?.lineNumber ?? 0)
      if (check?.trace) open(check)
    }),
  ]
  return () => {
    unsubscribe()
    listeners.forEach((listener) => listener.dispose())
    shown.clear()
  }
}
