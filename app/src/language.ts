const languages: [RegExp, string, string][] = [
  [/\.vh?$/, 'verilog', 'Verilog'],
  [/\.svh?$/, 'systemverilog', 'SystemVerilog'],
  [/\.vhdl?$/, 'vhdl', 'VHDL'],
  [/\.py$/, 'python', 'Python'],
  [/\.rs$/, 'rust', 'Rust'],
  [/\.(toml|lock|properties)$/, 'ini', 'TOML'],
  [/\.md$/, 'markdown', 'Markdown'],
  [/\.(cpp|cc|c|h|hpp|ino)$/, 'cpp', 'C++'],
  [/\.(asm|inc)$/i, 'pioc', 'PIOC assembly'],
]
export function languageOf(path: string) {
  const [, id, label] = languages.find(([ext]) => ext.test(path)) ?? [
    null,
    'plaintext',
    'Plain text',
  ]
  return { id, label }
}
