import { configDefaults, defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

import { scopeCloudEditorStyles } from "./scripts/scope-cloud-editors.ts";
import { settingsSearchIndex } from "./scripts/settings-search-index.ts";

const tauriDevHost = process.env.TAURI_DEV_HOST;

export default defineConfig(({ mode }) => ({
  plugins: [react(), tailwindcss(), settingsSearchIndex(), {
    name: "desktop-runtime-marker",
    apply: "build",
    transformIndexHtml: () => [{ tag: "meta", attrs: { name: "toolbox-ui-mode", content: "bundled" }, injectTo: "head" }],
  }],
  clearScreen: false,
  css: { postcss: { plugins: [scopeCloudEditorStyles()] } },
  build: {
    manifest: mode === "desktop",
    rolldownOptions: {
      // react-syntax-highlighter 16.1.1 声明了 highlight.js 10 中不存在的可选语言。
      external: ["highlight.js/lib/languages/sql_more"],
      output: {
        strictExecutionOrder: true,
        codeSplitting: {
          groups: [
            {
              name: "app-core",
              priority: 30,
              test: (id) => {
                const path = id.replaceAll("\\", "/");
                return /\/node_modules\/(?:react|react-dom|react-router|react-router-dom|scheduler|lucide-react|radix-ui|@radix-ui\/[^/]+|@floating-ui\/[^/]+|@dnd-kit\/[^/]+|@tanstack\/react-query|@tanstack\/query-core|zustand|sonner|clsx|class-variance-authority|tailwind-merge)\//.test(path)
                  || /\/src\/(?:app\/|components\/ui\/|lib\/(?:ipc\/bindings|ui-performance|workspace-navigation|workspace-preload)\.|stores\/(?:ui-store|workspace-tabs-store)\.)/.test(path)
                  || path.includes("/src/components/shell/") && !path.endsWith("/FeatureTheme.tsx");
              },
            },
            {
              name: "feature-ui",
              priority: 20,
              test: /node_modules[\\/](?:antd|@rc-component[\\/][^\\/]+|rc-[^\\/]+|@ant-design[\\/](?:cssinjs|cssinjs-utils|colors|fast-color|icons|icons-svg))[\\/]/,
            },
          ],
        },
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
