// Verify lazy adapters even before a production route imports them.
import { build } from "vite";
import { readdir, stat, rm } from "node:fs/promises";
import { createBuildTempDir } from "./build-storage.mjs";
import { join } from "node:path";

const outDir = await createBuildTempDir("cloud-editor-build-");
try {
  await build({
    build: {
      outDir,
      emptyOutDir: false,
      rolldownOptions: {
        input: "src/features/cloud-documents/editors.ts",
        preserveEntrySignatures: "strict",
      },
    },
  });
  const files = await readdir(join(outDir, "assets"));
  let bytes = 0;
  for (const file of files) bytes += (await stat(join(outDir, "assets", file))).size;
  console.log("CLOUD_EDITOR_BUNDLE", JSON.stringify({ files: files.length, bytes }));
} finally {
  await rm(outDir, { recursive: true, force: true });
}
