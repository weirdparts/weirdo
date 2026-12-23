import * as m from 'monaco-editor/editor'
import 'monaco-editor/editor/contrib/parameterHints/browser/parameterHints'
import type { SymbolInfo } from './symbols'
import type { Location } from './QuickOpen'

// Local declarations and starter APIs. No remote language server or project upload.
const sdk: Record<string, string[]> = {
  cpp: [
    'pinMode(pin, mode)',
    'digitalWrite(pin, value)',
    'digitalRead(pin)',
    'delay(ms)',
    'millis()',
    'Serial.begin(baud)',
    'Serial.print(value)',
    'Serial.println(value)',
    'Serial.read()',
    'Serial.available()',
    'Serial.write(data)',
  ],
  rust: [
    'board::init()',
    'core::hint::spin_loop()',
    'Timer::after_millis(ms)',
    'set_outputs(mask)',
    'write(value)',
    'read(buf)',
  ],
  python: [
    'print(value)',
    'range(stop)',
    'len(object)',
    'time.sleep(seconds)',
    'time.sleep_ms(milliseconds)',
    'Pin(id, mode)',
    'value(level)',
  ],
  verilog: [
    'always',
    'assign',
    'begin',
    'end',
    'endmodule',
    'input',
    'output',
    'reg',
    'wire',
    'localparam',
  ],
}
export function intelligence(
  editor: m.editor.IStandaloneCodeEditor,
  get: () => SymbolInfo[],
  go: (loc: Location) => void,
) {
  const current = (model: m.editor.ITextModel) => model === editor.getModel()
  function available(model: m.editor.ITextModel) {
    return [
      ...get().map((s) => ({ name: s.name, signature: s.signature })),
      ...(sdk[model.getLanguageId()] ?? []).map((signature) => ({
        signature,
        name: signature.split('(')[0].split(/\.|::/).at(-1)!,
      })),
    ]
  }
  const handles = [
    editor.addAction({
      id: 'weirdo.definition',
      label: 'Go to project definition',
      keybindings: [m.KeyCode.F12],
      run() {
        const model = editor.getModel(),
          pos = editor.getPosition()
        if (!model || !pos) return
        const name = model.getWordAtPosition(pos)?.word
        const hits = get().filter((s) => s.name === name)
        const hit = hits.find((s) => model.uri.path.endsWith('/' + s.path)) ?? hits[0]
        if (hit) go(hit)
      },
    }),
  ]
  for (const lang of Object.keys(sdk)) {
    handles.push(
      m.languages.registerCompletionItemProvider(lang, {
        triggerCharacters: ['.', ':'],
        provideCompletionItems(model, pos) {
          if (!current(model)) return
          const w = model.getWordUntilPosition(pos)
          const range = new m.Range(pos.lineNumber, w.startColumn, pos.lineNumber, pos.column)
          return {
            suggestions: available(model).map(({ name, signature }) => ({
              label: name,
              detail: signature,
              insertText: name,
              range,
              kind: signature.includes('(')
                ? m.languages.CompletionItemKind.Function
                : m.languages.CompletionItemKind.Variable,
            })),
          }
        },
      }),
      m.languages.registerHoverProvider(lang, {
        provideHover(model, pos) {
          if (!current(model)) return
          const name = model.getWordAtPosition(pos)?.word
          const hit = available(model).find((s) => s.name === name)
          if (hit)
            return {
              contents: [
                {
                  value:
                    '\x60\x60\x60' +
                    lang +
                    '\n' +
                    hit.signature.replaceAll('\x60', '') +
                    '\n\x60\x60\x60',
                },
              ],
            }
        },
      }),
      m.languages.registerSignatureHelpProvider(lang, {
        signatureHelpTriggerCharacters: ['(', ','],
        provideSignatureHelp(model, pos) {
          if (!current(model)) return
          const call = model
            .getLineContent(pos.lineNumber)
            .slice(0, pos.column - 1)
            .match(/(\w+)\(([^()]*)$/)
          if (!call) return
          const hit = available(model).find((s) => s.name === call[1] && s.signature.includes('('))
          if (!hit) return
          const args = hit.signature.split('(')[1].split(')')[0]
          const parameters = args ? args.split(',').map((a) => ({ label: a.trim() })) : []
          return {
            dispose() {},
            value: {
              activeSignature: 0,
              activeParameter: call[2].split(',').length - 1,
              signatures: [{ label: hit.signature, parameters }],
            },
          }
        },
      }),
    )
  }
  return () => handles.forEach((h) => h.dispose())
}
