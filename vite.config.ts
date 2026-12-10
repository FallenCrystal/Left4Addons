import os from 'node:os'
import { defineConfig } from 'vitest/config'
import react from '@vitejs/plugin-react'

const physicalCores = Math.max(1, Math.floor(os.cpus().length / 2))
const lowMemoryHost = os.totalmem() <= 4.5 * 1024 * 1024 * 1024
const defaultMaxWorkers = lowMemoryHost ? Math.min(2, physicalCores) : Math.min(4, physicalCores)

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: {
    port: 5173,
    strictPort: true,
    host: '127.0.0.1',
    hmr: {
      protocol: 'ws',
      host: '127.0.0.1',
    },
    watch: {
      ignored: ['**/src-tauri/**', '**/crates/**', '**/target/**', '**/l4a/**'],
    },
  },
  test: {
    environment: 'jsdom',
    setupFiles: ['./src/test/setup.ts'],
    testTimeout: 15_000,
    maxWorkers: defaultMaxWorkers,
  },
})
