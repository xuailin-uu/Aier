import { type BaseMessage, ToolMessage } from "@langchain/core/messages";
import { z } from "zod";

const envelope = z.object({
  passages: z.array(z.object({
    ref: z.string().regex(/^\[K[1-9]\d*\]$/u),
    text: z.string().optional(),
    file: z.string().optional(),
    location: z.string().optional(),
  })),
});

function material(text: string) {
  // Host text escapes angle brackets inside source strings. Ignore free text
  // outside the final complete envelope, including the query and instructions.
  const start = text.lastIndexOf("<knowledge>");
  const end = text.indexOf("</knowledge>", start);
  if (start < 0 || end < 0) return [];
  try {
    const data = envelope.safeParse(JSON.parse(text.slice(start + "<knowledge>".length, end)));
    if (data.success) return data.data.passages;
  } catch {
    // An unreadable result cannot add a usable identifier.
  }
  return [];
}

function claimsWithOneSource(answer: string) {
  const result: { ref: string; text: string }[] = [];
  let fence: string | undefined;
  for (const line of answer.split(/\r?\n/u)) {
    const delim = /^ {0,3}(`{3,}|~{3,})/u.exec(line)?.[1];
    if (fence) {
      if (delim?.startsWith(fence) && line.trim() === delim) fence = undefined;
      continue;
    }
    if (delim) { fence = delim; continue; }
    // Include only an explicit leading source on this sentence. Lists,
    // bundled references and trailing source lists can span several claims.
    if (/^(?: {4}|\t|\s*>)/u.test(line) || line.includes("`")) continue;
    for (const sentence of line.split(/(?<=[。！？；!?;])/u)) {
      const citation = /^\s*(?:(?:[-+*]|\d+[.)、])\s+)?(\[K[1-9]\d*\])(?![(:\[])(.*)$/u.exec(sentence);
      if (!citation || !citation[2].trim() || citation[2].includes("[K")) continue;
      result.push({ ref: citation[1], text: citation[2].trim() });
    }
  }
  return result;
}

function quantities(value: string) {
  // Match the whole numeral and its written unit. In particular 30 days
  // cannot be found by a substring search in 130 days or a version number.
  const pattern = /(?<![\d.a-z])[-+]?\d+(?:\.\d+)?\s*(?:%|°C|毫秒|秒钟?|分钟|小时|天|周|个月|年|米|千克|克|元|个|条|份|次|颗|页|组|台|枚|位|格)/giu;
  return new Set((value.normalize("NFKC").match(pattern) ?? []).map(v => v.replace(/\s+/gu, "")));
}

function sentences(value: string) {
  return new Set(value.normalize("NFKC").split(/[\n。！？；!?;]/u)
    .map(s => s.trim().replace(/^[-*+]\s+/u, "").replace(/\s+/gu, "")).filter(Boolean));
}

function sourceReview(passages: z.infer<typeof envelope>["passages"], answer: string) {
  if (passages.length < 2) return;
  const claims = claimsWithOneSource(answer);
  if (!claims.length) return;
  const entries = passages.flatMap(({ ref, text, file, location }) => text?.trim()
    ? [{ ref, numbers: quantities(text), sentences: sentences(text), versions: releases([file, location, text].join("\n")) }]
    : []);
  const warnings = new Set<string>();
  for (const { ref, text } of claims) {
    const attributed = entries.filter(p => p.ref === ref);
    if (!attributed.length) continue;
    const versions = releases(text);
    const [version] = versions;
    if (version && versions.size === 1 && !attributed.some(p => p.versions.has(version))) {
      const sources = new Set(entries.filter(p => p.versions.has(version)).map(p => p.ref));
      if (sources.size === 1) warnings.add(ref + " 后的版本仅在 " + [...sources][0] + " 中找到");
    }
    const numbers = [...quantities(text)];
    const [sentence] = sentences(text);
    if (!sentence) continue;
    // A calculation, a shared value or an incomplete extraction cannot
    // prove a different source. Only ask the model to recheck a concrete
    // conflict. Do not change the draft or attach a guessed citation.
    const present = numbers.length
      ? attributed.some(p => numbers.some(v => p.numbers.has(v)))
      : attributed.some(p => p.sentences.has(sentence));
    if (present) continue;
    const others = new Set(entries.filter(p => p.ref !== ref && (numbers.length
      ? numbers.every(v => p.numbers.has(v)) : p.sentences.has(sentence))).map(p => p.ref));
    if (others.size !== 1) continue;
    warnings.add(ref + " 后的" + (numbers.length ? "数量与单位" : "句子") + "仅在 " + [...others][0] + " 中找到");
  }
  if (warnings.size) return "复核每条结论的引用编号。" + [...warnings].join("；")
    + "。这只是核对线索。重新核对条件、版本和完整原文，不能仅凭数字相同换号。每条事实以实际支持它的 ref 开头，只答所问，删除无关信息。原文无法确认时明确说明。只输出核实后的最终答案。";
}

function releases(value: string) {
  return new Set(value.toLowerCase().match(/(?<![a-z0-9])v\d+(?:\.\d+)*(?![a-z0-9])/gu) ?? []);
}

/** The original turn and successful, host-issued searches are the only sources
 * of candidate identifiers. An answer can never mint its own reference. */
export function citationReviewPrompt(
  initial: { citations: readonly number[]; question: string },
  userMessage: string,
  subsequent: readonly BaseMessage[],
  answer: string,
): string | undefined {
  if (!answer.trim()) return;
  const refs = new Set(initial.citations.map(id => "[K" + id + "]"));
  const requested = releases(initial.question);
  const passages = material(userMessage).filter(p => refs.has(p.ref));
  for (const item of subsequent) {
    if (!ToolMessage.isInstance(item) || item.name !== "knowledge_search" || item.status === "error") continue;
    for (const passage of material(item.text)) {
      refs.add(passage.ref);
      passages.push(passage);
    }
  }
  const markers = answer.match(/[\[【]\s*(?:ref\s*[:：]\s*)?K\s*\d+\s*[\]】](?!\(|:|\[(?!K\d+\]))/giu) ?? [];
  if (requested.size && passages.length) {
    const present = releases(passages.map(p => [p.text, p.file, p.location].join("\n")).join("\n"));
    const missing = [...requested].filter(v => !present.has(v));
    // An exact release mismatch is a reason for a second model check, never
    // an automatic substitute answer. A differently named release may be valid.
    if (missing.length) return "复核上一稿所依据的版本。当前原文没有出现用户指定的版本标记 " + missing.join("、")
      + "。如果没有明确对应该版本的证据，只用一句话说明所选知识库无法核实该版本的内容。不要复述其他版本的数字，不能给缺失的证据编号。有明确对应关系的事实必须使用原文的 ref。";
  }
  if ((markers.length || !refs.size) && markers.every(ref => refs.has(ref))) {
    return markers.length ? sourceReview(passages, answer) : undefined;
  }
  return "核对上一稿。只输出核实后的最终答案。若有依据，每条事实先写其来源的 ref 编号再写结论，允许的编号为 "
    + [...refs].join("、")
    + "。按原问题逐项核对，保留编号原样。只引用确实支持该项的资料。若同名对象不明确，只问用户具体指哪个。没有依据就明确说明资料不足，禁止猜测或附上无关编号。";
}
