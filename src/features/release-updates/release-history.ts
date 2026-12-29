import changelog from "../../../CHANGELOG.md?raw";
import type { ReleaseNote } from "../../lib/ipc/bindings";

function versionOf(tag: string) {
  return tag.replace(/^v(?=\d)/, "");
}

// The installer carries its own release notes. Never label another build's
// changelog (including a beta of the same release) as the installed version.
export function installedNote(version: string, source = changelog): ReleaseNote | null {
  const [heading, ...lines] = source.trim().split(/\r?\n/);
  const body = lines.join("\n").trim();
  if (!body || heading !== `# Aier ${versionOf(version)}`) return null;
  return { version: versionOf(version), body, publishedAt: null };
}

export function mergeHistory(installed: ReleaseNote | null, remote: ReleaseNote[]) {
  const releases = new Map<string, ReleaseNote>();
  for (const note of installed ? [installed, ...remote] : remote) {
    const version = versionOf(note.version);
    if (!releases.has(version)) releases.set(version, { ...note, version });
  }
  return [...releases.values()];
}
