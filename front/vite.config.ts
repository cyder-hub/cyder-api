import path from 'path'
import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'
import tailwindcss from '@tailwindcss/vite'
import { externalVaulStyles } from './build/vaulStyles.ts'

// https://vite.dev/config/
export default defineConfig({
  base: '/app/',
  plugins: [externalVaulStyles(), vue(), tailwindcss()],
  server: {
    port: 29528, // Matches front/vite.config.ts port
    allowedHosts: true,
    proxy: {
      '/api': {
        target: 'http://localhost:29527',
      },
      '/ai': {
        target: 'http://localhost:29527',
      },
    },
  },
  resolve: {
    alias: {
      '@': path.resolve(import.meta.dirname, './src'),
    },
  },
})
