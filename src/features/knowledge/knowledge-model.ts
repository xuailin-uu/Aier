import type { KnowledgeBase, SaveKnowledgeBaseRequest } from "../../lib/ipc/bindings";

export const knowledgePageSize = 24;

export function knowledgeCoverSource(value: string | null | undefined): string | null {
  if (!value) return null;
  if (/^data:image\/(png|jpeg|webp);base64,/u.test(value)) return value;
  try {
    const url = new URL(value.trim());
    return url.protocol === "https:" && url.hostname && !url.username && !url.password && value.length <= 2048
      ? url.href : null;
  } catch { return null; }
}

export function filterKnowledgeBases(bases: readonly KnowledgeBase[], query: string, favoritesOnly: boolean) {
  const terms = query.trim().toLocaleLowerCase().split(/\s+/).filter(Boolean);
  return bases.filter((base) => {
    const text = `${base.name}\n${base.description}`.toLocaleLowerCase();
    return (!favoritesOnly || base.favorite) && terms.every((term) => text.includes(term));
  });
}

export function validateKnowledgeDraft(draft: SaveKnowledgeBaseRequest): string | null {
  const name = draft.name.trim();
  if (!name || [...name].length > 120 || /[\u0000-\u001f\u007f-\u009f]/u.test(name)) return "知识库名称需为 1–120 个字符，且不能包含控制字符";
  if ([...draft.description.trim()].length > 2000 || draft.description.includes("\0")) return "知识库描述不能超过 2000 个字符或包含空字符";
  if (draft.cover && !draft.cover.startsWith("data:image/")) {
    if (!knowledgeCoverSource(draft.cover)) return "请输入有效的 HTTPS 图片链接";
  }
  return null;
}

export async function readKnowledgeCoverFile(file: File): Promise<string> {
  if (!["image/png", "image/jpeg", "image/webp"].includes(file.type)) {
    throw new Error("请选择 PNG/JPEG/WebP 图片");
  }
  const bytes = new Uint8Array(await file.arrayBuffer());
  // Encode in bounded slices without spreading the whole image onto the JS stack.
  let binary = "";
  const parts: string[] = [];
  for (let offset = 0; offset < bytes.length; offset += 8192) {
    parts.push(String.fromCharCode(...bytes.subarray(offset, offset + 8192)));
  }
  binary = parts.join("");
  return `data:${file.type};base64,${btoa(binary)}`;
}
