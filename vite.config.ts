import { configDefaults, defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

import { scopeCloudEditorStyles } from "./scripts/scope-cloud-editors.ts";
import { lobeModelIndex } from "./scripts/lobe-model-index.ts";
import { settingsSearchIndex } from "./scripts/settings-search-index.ts";

const tauriDevHost = process.env.TAURI_DEV_HOST;

export default defineConfig(({ mode }) => ({
  plugins: [react(), tailwindcss(), settingsSearchIndex(), lobeModelIndex(), {
    name: "desktop-runtime-marker",
    apply: "build",
    transformIndexHtml: () => [{ tag: "meta", attrs: { name: "toolbox-ui-mode", content: "bundled" }, injectTo: "head" }],
  }],
  clearScreen: false,
  envDir: process.env.TOOLBOX_RELEASE_BUILD === "1" ? false : undefined,
  css: { postcss: { plugins: [scopeCloudEditorStyles()] } },
  build: {
    manifest: mode === "desktop",
    rolldownOptions: {
      // react-syntax-highlighter 16.1.1 声明了 highlight.js 10 中不存在的可选语言。
      external: ["highlight.js/lib/languages/sql_more"],
      output: {
        strictExecutionOrder: true,
        // Let Rolldown keep lazy feature dependencies out of the shell.
        // Grouping all shared components pulled settings and Ant into startup.
      },
    },
  },
  test: {
    exclude: [...configDefaults.exclude, "test/fixtures/agent-memory/*.test.mjs"],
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
}));
