import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';
import { fileURLToPath } from 'node:url';
import { dirname, resolve } from 'node:path';

const here = dirname(fileURLToPath(import.meta.url));

// 产物落在 `ui/dist`，由 `crates/bintier-desktop/tauri.conf.json` 的
// `frontendDist: "../../ui/dist"` 引用。不复制、不改名：`npm run build`
// 之后 `cargo build` 拿到的就是最新界面。
export default defineConfig({
  plugins: [react()],
  base: './',
  build: {
    outDir: resolve(here, 'dist'),
    emptyOutDir: true,
    target: 'chrome105',
    sourcemap: false,
    rollupOptions: {
      output: {
        manualChunks: {
          react: ['react', 'react-dom'],
          flow: ['@xyflow/react'],
          chart: ['uplot'],
        },
      },
    },
  },
  server: {
    port: 5173,
    strictPort: true,
  },
});
