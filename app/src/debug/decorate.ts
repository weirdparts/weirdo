import { monaco } from '../monaco'
import { isCode, type Breakpoints } from './breakpoints'
import type { Debugger } from './debugger'
import { inline } from './inline'

const most = 6

/** What an editor needs of the debugger. It exists while a program is debugged. */
export type Debugging = { breakpoints: Breakpoints; session: () => Debugger | undefined }

/** Show breakpoints, the line that runs next and the values of its variables. */
export function decorate(
  editor: monaco.editor.IStandaloneCodeEditor,
  { breakpoints, session }: Debugging,
) {
  const dots = editor.createDecorationsCollection()
  const hint = editor.createDecorationsCollection()
  const shown = editor.createDecorationsCollection()
  const file = () => editor.getModel()?.uri.path.split('/').slice(2).join('/') ?? ''
  let frame = 0
  let drawing = false

  function draw() {
    frame = 0
    const model = editor.getModel()
    const path = file()
    const code = !!model && isCode(path)
    editor.updateOptions({ glyphMargin: code, selectOnLineNumbers: !code })
    drawing = true
    if (!code) {
      dots.clear()
      hint.clear()
      shown.clear()
      drawing = false
      return
    }
    const debug = session()
    const last = model.getLineCount()
    dots.set(
      breakpoints
        .in(path)
        .filter((line) => line <= last)
        .map((line) => {
          const placed = debug?.placed.get(path + ':' + line)
          const problem = placed?.problem
          const moved = placed?.line && placed.line !== line ? placed.line : undefined
          return {
            range: new monaco.Range(line, 1, line, 1),
            options: {
              stickiness: monaco.editor.TrackedRangeStickiness.NeverGrowsWhenTypingAtEdges,
              glyphMarginClassName: 'breakpoint' + (problem ? ' unplaced' : ''),
              glyphMarginHoverMessage: {
                value:
                  problem ?? (moved ? `Stops at line ${moved}, the next with code.` : 'Breakpoint'),
              },
            },
          }
        }),
    )
    drawing = false
    const state = debug?.read()
    if (state?.status !== 'stopped') return shown.clear()
    const call = state.stack[state.index]
    const marks: monaco.editor.IModelDeltaDecoration[] = []
    if (call?.path === path && call.line && call.line <= last) {
      const range = new monaco.Range(call.line, 1, call.line, 1)
      // Callers go on after the call that they wait for.
      const kind = state.stack.slice(0, state.index).some((c) => c.path) ? 'waiting' : 'next'
      const crashed = state.why.kind === 'crash' ? ' crashed' : ''
      marks.push({
        range,
        options: {
          isWholeLine: true,
          className: `debug-line ${kind}${crashed}`,
          glyphMarginClassName: `debug-arrow ${kind}${crashed}`,
        },
      })
      const lines = inline(model.getValue(), call.line, state.variables ?? [], state.globals ?? [])
      for (const { line, values } of lines) {
        const column = model.getLineMaxColumn(line)
        const text = (
          content: string,
          inlineClassName: string,
        ): monaco.editor.IModelDeltaDecoration => ({
          range: new monaco.Range(line, column, line, column),
          options: {
            showIfCollapsed: true,
            after: {
              content,
              inlineClassName,
              cursorStops: monaco.editor.InjectedTextCursorStops.None,
            },
          },
        })
        values.slice(0, most).forEach(({ name, value, changed }, i) => {
          marks.push(text((i ? '  ' : '    ') + name + ' ', 'line-value-name'))
          marks.push(text(value!, 'line-value' + (changed ? ' changed' : '')))
        })
      }
    }
    shown.set(marks)
  }
  const later = () => {
    frame ||= requestAnimationFrame(draw)
  }
  const { GUTTER_GLYPH_MARGIN, GUTTER_LINE_NUMBERS } = monaco.editor.MouseTargetType
  const gutter = (type: monaco.editor.MouseTargetType) =>
    type === GUTTER_GLYPH_MARGIN || type === GUTTER_LINE_NUMBERS
  const stops = [
    breakpoints.subscribe(later),
    ...[
      editor.onDidChangeModel(later),
      editor.onDidChangeModelContent(() => {
        if (drawing) return
        // Monaco moved the dots with the text.
        const path = file()
        const ranges = dots.getRanges()
        if (isCode(path) && ranges.length)
          breakpoints.move(
            path,
            ranges.map((range) => range.startLineNumber),
          )
        later()
      }),
      editor.onMouseDown(({ target, event }) => {
        const line = target.position?.lineNumber
        if (!line || !event.leftButton || !gutter(target.type) || !isCode(file())) return
        hint.clear()
        breakpoints.toggle(file(), line)
      }),
      editor.onMouseMove(({ target }) => {
        const line = target.position?.lineNumber
        if (
          !line ||
          !gutter(target.type) ||
          !isCode(file()) ||
          breakpoints.in(file()).includes(line)
        )
          return hint.clear()
        hint.set([
          {
            range: new monaco.Range(line, 1, line, 1),
            options: { glyphMarginClassName: 'breakpoint hint' },
          },
        ])
      }),
      editor.onMouseLeave(() => hint.clear()),
    ].map((listener) => () => listener.dispose()),
  ]
  later()
  return {
    later,
    stop() {
      cancelAnimationFrame(frame)
      stops.forEach((stop) => stop())
      for (const marks of [dots, hint, shown]) marks.clear()
    },
  }
}
