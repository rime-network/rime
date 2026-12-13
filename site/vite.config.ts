import { fileURLToPath } from 'node:url'
import react from '@vitejs/plugin-react'
import { defineConfig, type Plugin } from 'vite'

// With relative assets, a direct visit to /a/b would otherwise request /a/assets/*.
// Hash deployments keep the document's own directory as the base.
function browserHistoryBase(): Plugin {
  let hash = false
  return {
    name: 'browser-history-base',
    configResolved(config) {
      hash = config.env.VITE_ROUTER === 'hash'
    },
    transformIndexHtml() {
      if (!hash) return [{ tag: 'base', attrs: { href: '/' }, injectTo: 'head-prepend' }]
    },
  }
}

export default defineConfig({
  base: './',
  plugins: [react(), browserHistoryBase()],
  server: {
    fs: {
      allow: [
        fileURLToPath(new URL('./', import.meta.url)),
        fileURLToPath(new URL('../docs/whitepaper.md', import.meta.url)),
      ],
    },
  },
})
