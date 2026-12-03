import { sveltekit } from '@sveltejs/kit/vite';
import { defineConfig } from 'vite';

export default defineConfig({
  plugins: [sveltekit()],
  server: { proxy: Object.fromEntries(['/api', '/auth', '/badge', '/og'].map((p) => [p, process.env.API_URL ?? 'http://localhost:8080'])) }
});
