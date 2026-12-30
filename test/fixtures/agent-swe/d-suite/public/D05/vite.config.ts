import { defineConfig } from "vite";
import { fileURLToPath } from "node:url";

export default defineConfig({
  build: { modulePreload: false },
  resolve: { alias: { "lucide-react": fileURLToPath(new URL("./src/missing.ts", import.meta.url)) } },
});
