import { defineConfig, type Plugin } from 'vite'
import react from '@vitejs/plugin-react'
import tailwind from '@tailwindcss/vite'
import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'

// Library notices for the separately packaged tools, fonts and API reference.
const notices = [
  'notices/sources.txt',
  '../LICENSE-MIT',
  '../LICENSE-APACHE',
  'notices/gnu.txt',
  'notices/wasm.txt',
  'notices/runtimes.txt',
  '../runtimes/libc/COPYING.NEWLIB',
  'notices/synthesis.txt',
  'notices/python.txt',
  '../crates/weird-agrv2k/data/NOTICE',
  'node_modules/@bjorn3/browser_wasi_shim/LICENSE-MIT',
  'node_modules/@fontsource-variable/rubik/LICENSE',
  'node_modules/@fontsource/sometype-mono/LICENSE',
  'node_modules/monaco-editor/ThirdPartyNotices.txt',
  'node_modules/@scalar/api-reference/LICENSE',
  'node_modules/@scalar/api-reference/THIRD_PARTY_NOTICES',
]
const licenses: Plugin = {
  name: 'licenses',
  apply: 'build',
  generateBundle() {
    const source = notices.map((path) => readFileSync(path, 'utf8')).join('\n\n')
    this.emitFile({ type: 'asset', fileName: 'licenses.txt', source })
  },
}

/** Python for testbenches, which the browser gets when a project first uses it. */
const python: Plugin = {
  name: 'python',
  apply: 'build',
  generateBundle() {
    const files = ['pyodide.mjs', 'pyodide.asm.mjs', 'pyodide.asm.wasm']
    files.push('python_stdlib.zip', 'pyodide-lock.json')
    for (const path of [
      ...files.map((name) => 'node_modules/pyodide/' + name),
      '../toolchains/cocotb/cocotb.pack',
    ])
      this.emitFile({
        type: 'asset',
        fileName: 'python/' + path.split('/').at(-1),
        source: readFileSync(path),
      })
  },
}

const headers = {
  'Cross-Origin-Opener-Policy': 'same-origin',
  'Cross-Origin-Embedder-Policy': 'require-corp',
}
export default defineConfig(({ mode }) => ({
  resolve: {
    alias:
      mode === 'desktop'
        ? ['Terminal', 'Device', 'Git', 'build'].map((name) => ({
            find: new RegExp('^\\./' + name + '$'),
            replacement: resolve(
              'src/desktop/' + (name === 'build' ? 'compiler.ts' : name + '.tsx'),
            ),
          }))
        : [],
  },
  plugins: [react(), tailwind(), licenses, python],
  build: { license: { fileName: 'client-licenses.txt' } },
  publicDir: mode === 'desktop' ? false : '../web/compiler/pack',
  preview: { headers },
  server: { headers, fs: { allow: [resolve('..')] } },
  worker: { format: 'es' },
}))
