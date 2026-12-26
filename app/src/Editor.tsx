import { useEffect, useRef, useImperativeHandle, type Ref } from 'react'
import { font, monaco, themeName } from './monaco'
import { languageOf } from './language'
import type { Location } from './QuickOpen'
import { intelligence } from './intelligence'
import type { SymbolInfo } from './symbols'
import { readOnly, type Files } from './workspace'
import type { Diagnostic } from './build'
import { decorate as decorateSpare } from './circuit/decorate'
import type { Spare } from './circuit/spare'
import { decorate } from './moment/decorate'
import type { Moment } from './moment/store'
import { decorate as decorateProof } from './prove/decorate'
import type { Check } from './prove/run'
import type { Proof } from './prove/store'
import { decorate as decorateCoverage } from './coverage/decorate'
import type { Coverage } from './coverage/store'
import { decorate as decorateDebug } from './debug/decorate'
import type { Breakpoints } from './debug/breakpoints'
import type { Debugger } from './debug/debugger'
import { decorate as decorateClocks } from './pioc/decorate'
import type { Programs } from './pioc/live'

type Props = {
  path: string
  files: Files
  onEdit: (path: string, text: string) => void
  problems: Diagnostic[]
  jump?: Location
  moment: Moment
  proof: Proof
  coverage: Coverage
  spare: Spare
  /** Show the signals that lead to a result. */
  openProof: (check: Check) => void
  /** Set when the board has a debugger. */
  breakpoints?: Breakpoints
  session?: Debugger
  /** The PIOC programs whose clocks to show. */
  clocks?: Programs
  symbols: SymbolInfo[]
  go: (loc: Location) => void
  pane?: string
  fontSize: number
  wrap: boolean
  minimap: boolean
  dark: boolean
  ref?: Ref<{ focus: () => void; format: () => void }>
  onCursor: (pos: string) => void
}
export default function Editor({
  ref,
  symbols,
  go,
  pane = 'left',
  fontSize,
  wrap,
  minimap,
  dark,
  path,
  files,
  onEdit,
  problems,
  jump,
  moment,
  proof,
  coverage,
  spare,
  openProof,
  breakpoints,
  session,
  clocks,
  onCursor,
}: Props) {
  const host = useRef<HTMLDivElement>(null)
  const view = useRef<monaco.editor.IStandaloneCodeEditor | null>(null)
  useImperativeHandle(
    ref,
    () => ({
      focus: () => view.current?.focus(),
      format: () => void view.current?.getAction('editor.action.formatDocument')?.run(),
    }),
    [],
  )
  const models = useRef(new Map<string, monaco.editor.ITextModel>())
  const states = useRef(new Map<string, monaco.editor.ICodeEditorViewState>())
  const syncing = useRef(false)
  const tools = useRef({ symbols, go, openProof })
  tools.current = { symbols, go, openProof }
  const showClocks = useRef<ReturnType<typeof decorateClocks>>(null)
  const running = useRef(session)
  running.current = session
  const edit = useRef(onEdit)
  edit.current = onEdit
  const sources = useRef(files)
  sources.current = files
  function modelFor(file: string) {
    let model = models.current.get(file)
    if (!model) {
      model = monaco.editor.createModel(
        sources.current[file],
        languageOf(file).id,
        monaco.Uri.file('/' + pane + '/' + file),
      )
      models.current.set(file, model)
      if (!readOnly(file))
        model.onDidChangeContent(() => {
          if (!syncing.current) edit.current(file, model!.getValue())
        })
    }
    return model
  }
  useEffect(() => {
    const editor = monaco.editor.create(host.current!, {
      model: null,
      theme: themeName(dark),
      automaticLayout: true,
      fontFamily: font,
      fontSize: 14,
      lineHeight: 23,
      padding: { top: 14 },
      lineNumbersMinChars: 3,
      scrollBeyondLastLine: false,
      tabSize: 4,
      renderLineHighlight: 'all',
      fixedOverflowWidgets: true,
      overviewRulerBorder: false,
      scrollbar: { verticalScrollbarSize: 10, horizontalScrollbarSize: 10 },
      ariaLabel: 'Source code',
    })
    view.current = editor
    const stop = intelligence(
      editor,
      () => tools.current.symbols,
      () => sources.current,
      (loc) => tools.current.go(loc),
      (path) => modelFor(path),
      (path, text) => edit.current(path, text),
    )
    const cursor = editor.onDidChangeCursorPosition(({ position: p }) =>
      onCursor('Ln ' + p.lineNumber + ', Col ' + p.column),
    )
    const undecorate = decorate(editor, moment)
    const unprove = decorateProof(editor, proof, (check) => tools.current.openProof(check))
    const unspare = decorateSpare(editor, spare)
    const uncover = decorateCoverage(editor, coverage)
    showClocks.current = decorateClocks(editor)
    document.fonts.ready.then(() => monaco.editor.remeasureFonts())
    return () => {
      stop()
      undecorate()
      unprove()
      unspare()
      uncover()
      cursor.dispose()
      editor.dispose()
      models.current.forEach((m) => m.dispose())
      models.current.clear()
    }
  }, [])
  useEffect(
    () =>
      view.current?.updateOptions({
        fontSize,
        lineHeight: fontSize + 9,
        wordWrap: wrap ? 'on' : 'off',
        minimap: { enabled: minimap },
      }),
    [fontSize, wrap, minimap],
  )
  useEffect(() => monaco.editor.setTheme(themeName(dark)), [dark])
  useEffect(() => {
    if (!breakpoints) return
    const { later, stop } = decorateDebug(view.current!, {
      breakpoints,
      session: () => running.current,
    })
    const look = () => {
      later()
      const state = session?.read()
      if (state?.status !== 'stopped') return
      const { path, line } = state.stack[state.index] ?? {}
      if (path === view.current?.getModel()?.uri.path.split('/').slice(2).join('/') && line)
        view.current!.revealLineInCenterIfOutsideViewport(line)
    }
    look()
    const unsubscribe = session?.subscribe(look)
    return () => {
      unsubscribe?.()
      stop()
    }
  }, [breakpoints, session, path])
  useEffect(() => {
    const editor = view.current!
    const locked = readOnly(path)
    const model = modelFor(path)
    editor.setModel(model)
    editor.updateOptions({ readOnly: locked })
    const saved = states.current.get(path)
    if (saved) editor.restoreViewState(saved)
    const at = editor.getPosition()
    if (at) onCursor('Ln ' + at.lineNumber + ', Col ' + at.column)
    if (document.activeElement === document.body) editor.focus()
    return () => {
      const s = editor.saveViewState()
      if (s) states.current.set(path, s)
    }
  }, [path])
  useEffect(() => showClocks.current!(clocks, path), [clocks, path])
  useEffect(() => {
    for (const file of models.current.keys()) {
      if (!Object.hasOwn(files, file)) {
        models.current.get(file)?.dispose()
        models.current.delete(file)
        states.current.delete(file)
        continue
      }
      const model = models.current.get(file)
      if (model && model.getValue() !== files[file]) {
        syncing.current = true
        try {
          model.pushStackElement()
          model.pushEditOperations(
            [],
            [{ range: model.getFullModelRange(), text: files[file] }],
            () => null,
          )
          model.pushStackElement()
        } finally {
          syncing.current = false
        }
      }
    }
  }, [files])
  useEffect(() => {
    for (const [file, model] of models.current)
      monaco.editor.setModelMarkers(
        model,
        'weirdo',
        problems
          .filter((p) => p.path === file)
          .map((p) => {
            const at = model.validatePosition({ lineNumber: p.line, column: p.column })
            const word = model.getWordAtPosition(at)
            return {
              severity:
                p.severity === 'warning'
                  ? monaco.MarkerSeverity.Warning
                  : monaco.MarkerSeverity.Error,
              message: p.message,
              startLineNumber: at.lineNumber,
              startColumn: word?.startColumn ?? at.column,
              endLineNumber: at.lineNumber,
              endColumn: word?.endColumn ?? at.column + 1,
            }
          }),
      )
  }, [problems, path])
  useEffect(() => {
    if (!jump || jump.path !== path) return
    const model = view.current!.getModel()!
    const position = model.validatePosition({ lineNumber: jump.line, column: jump.column })
    const line = position.lineNumber
    view.current!.setSelection(
      new monaco.Range(line, position.column, line, position.column + (jump.length ?? 0)),
    )
    view.current!.revealPositionInCenterIfOutsideViewport(position)
    view.current!.focus()
  }, [jump])
  return <div ref={host} className="absolute inset-0" />
}
