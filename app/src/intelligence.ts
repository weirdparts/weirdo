import * as m from 'monaco-editor/editor'
import type { SymbolInfo } from './symbols'
import type { Location } from './QuickOpen'
import { builtins } from './pioc/instructions'
import { assemblyTools } from './pioc/editor'
import { hasProgram } from './pioc/program'
import { verilogTools } from './verilog/editor'
import { isPython } from './verilog/files'
import type { Files } from './workspace'

// Local declarations and starter APIs. No remote language server or project upload.
const sdk: Record<string, string[]> = {
  cpp: [
    'OUTPUT',
    'INPUT',
    'INPUT_PULLUP',
    'HIGH',
    'LOW',
    'LED_BUILTIN',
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
}
const cocotb = [
  'cocotb.test()',
  'cocotb.start_soon(coroutine)',
  'Clock(signal, period, unit="ns")',
  'ClockCycles(signal, cycles)',
  'RisingEdge(signal)',
  'FallingEdge(signal)',
  'ReadOnly()',
  'Timer(time, unit="ns")',
  'print(value)',
  'range(stop)',
  'len(object)',
]
const pathOf = (model: m.editor.ITextModel) => model.uri.path.split('/').slice(2).join('/')
/** Whether the circuit has the names here, as in `dut.count` of a Python testbench. */
const inCircuit = (model: m.editor.ITextModel, { lineNumber, column }: m.IPosition) =>
  isPython(pathOf(model)) &&
  /\bdut\.[\w.]*$/.test(model.getLineContent(lineNumber).slice(0, column - 1))
export function intelligence(
  editor: m.editor.IStandaloneCodeEditor,
  get: () => SymbolInfo[],
  files: () => Files,
  go: (loc: Location) => void,
  modelFor: (path: string) => m.editor.ITextModel,
  add: (path: string, text: string) => void,
) {
  const current = (model: m.editor.ITextModel) => model === editor.getModel()
  function available(model: m.editor.ITextModel) {
    const path = pathOf(model)
    const own = isPython(path)
      ? cocotb
      : path.endsWith('.rs') && hasProgram(path, model.getValue())
        ? builtins
        : (sdk[model.getLanguageId()] ?? [])
    return [
      ...get().map((s) => ({ name: s.name, signature: s.signature })),
      ...own.map((signature) => ({
        signature,
        name: signature.split(/[({]/)[0].split(/\.|::/).at(-1)!,
      })),
    ]
  }
  const handles = [
    m.editor.registerEditorOpener({
      openCodeEditor(source, resource, target) {
        const path = resource.path.split('/').slice(2).join('/')
        if (source !== editor || !Object.hasOwn(files(), path)) return false
        const at = !target
          ? { line: 1, column: 1 }
          : 'startLineNumber' in target
            ? { line: target.startLineNumber, column: target.startColumn }
            : { line: target.lineNumber, column: target.column }
        go({ path, ...at })
        return true
      },
    }),
    ...verilogTools(editor, files, modelFor, add),
    ...assemblyTools(editor),
  ]
  for (const lang of Object.keys(sdk)) {
    handles.push(
      m.languages.registerDefinitionProvider(lang, {
        provideDefinition(model, pos) {
          if (!current(model)) return
          const name = model.getWordAtPosition(pos)?.word
          const hits = get().filter((s) => s.name === name)
          // Prefer a body over a prototype, then the open file over the others.
          const bodies = hits.filter((s) => !/\)\s*;$/.test(s.signature))
          const found = bodies.length ? bodies : hits
          const local = found.filter((s) => model.uri.path.endsWith('/' + s.path))
          return (local.length ? local : found).map((s) => ({
            uri: modelFor(s.path).uri,
            range: new m.Range(s.line, s.column, s.line, s.column + s.name.length),
          }))
        },
      }),
      m.languages.registerCompletionItemProvider(lang, {
        triggerCharacters: ['.', ':'],
        provideCompletionItems(model, pos) {
          if (!current(model) || inCircuit(model, pos)) return
          const w = model.getWordUntilPosition(pos)
          const range = new m.Range(pos.lineNumber, w.startColumn, pos.lineNumber, pos.column)
          const seen = new Set<string>()
          return {
            suggestions: available(model)
              .filter(({ name }) => !seen.has(name) && seen.add(name))
              .map(({ name, signature }) => ({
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
          if (!current(model) || inCircuit(model, pos)) return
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
