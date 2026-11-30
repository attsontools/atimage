/// <reference types="vitest" />
import { fileURLToPath, URL } from 'node:url';
import { resolve } from 'node:path';
import { defineConfig } from 'vite';
import vue from '@vitejs/plugin-vue';

export default defineConfig(({ mode }) => ({
  base: './',
  plugins: [vue()],
  resolve: {
    alias: {
      '@runtime-host': fileURLToPath(new URL(
        mode === 'plugin' ? './src/frontend/pluginEntry.ts' : './src/frontend/standaloneEntry.ts',
        import.meta.url
      ))
    }
  },
  server: { strictPort: true, host: '127.0.0.1', port: 1432 },
  build: {
    target: 'es2022',
    rollupOptions: {
      input: {
        main: resolve(import.meta.dirname, 'index.html'),
        capture: resolve(import.meta.dirname, 'capture.html'),
        recording: resolve(import.meta.dirname, 'recording.html'),
        pin: resolve(import.meta.dirname, 'pin.html')
      }
    }
  },
  test: { exclude: ['**/node_modules/**', '**/dist/**', '**/dist-plugin/**'] }
}));
