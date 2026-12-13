import { resolve } from 'node:path'
import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'

const host = process.env.TAURI_DEV_HOST

export default defineConfig({
  plugins: [react()],
  resolve: {
    alias: {
      '@': resolve(__dirname, 'src/renderer/src'),
      '@shared': resolve(__dirname, 'src/shared')
    }
  },
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    host: host || false,
    hmr: host ? { protocol: 'ws', host, port: 1421 } : undefined,
    watch: { ignored: ['**/src-tauri/**'] }
  },
  build: {
    chunkSizeWarningLimit: 10000,
    minify: true,
    rollupOptions: {
      output: {
        entryFileNames: 'assets/[name].js',
        chunkFileNames: 'assets/[name].js',
        assetFileNames: 'assets/[name].[ext]',
        manualChunks(id) {
          if (id.includes('node_modules/react') || id.includes('node_modules/react-dom') || id.includes('zustand'))
            return 'vendor-react'
          if (id.includes('@codemirror') || id.includes('@lezer')) return 'vendor-editor'
          if (
            id.includes('markdown-it') ||
            id.includes('dompurify') ||
            id.includes('morphdom') ||
            id.includes('js-yaml')
          )
            return 'vendor-markdown'
          if (id.includes('lucide-react')) return 'vendor-icons'
        }
      }
    }
  }
})