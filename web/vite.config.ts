// SPDX-License-Identifier: GPL-3.0-or-later
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { defineConfig } from 'vite';

export default defineConfig({
  plugins: [svelte()],
  build: { target: 'es2022', outDir: 'dist', emptyOutDir: true },
  server: {
    // `pnpm -C web dev` talks to a `leadframe serve` on the default address.
    proxy: {
      '/ws': { target: 'ws://127.0.0.1:4310', ws: true },
      '/boards.json': 'http://127.0.0.1:4310',
    },
  },
  test: { environment: 'node', include: ['src/**/*.test.ts'] },
});
