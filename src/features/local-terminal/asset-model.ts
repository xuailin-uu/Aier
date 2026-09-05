import type { TerminalAsset, TerminalAssetInput } from "../../lib/ipc/bindings";

export type AssetKind = TerminalAssetInput["target"]["kind"];
export const assetKindLabels: Record<AssetKind, string> = { directory: "目录", localTerminal: "本地终端", ssh: "SSH" };
export const MAX_ASSETS = 2048;

export function assetAncestors(assets: TerminalAsset[], id: string): string[] {
  return ancestorsById(new Map(assets.map((asset) => [asset.id, asset])), id);
}

function ancestorsById(byId: Map<string, TerminalAsset>, id: string): string[] {
  const parents: string[] = [];
  const seen = new Set([id]);
  let parent = byId.get(id)?.input.parentId;
  while (parent && !seen.has(parent) && parents.length < 16) {
    seen.add(parent); parents.push(parent); parent = byId.get(parent)?.input.parentId;
  }
  return parents.reverse();
}

export function assetDescendants(assets: TerminalAsset[], id: string): Set<string> {
  const ids = new Set([id]);
  for (let depth = 0; depth < 16; depth += 1) {
    const before = ids.size;
    for (const asset of assets) if (asset.input.parentId && ids.has(asset.input.parentId)) ids.add(asset.id);
    if (before === ids.size) break;
  }
  return ids;
}

export function canMoveAsset(assets: TerminalAsset[], id: string, parentId: string | null): boolean {
  const asset = assets.find((entry) => entry.id === id);
  if (!asset || asset.input.parentId === parentId) return false;
  if (parentId === null) return true;
  const parent = assets.find((entry) => entry.id === parentId);
  return parent?.input.target.kind === "directory" && !assetDescendants(assets, id).has(parentId);
}

export function matchesAsset(asset: TerminalAsset, search: string): boolean {
  const target = asset.input.target;
  const text = [asset.input.name, asset.input.notes, target.kind === "ssh" ? `${target.host} ${target.username}` : "", assetKindLabels[target.kind]].join(" ");
  return text.toLocaleLowerCase().includes(search.trim().toLocaleLowerCase());
}

export function maskAssetValue(value: string): string {
  const characters = Array.from(value);
  if (characters.length <= 2) return value;
  return `${characters[0]}${"*".repeat(characters.length - 2)}${characters.at(-1)}`;
}

export function filteredTreeAssets(assets: TerminalAsset[], search: string): TerminalAsset[] {
  if (!search.trim()) return assets;
  const visible = new Set<string>();
  const byId = new Map(assets.map((asset) => [asset.id, asset]));
  for (const asset of assets) if (matchesAsset(asset, search)) {
    visible.add(asset.id);
    for (const id of ancestorsById(byId, asset.id)) visible.add(id);
  }
  return assets.filter((asset) => visible.has(asset.id));
}

export function compareAssets(left: TerminalAsset, right: TerminalAsset): number {
  const directoryOrder = Number(right.input.target.kind === "directory") - Number(left.input.target.kind === "directory");
  return directoryOrder || left.input.name.localeCompare(right.input.name, "zh-CN", { numeric: true });
}
