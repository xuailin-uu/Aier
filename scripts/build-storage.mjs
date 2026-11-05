import { mkdir, mkdtemp } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

// Windows validation must not fall back to the system drive. WSL owns its own tmpdir.
export const windowsBuildRoot = 'D:\\DeveloperToolbox';

export async function createBuildTempDir(prefix) {
  const root = process.platform === 'win32' ? join(windowsBuildRoot, 'temp') : tmpdir();
  await mkdir(root, { recursive: true });
  if (process.platform === 'win32') {
    // Browser probes and other child processes must inherit the same scratch root.
    process.env.TEMP = root;
    process.env.TMP = root;
  }
  return mkdtemp(join(root, prefix));
}
