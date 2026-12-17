import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

// `npm run dev` serves the UI with hot reload and sends API calls to a
// running shoebill. Point it elsewhere with SHOEBILL=http://shoebill.local:8090
const target = process.env.SHOEBILL || 'http://127.0.0.1:8090';

export default defineConfig({
  plugins: [svelte()],
  build: { outDir: 'dist', emptyOutDir: true, sourcemap: false },
  server: {
    proxy: {
      '/api': { target, ws: true },
      '/clips': { target },
    },
  },
});
