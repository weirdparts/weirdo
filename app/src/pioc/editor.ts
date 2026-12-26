import * as m from 'monaco-editor/editor'
import { help, ownNames, suggestions, type Suggestion } from './instructions'

const kinds: Record<Suggestion['kind'], keyof typeof m.languages.CompletionItemKind> = {
  instruction: 'Keyword',
  register: 'Variable',
  bit: 'Constant',
  own: 'Reference',
}

/** Completion, definitions and help for the PIOC's assembly in one editor. */
export function assemblyTools(editor: m.editor.IStandaloneCodeEditor) {
  const current = (model: m.editor.ITextModel) => model === editor.getModel()
  return [
    m.languages.registerHoverProvider('pioc', {
      provideHover(model, position) {
        const word = current(model) && model.getWordAtPosition(position)?.word
        const value = word && help(word, model.getValue())
        return value ? { contents: [{ value }] } : undefined
      },
    }),
    m.languages.registerDefinitionProvider('pioc', {
      provideDefinition(model, position) {
        const word = current(model) && model.getWordAtPosition(position)?.word
        const found = word && ownNames(model.getValue()).get(word.toUpperCase())
        return found
          ? { uri: model.uri, range: new m.Range(found.line, 1, found.line, word.length + 1) }
          : undefined
      },
    }),
    m.languages.registerCompletionItemProvider('pioc', {
      provideCompletionItems(model, { lineNumber, column }) {
        if (!current(model)) return
        const word = model.getWordUntilPosition({ lineNumber, column })
        const before = model.getLineContent(lineNumber).slice(0, word.startColumn - 1)
        const range = new m.Range(lineNumber, word.startColumn, lineNumber, column)
        return {
          suggestions: suggestions(before, model.getValue()).map(({ name, detail, kind }) => ({
            label: name,
            detail,
            insertText: name,
            range,
            kind: m.languages.CompletionItemKind[kinds[kind]],
          })),
        }
      },
    }),
  ]
}
