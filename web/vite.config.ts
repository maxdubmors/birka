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
  // scripts/dev.ts routes /api to the Store of the chosen fixture.
  server: { host: "127.0.0.1" },
});
