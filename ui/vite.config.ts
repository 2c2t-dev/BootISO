import react from '@vitejs/plugin-react';
import { defineConfig } from 'vite';

export default defineConfig({
    plugins: [react()],
    clearScreen: false,
    // In a plain browser, the catalogue comes from the site itself.
    server: { port: 1420, strictPort: true, proxy: { '/api': { target: process.env.BOOTISO_SITE ?? 'https://getiso.2c2t.dev', changeOrigin: true } } },
    // The oldest web views the application runs in (Windows 10, macOS 11, Ubuntu 22.04)
    build: { target: ['chrome105', 'safari15'] },
});
