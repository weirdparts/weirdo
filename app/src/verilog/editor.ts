import * as m from 'monaco-editor/editor'
import type { Files } from '../workspace'
import { definition, suggestions, type Suggestion } from './language'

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
) {
  // The model has the newest text. React may not have seen it yet.
  function at(model: m.editor.ITextModel, position: m.IPosition) {
    if (model !== editor.getModel()) return
    const path = model.uri.path.split('/').slice(2).join('/')
    const text = model.getValue(m.editor.EndOfLinePreference.LF)
    const before = model.getValueInRange(
      new m.Range(1, 1, position.lineNumber, position.column),
      m.editor.EndOfLinePreference.LF,
    )
    return [{ ...files(), [path]: text }, path, before.length] as const
  }
  return ['verilog', 'systemverilog'].flatMap((language) => [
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
        const found = query && definition(...query)
        const fence = '\x60\x60\x60'
        return (
          found && { contents: [{ value: [fence + language, found.signature, fence].join('\n') }] }
        )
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
          suggestions: suggestions(...query)
            .filter(({ name }) => !seen.has(name) && seen.add(name))
            .map(({ name, detail, kind, snippet }) => ({
              label: name,
              detail: kind === 'module' ? 'module' : detail,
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
}
