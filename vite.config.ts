import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'
export default defineConfig(({ command }) => {
  const origin = process.env.NETGO_SITE_ORIGIN
  if (command === 'serve' && (!origin || new URL(origin).origin !== origin || !origin.startsWith('https://')))
    throw new Error('Set NETGO_SITE_ORIGIN to the backend Site.Origin (canonical HTTPS origin).')
  return {
    plugins: [vue()],
    root: 'apps/ui',
    build: { outDir: '../../internal/webui/dist', emptyOutDir: true },
    server: {
      host: '127.0.0.1',
      proxy: {
        '/netgo': {
          target: 'http://127.0.0.1:8081',
          configure(proxy) {
            proxy.on('proxyReq', (outgoing, incoming) => {
              // Rewrite only requests originating from this local dev page.
              // Foreign origins retain their value and are rejected by the API.
              if (origin && incoming.headers.origin === 'http://' + incoming.headers.host)
                outgoing.setHeader('Origin', origin)
            })
          },
        },
      },
    },
  }
})
