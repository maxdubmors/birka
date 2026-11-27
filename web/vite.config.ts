import { defineConfig } from "vite";
import vue from "@vitejs/plugin-vue";

export default defineConfig({
  plugins: [vue()],
  build: {
    license: { fileName: "licenses.md" },
    target: "es2022",
    outDir: "../crates/birka/web-dist",
    emptyOutDir: true,
    assetsInlineLimit: 0,
  },
  server: {
    host: "127.0.0.1",
    proxy: {
      "/api": { target: process.env.BIRKA_SERVE_URL, changeOrigin: true },
    },
  },
});
