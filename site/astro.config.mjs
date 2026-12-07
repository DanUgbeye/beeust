// @ts-check
import { defineConfig } from 'astro/config';
import tailwindcss from '@tailwindcss/vite';

// SITE_URL and BASE_PATH are set by the GitHub Pages workflow
// (for example https://danugbeye.github.io and /beeust). Locally both default to the root.
export default defineConfig({
  site: process.env.SITE_URL || 'http://localhost:4321',
  base: process.env.BASE_PATH || '/',
  trailingSlash: 'ignore',
  // Pages build to name.html (not name/index.html): the browser extension opens
  // /uninstall.html after it is removed, so that exact URL must exist.
  build: { format: 'file' },
  vite: {
    plugins: [tailwindcss()],
  },
});
