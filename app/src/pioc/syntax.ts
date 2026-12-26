import type { languages } from 'monaco-editor/editor'
import { instructions } from './instructions.ts'

export const configuration: languages.LanguageConfiguration = {
  comments: { lineComment: ';' },
  brackets: [['(', ')']],
  autoClosingPairs: [{ open: '(', close: ')' }],
}

export const syntax: languages.IMonarchLanguage = {
  ignoreCase: true,
  keywords: Object.keys(instructions),
  tokenizer: {
    root: [
      // Comments that the tools read stand out.
      [/(;\s*)(sim|timing)(:)(.*)$/, ['comment', 'keyword', 'comment', 'string']],
      [/;.*$/, 'comment'],
      [/^\s*[a-z_]\w*:/, 'type'],
      [/\b0x[\da-f]+|\b0b[01]+|\b0d\d+|\b[hbd]'\w+'|\b\d+\b|'.'/, 'number'],
      [/\b(sfr|sb|wb|bi|bo|bio)_\w+/, 'type'],
      [/[a-z_]\w*/, { cases: { '@keywords': 'keyword', '@default': 'identifier' } }],
    ],
  },
}
