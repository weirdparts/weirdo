import * as m from 'monaco-editor/editor'
import { formatVerilog } from '../cli'
import { languageOf } from '../language'
import { notifyError } from '../toasts'
import type { Files } from '../workspace'
import { synchronize, type Block } from './blocks'
import { isPython } from './files'
import { definition, described, suggestions, type Suggestion } from './language'
import { library } from './library'

const kinds: Record<Suggestion['kind'], keyof typeof m.languages.CompletionItemKind> = {
  keyword: 'Keyword',
  module: 'Module',
  port: 'Field',
  constant: 'Constant',
  function: 'Function',
  signal: 'Variable',
}

/** Completion, definitions and hovers for the Verilog models of one editor. */
export function verilogTools(
  editor: m.editor.IStandaloneCodeEditor,
  files: () => Files,
  modelFor: (path: string) => m.editor.ITextModel,
  /** Add a file to the project. */
  add: (path: string, text: string) => void,
) {
  // Both editors of a split have their own.
  const addBlock = 'weirdo.addBlock.' + editor.getId()
  const adding = ({ name, path, text }: Block): m.languages.Command => ({
    id: addBlock,
    title: 'Add ' + name,
    arguments: [path, text],
  })
  // The model has the newest text. React may not have seen it yet.
  function at(model: m.editor.ITextModel, position: m.IPosition) {
    if (model !== editor.getModel()) return
    const path = model.uri.path.split('/').slice(2).join('/')
    if (path.endsWith('.py') && !isPython(path)) return
    const text = model.getValue(m.editor.EndOfLinePreference.LF)
    const before = model.getValueInRange(
      new m.Range(1, 1, position.lineNumber, position.column),
      m.editor.EndOfLinePreference.LF,
    )
    return [{ ...files(), [path]: text }, path, before.length] as const
  }
  const command = m.editor.registerCommand(addBlock, (_, path: string, text: string) => {
    if (!Object.hasOwn(files(), path)) add(path, text)
  })
  // Monaco has another shortcut on Linux.
  const shortcut = m.editor.addKeybindingRule({
    keybinding: m.KeyMod.Shift | m.KeyMod.Alt | m.KeyCode.KeyF,
    command: 'editor.action.formatDocument',
    when: 'editorTextFocus',
  })
  const fixing = ['verilog', 'systemverilog', 'vhdl'].map((language) =>
    m.languages.registerCodeActionProvider(language, {
      provideCodeActions(model, range, { markers }) {
        const query = at(model, range.getStartPosition())
        const actions = (query ? markers : []).flatMap((marker) => {
          const name = marker.message.match(/^`([\w$]+)`.* through a `sync` block/)?.[1]
          const [all, path] = query!
          const changes = name && synchronize(path, all[path], marker.startLineNumber, name)
          if (!changes) return []
          return {
            title: 'Add a sync block',
            kind: 'quickfix',
            isPreferred: true,
            diagnostics: [marker],
            command: adding(library.find((block) => block.name === 'sync')!),
            edit: {
              edits: changes.map(({ from, to, text }) => ({
                resource: model.uri,
                versionId: model.getVersionId(),
                textEdit: {
                  range: m.Range.fromPositions(model.getPositionAt(from), model.getPositionAt(to)),
                  text,
                },
              })),
            },
          }
        })
        return { actions, dispose() {} }
      },
    }),
  )
  const formatting = ['verilog', 'systemverilog'].map((language) =>
    m.languages.registerDocumentFormattingEditProvider(language, {
      async provideDocumentFormattingEdits(model) {
        try {
          const text = await formatVerilog(model.getValue(m.editor.EndOfLinePreference.LF))
          return [{ range: model.getFullModelRange(), text }]
        } catch (error) {
          notifyError(Error("Can't format this file: " + (error as Error).message))
        }
      },
    }),
  )
  // Python testbenches use the names of the circuit too.
  const reading = ['verilog', 'systemverilog', 'vhdl', 'python'].flatMap((language) => [
    m.languages.registerDefinitionProvider(language, {
      provideDefinition(model, position) {
        const query = at(model, position)
        const found = query && definition(...query)
        return (
          found && {
            uri: modelFor(found.path).uri,
            range: new m.Range(
              found.line,
              found.column,
              found.line,
              found.column + found.name.length,
            ),
          }
        )
      },
    }),
    m.languages.registerHoverProvider(language, {
      provideHover(model, position) {
        const query = at(model, position)
        if (!query) return
        const found = definition(...query)
        const text = found?.signature ?? (language === 'vhdl' && described(...query))
        const fence = '\x60\x60\x60'
        const own = found ? languageOf(found.path).id : language
        const shown = own === 'python' ? 'systemverilog' : own
        return text ? { contents: [{ value: [fence + shown, text, fence].join('\n') }] } : undefined
      },
    }),
    m.languages.registerCompletionItemProvider(language, {
      triggerCharacters: ['.', '\x60'],
      provideCompletionItems(model, position) {
        const query = at(model, position)
        if (!query) return
        const word = model.getWordUntilPosition(position)
        const range = new m.Range(
          position.lineNumber,
          word.startColumn,
          position.lineNumber,
          position.column,
        )
        const seen = new Set<string>()
        return {
          suggestions: suggestions(...query, library)
            .filter(({ name }) => !seen.has(name) && seen.add(name))
            .map(({ name, detail, kind, snippet, block }) => ({
              label: name,
              detail: block ? 'ready-made module' : kind === 'module' ? 'module' : detail,
              ...(block && { command: adding(block) }),
              ...(kind === 'module' && { documentation: detail }),
              kind: m.languages.CompletionItemKind[kinds[kind]],
              insertText: snippet ?? name,
              ...(snippet && {
                insertTextRules: m.languages.CompletionItemInsertTextRule.InsertAsSnippet,
              }),
              range,
            })),
        }
      },
    }),
  ])
  return [command, shortcut, ...fixing, ...formatting, ...reading]
}
