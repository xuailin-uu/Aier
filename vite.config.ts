import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

import { scopeCloudEditorStyles } from "./scripts/scope-cloud-editors.ts";

const tauriDevHost = process.env.TAURI_DEV_HOST;

export default defineConfig({
  plugins: [react(), tailwindcss()],
  clearScreen: false,
  css: { postcss: { plugins: [scopeCloudEditorStyles()] } },
  build: {
    rolldownOptions: {
      // react-syntax-highlighter 16.1.1 声明了 highlight.js 10 中不存在的可选语言。
      external: ["highlight.js/lib/languages/sql_more"],
    },
  },
  test: {
    setupFiles: ["./src/test/setup.ts"],
  },
  server: {
    host: tauriDevHost ?? "127.0.0.1",
    port: 1420,
    strictPort: true,
    watch: {
      ignored: ["**/src-tauri/**"],
    },
  },
});
