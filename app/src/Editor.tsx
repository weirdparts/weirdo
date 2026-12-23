import { useEffect, useRef, useImperativeHandle, type Ref } from 'react'
import * as monaco from 'monaco-editor/editor'
import EditorWorker from 'monaco-editor/editor/editor.worker?worker'
import 'monaco-editor/languages/definitions/cpp/register'
import 'monaco-editor/languages/definitions/rust/register'
import 'monaco-editor/languages/definitions/python/register'
import 'monaco-editor/languages/definitions/ini/register'
import 'monaco-editor/editor/browser/coreCommands'
import 'monaco-editor/editor/contrib/find/browser/findController'
import 'monaco-editor/editor/contrib/folding/browser/folding'
import 'monaco-editor/editor/contrib/bracketMatching/browser/bracketMatching'
import 'monaco-editor/editor/contrib/clipboard/browser/clipboard'
import 'monaco-editor/editor/contrib/suggest/browser/suggestController'
import 'monaco-editor/editor/contrib/comment/browser/comment'
import 'monaco-editor/editor/contrib/hover/browser/hoverContribution'
import 'monaco-editor/editor/contrib/contextmenu/browser/contextmenu'
import 'monaco-editor/editor/contrib/wordOperations/browser/wordOperations'
import 'monaco-editor/editor/contrib/linesOperations/browser/linesOperations'
import 'monaco-editor/editor/contrib/multicursor/browser/multicursor'
import 'monaco-editor/editor/contrib/wordHighlighter/browser/wordHighlighter'
import 'monaco-editor/editor/contrib/cursorUndo/browser/cursorUndo'
import 'monaco-editor/editor/contrib/indentation/browser/indentation'
import 'monaco-editor/editor/contrib/smartSelect/browser/smartSelect'
import type { Location } from './QuickOpen'
import { intelligence } from './intelligence'
import type { SymbolInfo } from './symbols'
import { readOnly, type Files } from './workspace'
import type { Diagnostic } from './build'

monaco.languages.register({ id: 'verilog', extensions: ['.v'] })
monaco.languages.setMonarchTokensProvider('verilog', {
  tokenizer: {
    root: [
      [/\/\/.*/, 'comment'],
      [
        /\b(module|endmodule|wire|reg|input|output|assign|always|begin|end|if|else|posedge|negedge|localparam|parameter)\b/,
        'keyword',
      ],
      [/\b\d+('[bhd][0-9a-fA-F_]+)?\b/, 'number'],
    ],
  },
})
globalThis.MonacoEnvironment = { getWorker: () => new EditorWorker() }
monaco.editor.defineTheme('paper', {
  base: 'vs',
  inherit: true,
  rules: [
    { token: 'comment', foreground: '75817C', fontStyle: 'italic' },
    { token: 'keyword', foreground: '8B4693' },
    { token: 'number', foreground: 'A85418' },
    { token: 'string', foreground: '10734F' },
    { token: 'identifier', foreground: '234A6B' },
    { token: 'type', foreground: '00787B' },
  ],
  colors: {
    'editor.background': '#FFFFFF',
    'editor.foreground': '#212922',
    'editorLineNumber.foreground': '#9CA39E',
    'editorLineNumber.activeForeground': '#14563D',
    'editor.lineHighlightBackground': '#F4F8F5',
    'editor.selectionBackground': '#C9E8D7',
    'editorIndentGuide.background1': '#EBEFEC',
  },
})
type Props = {
  path: string
  files: Files
  onEdit: (path: string, text: string) => void
  problems: Diagnostic[]
  jump?: Location
  symbols: SymbolInfo[]
  go: (loc: Location) => void
  pane?: string
  fontSize: number
  dark: boolean
  ref?: Ref<{ focus: () => void }>
  onCursor: (pos: string) => void
}
export default function Editor({
  ref,
  symbols,
  go,
  pane = 'left',
  fontSize,
  dark,
  path,
  files,
  onEdit,
  problems,
  jump,
  onCursor,
}: Props) {
  const host = useRef<HTMLDivElement>(null)
  const view = useRef<monaco.editor.IStandaloneCodeEditor | null>(null)
  useImperativeHandle(ref, () => ({ focus: () => view.current?.focus() }), [])
  const models = useRef(new Map<string, monaco.editor.ITextModel>())
  const states = useRef(new Map<string, monaco.editor.ICodeEditorViewState>())
  const syncing = useRef(false)
  const tools = useRef({ symbols, go })
  tools.current = { symbols, go }
  const edit = useRef(onEdit)
  edit.current = onEdit
  useEffect(() => {
    const editor = monaco.editor.create(host.current!, {
      model: null,
      theme: dark ? 'vs-dark' : 'paper',
      automaticLayout: true,
      fontFamily: 'Sometype Mono, monospace',
      fontSize: 14,
      lineHeight: 23,
      minimap: { enabled: false },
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
      (loc) => tools.current.go(loc),
    )
    const cursor = editor.onDidChangeCursorPosition(({ position: p }) =>
      onCursor('Ln ' + p.lineNumber + ', Col ' + p.column),
    )
    document.fonts.ready.then(() => monaco.editor.remeasureFonts())
    return () => {
      stop()
      cursor.dispose()
      editor.dispose()
      models.current.forEach((m) => m.dispose())
      models.current.clear()
    }
  }, [])
  useEffect(() => view.current?.updateOptions({ fontSize, lineHeight: fontSize + 9 }), [fontSize])
  useEffect(() => monaco.editor.setTheme(dark ? 'vs-dark' : 'paper'), [dark])
  useEffect(() => {
    const editor = view.current!
    const locked = readOnly(path)
    let model = models.current.get(path)
    if (!model) {
      model = monaco.editor.createModel(
        files[path],
        path.endsWith('.v')
          ? 'verilog'
          : path.endsWith('.py')
            ? 'python'
            : path.endsWith('.rs')
              ? 'rust'
              : path.endsWith('.toml') || path.endsWith('.lock')
                ? 'ini'
                : path.endsWith('.md')
                  ? 'plaintext'
                  : 'cpp',
        monaco.Uri.file('/' + pane + '/' + path),
      )
      models.current.set(path, model)
      if (!locked)
        model.onDidChangeContent(() => {
          if (!syncing.current) edit.current(path, model!.getValue())
        })
    }
    editor.setModel(model)
    editor.updateOptions({ readOnly: locked })
    const saved = states.current.get(path)
    if (saved) editor.restoreViewState(saved)
    if (document.activeElement === document.body) editor.focus()
    return () => {
      const s = editor.saveViewState()
      if (s) states.current.set(path, s)
    }
  }, [path])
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
          .map((p) => ({
            severity: monaco.MarkerSeverity.Error,
            message: p.message,
            startLineNumber: p.line,
            startColumn: p.column,
            endLineNumber: p.line,
            endColumn: p.column + 1,
          })),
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
