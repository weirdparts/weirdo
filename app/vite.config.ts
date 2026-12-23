import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import tailwind from '@tailwindcss/vite'
import { resolve } from 'node:path'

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
  plugins: [react(), tailwind()],
  build: { license: { fileName: 'client-licenses.txt' } },
  publicDir: mode === 'desktop' ? false : '../web/compiler/pack',
  preview: { headers },
  server: { headers, fs: { allow: [resolve('..')] } },
  worker: { format: 'es' },
}))
