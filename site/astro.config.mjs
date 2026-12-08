// @ts-check
import { defineConfig } from 'astro/config';
import tailwindcss from '@tailwindcss/vite';

// Hosted on Vercel at https://beeust.vercel.app (project root: site/).
export default defineConfig({
  site: 'https://beeust.vercel.app',
  trailingSlash: 'ignore',
  // Pages build to name.html (not name/index.html): the browser extension opens
  // /uninstall.html after it is removed, so that exact URL must exist.
  build: { format: 'file' },
  vite: {
    plugins: [tailwindcss()],
  },
});
