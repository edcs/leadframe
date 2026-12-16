// SPDX-License-Identifier: GPL-3.0-or-later
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { defineConfig } from 'vite';

export default defineConfig({
  plugins: [svelte()],
  build: { target: 'es2022', outDir: 'dist', emptyOutDir: true },
  server: {
    // `pnpm -C web dev` talks to a `leadframe serve` on the default address. The server only
    // answers requests addressed to itself, so the proxy rewrites `Host`, and drops the dev
    // page's `Origin` from the WebSocket upgrade, which the server would refuse as foreign.
    proxy: {
      '/ws': {
        target: 'ws://127.0.0.1:4310',
        ws: true,
        changeOrigin: true,
        configure: (proxy) => {
          proxy.on('proxyReqWs', (request) => request.removeHeader('origin'));
        },
      },
      '/boards.json': { target: 'http://127.0.0.1:4310', changeOrigin: true },
    },
  },
  test: { environment: 'node', include: ['src/**/*.test.ts'] },
});
