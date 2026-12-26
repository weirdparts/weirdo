import * as monaco from 'monaco-editor/editor'
import EditorWorker from 'monaco-editor/editor/editor.worker?worker'
import 'monaco-editor/languages/definitions/cpp/register'
import 'monaco-editor/languages/definitions/rust/register'
import 'monaco-editor/languages/definitions/python/register'
import 'monaco-editor/languages/definitions/systemverilog/register'
import 'monaco-editor/languages/definitions/ini/register'
import 'monaco-editor/languages/definitions/markdown/register'
import 'monaco-editor/editor/browser/coreCommands'
import 'monaco-editor/editor/contrib/find/browser/findController'
import 'monaco-editor/editor/contrib/format/browser/formatActions'
import 'monaco-editor/editor/contrib/folding/browser/folding'
import 'monaco-editor/editor/contrib/bracketMatching/browser/bracketMatching'
import 'monaco-editor/editor/contrib/clipboard/browser/clipboard'
import 'monaco-editor/editor/contrib/suggest/browser/suggestController'
import 'monaco-editor/editor/contrib/comment/browser/comment'
import 'monaco-editor/editor/contrib/codeAction/browser/codeActionContributions'
import 'monaco-editor/editor/contrib/hover/browser/hoverContribution'
import 'monaco-editor/editor/contrib/contextmenu/browser/contextmenu'
import 'monaco-editor/editor/contrib/wordOperations/browser/wordOperations'
import 'monaco-editor/editor/contrib/linesOperations/browser/linesOperations'
import 'monaco-editor/editor/contrib/multicursor/browser/multicursor'
import 'monaco-editor/editor/contrib/wordHighlighter/browser/wordHighlighter'
import 'monaco-editor/editor/contrib/cursorUndo/browser/cursorUndo'
import 'monaco-editor/editor/contrib/indentation/browser/indentation'
import 'monaco-editor/editor/contrib/smartSelect/browser/smartSelect'
import 'monaco-editor/editor/contrib/parameterHints/browser/parameterHints'
import 'monaco-editor/editor/contrib/gotoSymbol/browser/goToCommands'
import 'monaco-editor/editor/contrib/gotoSymbol/browser/link/goToDefinitionAtPosition'
import * as pioc from './pioc/syntax'
import { configuration, syntax } from './verilog/vhdlSyntax'

monaco.languages.register({ id: 'vhdl', extensions: ['.vhd', '.vhdl'], aliases: ['VHDL'] })
monaco.languages.setMonarchTokensProvider('vhdl', syntax)
monaco.languages.setLanguageConfiguration('vhdl', configuration)
monaco.languages.register({ id: 'pioc', extensions: ['.asm'], aliases: ['PIOC assembly'] })
monaco.languages.setMonarchTokensProvider('pioc', pioc.syntax)
monaco.languages.setLanguageConfiguration('pioc', pioc.configuration)

globalThis.MonacoEnvironment = { getWorker: () => new EditorWorker() }

monaco.editor.defineTheme('weirdo-light', {
  base: 'vs',
  inherit: true,
  rules: [
    { token: 'comment', foreground: '69756F', fontStyle: 'italic' },
    { token: 'keyword', foreground: '8B4693' },
    { token: 'number', foreground: 'A85418' },
    { token: 'string', foreground: '10734F' },
    { token: 'identifier', foreground: '234A6B' },
    { token: 'type', foreground: '00787B' },
  ],
  colors: {
    'editor.background': '#FFFFFF',
    'editor.foreground': '#212922',
    'editorLineNumber.foreground': '#8D958F',
    'editorLineNumber.activeForeground': '#14563D',
    'editor.lineHighlightBackground': '#F4F8F5',
    'editor.lineHighlightBorder': '#00000000',
    'editor.selectionBackground': '#C9E8D7',
    'editorIndentGuide.background1': '#EBEFEC',
    'editorCursor.foreground': '#176746',
    'editorWidget.background': '#F8FAF9',
    'editorWidget.border': '#CCD6D0',
    'editorSuggestWidget.selectedBackground': '#DBEEE2',
    'editorSuggestWidget.selectedForeground': '#25302B',
    'editorSuggestWidget.highlightForeground': '#176746',
    'editorSuggestWidget.focusHighlightForeground': '#176746',
    'editorLink.activeForeground': '#176746',
    'editorLightBulb.foreground': '#176746',
    'editorLightBulbAutoFix.foreground': '#176746',
    'diffEditor.insertedTextBackground': '#17674626',
    'diffEditor.insertedLineBackground': '#17674614',
    'diffEditor.removedTextBackground': '#B1332626',
    'diffEditor.removedLineBackground': '#B1332612',
    focusBorder: '#338462',
  },
})
monaco.editor.defineTheme('weirdo-dark', {
  base: 'vs-dark',
  inherit: true,
  rules: [
    { token: 'comment', foreground: '83948B', fontStyle: 'italic' },
    { token: 'keyword', foreground: 'D3A0DB' },
    { token: 'number', foreground: 'E5A878' },
    { token: 'string', foreground: '8FD6AE' },
    { token: 'identifier', foreground: 'BCD6EA' },
    { token: 'type', foreground: '7CCFCF' },
  ],
  colors: {
    'editor.background': '#1A1E1C',
    'editor.foreground': '#DFE8E3',
    'editorLineNumber.foreground': '#66736C',
    'editorLineNumber.activeForeground': '#A9D9C0',
    'editor.lineHighlightBackground': '#212723',
    'editor.lineHighlightBorder': '#00000000',
    'editor.selectionBackground': '#2A5744',
    'editorIndentGuide.background1': '#2B332F',
    'editorCursor.foreground': '#74D3A4',
    'editorWidget.background': '#212723',
    'editorWidget.border': '#3D4842',
    'editorSuggestWidget.selectedBackground': '#1F4333',
    'editorSuggestWidget.highlightForeground': '#74D3A4',
    'editorSuggestWidget.focusHighlightForeground': '#74D3A4',
    'editorLink.activeForeground': '#74D3A4',
    'editorLightBulb.foreground': '#74D3A4',
    'editorLightBulbAutoFix.foreground': '#74D3A4',
    'diffEditor.insertedTextBackground': '#74D3A433',
    'diffEditor.insertedLineBackground': '#74D3A41A',
    'diffEditor.removedTextBackground': '#FF9D9738',
    'diffEditor.removedLineBackground': '#FF9D971A',
    focusBorder: '#4FA87F',
  },
})
export const themeName = (dark: boolean) => (dark ? 'weirdo-dark' : 'weirdo-light')
export const font = 'Sometype Mono, monospace'
export { monaco }
