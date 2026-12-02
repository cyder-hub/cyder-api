import path from 'path'
import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'
import tailwindcss from '@tailwindcss/vite'
import { externalVaulStyles } from './build/vaulStyles.ts'

const backendPort = Number(process.env.CYDER_DEV_BACKEND_PORT || 8000)
if (!Number.isInteger(backendPort) || backendPort < 1 || backendPort > 65535) {
  throw new Error('CYDER_DEV_BACKEND_PORT must be a port number from 1 to 65535')
}
const backend = `http://127.0.0.1:${backendPort}`

// https://vite.dev/config/
export default defineConfig({
  base: '/app/',
  plugins: [externalVaulStyles(), vue(), tailwindcss()],
  build: {
    rolldownOptions: {
      output: {
        strictExecutionOrder: true,
        codeSplitting: {
          groups: [{
            name: 'charts',
            test: /node_modules\/(?:echarts|zrender)\//,
            minSize: 100_000,
            maxSize: 1_000_000,
          }],
        },
      },
    },
  },
  server: {
    strictPort: true,
    allowedHosts: true,
    proxy: {
      '/api': { target: backend },
      '/ai': { target: backend },
    },
  },
  resolve: {
    alias: {
      '@': path.resolve(import.meta.dirname, './src'),
    },
  },
})
