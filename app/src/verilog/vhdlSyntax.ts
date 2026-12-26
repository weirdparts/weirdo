import type { languages } from 'monaco-editor/editor'
import { keywords, standard } from './vhdl.ts'

export const configuration: languages.LanguageConfiguration = {
  comments: { lineComment: '--', blockComment: ['/*', '*/'] },
  brackets: [
    ['(', ')'],
    ['[', ']'],
  ],
  autoClosingPairs: [
    { open: '(', close: ')' },
    { open: '"', close: '"', notIn: ['string', 'comment'] },
  ],
  surroundingPairs: [
    { open: '(', close: ')' },
    { open: '"', close: '"' },
  ],
  indentationRules: {
    increaseIndentPattern:
      /^\s*(?!--)(.*\b(then|loop|generate|is|record|begin)|else|port|generic|.*\($|when\b.*=>)\s*(--.*)?$/i,
    decreaseIndentPattern: /^\s*(end\b|begin\b|else\b|elsif\b|\))/i,
  },
}

export const syntax: languages.IMonarchLanguage = {
  ignoreCase: true,
  keywords,
  types: standard.filter(([, , kind]) => kind === 'type').map(([name]) => name),
  values: ['true', 'false', 'note', 'warning', 'error', 'failure'],
  tokenizer: {
    root: [
      [/--.*$/, 'comment'],
      [/\/\*/, 'comment', '@comment'],
      [/\\[^\\]+\\/, 'identifier'],
      [/\d*[su]?[xbod]"[\w\-?]*"/, 'number'],
      [/"/, 'string', '@string'],
      // `clk'event` and `unsigned'("01")`
      [/([a-z]\w*)(')(?=[a-z(])/, ['identifier', 'delimiter']],
      [/'.'/, 'string'],
      [
        /[a-z]\w*/,
        {
          cases: {
            '@keywords': 'keyword',
            '@types': 'type',
            '@values': 'number',
            '@default': 'identifier',
          },
        },
      ],
      [/\d+#[\da-f_.]+#(e[+-]?\d+)?/, 'number'],
      [/\d[\d_]*(\.[\d_]+)?(e[+-]?\d+)?/, 'number'],
      [/[()[\]]/, '@brackets'],
      [/[;,.]/, 'delimiter'],
    ],
    comment: [
      [/[^*]+/, 'comment'],
      [/\*\//, 'comment', '@pop'],
      [/\*/, 'comment'],
    ],
    string: [
      [/[^"]+/, 'string'],
      [/""/, 'string'],
      [/"/, 'string', '@pop'],
    ],
  },
}
