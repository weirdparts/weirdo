import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import tailwind from '@tailwindcss/vite'
import { resolve } from 'node:path'

const headers = {
  'Cross-Origin-Opener-Policy': 'same-origin',
  'Cross-Origin-Embedder-Policy': 'require-corp',
}
export default defineConfig({
  plugins: [react(), tailwind()],
  build: { license: { fileName: 'client-licenses.txt' } },
  publicDir: '../web/compiler/pack',
  preview: { headers },
  server: { headers, fs: { allow: [resolve('..')] } },
  worker: { format: 'es' },
})
