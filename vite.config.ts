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
        // Collapse only the real static startup graph. Shared UI barrels would
        // preload settings and Ant before any workspace route is selected.
        codeSplitting: {
          groups: [
            { name: "bindings", test: /[\\/]src[\\/]lib[\\/]ipc[\\/]bindings\.ts$/, priority: 2 },
            { name: "desktop-shell", tags: ["$initial"], priority: 1 },
            // This provider is already requested alongside each themed route.
            { name: "feature-theme", test: /[\\/]components[\\/]shell[\\/]FeatureTheme\.tsx$/ },
          ],
        },
      },
    },
  },
  test: {
    exclude: [...configDefaults.exclude, "test/fixtures/agent-memory/*.test.mjs",
      "scripts/desktop-residency/*.test.mjs", "agent-runtime/test/*.test.mjs"],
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
