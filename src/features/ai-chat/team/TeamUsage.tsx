import { ChevronLeft, ChevronRight } from "lucide-react";
import { Collapsible } from "radix-ui";
import { useMemo, useState } from "react";

import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "../../../components/ui";
import { PageControls } from "../../../components/ui/PageControls";
import type { TeamPrice, TeamRate } from "../../../lib/ipc/bindings";
import type { TeamControls } from "./TeamDirectory";
import { pageItems } from "../../ai-settings/chat";
import { formatToolDuration } from "../message-time";
import { memberLabel, Portrait } from "./TeamProfile";
import type { TeamMember, TeamRequestUsage, TeamRoom, TeamTurn } from "./team-api";
import { publicText } from "./team-public-evidence";
import "./team-execution.css";

type UsageScope = "task" | "room";
type Entry = { request: TeamRequestUsage; member: TeamMember | undefined; taskId: string | null; title: string };
const phases: Record<string, string> = {
  routing: "分工", sharedRouting: "联合分工", work: "执行", reply: "发言", summary: "汇总", planning: "规划", execution: "执行",
  compression: "上下文压缩", synthesis: "汇总", discussion: "讨论", chat: "日常回复", subagent: "子代理", memory: "记忆归纳",
};
const states: Record<string, string> = {
  running: "执行中", streaming: "执行中", completed: "已完成", done: "已完成", success: "成功",
  failed: "失败", error: "失败", cancelled: "已取消", interrupted: "已中断",
};
const pending = (status: string) => ["running", "streaming", "pending"].includes(status);

export function deduplicateRequests(requests: readonly TeamRequestUsage[]): TeamRequestUsage[] {
  const latest = new Map<string, TeamRequestUsage>();
  for (const request of requests) {
    if (!request.requestId.trim()) continue;
    const previous = latest.get(request.requestId);
    if (previous && !pending(previous.status) && pending(request.status)) continue;
    latest.set(request.requestId, request);
  }
  return [...latest.values()];
}

export function usageEntries(turns: TeamTurn[], room: TeamRoom, scope: UsageScope) {
  const entries = new Map<TeamRequestUsage, Entry>();
  const expected = new Set<string>();
  const reported = new Set<string>();
  let incomplete = false;
  for (const turn of turns) {
    if (turn.roomId !== room.id || turn.generation !== room.generation ||
        turn.projectId !== room.projectId || (scope === "task" && !turn.taskId)) continue;
    const usage = turn.usage ?? [];
    if (!usage.length && turn.legacy) incomplete = true;
    for (const run of turn.requestIds) expected.add(run);
    for (const job of turn.jobs) for (const run of job.runIds) expected.add(run);
    const members = new Map(turn.roster.map(member => [member.id, member]));
    for (const request of usage) {
      if (request.requestId.trim()) reported.add(request.runId);
      const taskId = request.phase === "sharedRouting" ? null : turn.taskId;
      if (scope === "task" && !taskId) continue;
      if (!request.requestId.trim()) incomplete = true;
      entries.set(request, {
        request, member: members.get(request.memberId), title: taskId ? turn.title : "", taskId,
      });
    }
  }
  for (const run of expected) {
    if (!reported.has(run)) incomplete = true;
  }
  const rows = deduplicateRequests([...entries.keys()]).map(request => entries.get(request)!);
  return { rows, incomplete };
}

function tokenTotal(rows: Entry[], field: "inputTokens" | "outputTokens" | "cacheReadTokens" | "cacheCreationTokens") {
  let sum = 0;
  let missing = 0;
  for (const { request } of rows) {
    const value = request[field];
    if (value == null) missing++;
    else sum += value;
  }
  if (missing === rows.length) return "未知";
  return missing ? `${sum}（部分未知）` : String(sum);
}

// Use the decimal digits from each receipt. Binary addition introduces visible drift even for 3000 × 0.01.
type Amount = { units: bigint; scale: number };
function addAmount(value: number, total: Amount = { units: 0n, scale: 0 }): Amount {
  const [mantissa = "0", exponent = "0"] = String(value).split("e");
  const decimals = (mantissa.split(".")[1]?.length ?? 0) - Number(exponent);
  const scale = Math.max(total.scale, decimals);
  const previous = total.units * 10n ** BigInt(scale - total.scale);
  return { units: previous + BigInt(mantissa.replace(".", "")) * 10n ** BigInt(scale - decimals), scale };
}

function displayAmount({ units, scale }: Amount) {
  if (!scale) return String(units);
  const digits = String(units < 0n ? -units : units).padStart(scale + 1, "0");
  const fraction = digits.slice(-scale).replace(/0+$/, "");
  return (units < 0n ? "-" : "") + digits.slice(0, -scale) + (fraction ? "." + fraction : "");
}

function billed(request: TeamRequestUsage) {
  const currency = request.currency?.trim();
  if (!currency || !request.model.trim() || !request.priceVersion?.trim() || !request.priceBasis?.trim() ||
      request.inputTokens == null || request.outputTokens == null ||
      request.cost == null || !Number.isFinite(request.cost) || request.cost < 0) return null;
  return { currency, value: request.cost };
}

function costs(rows: Entry[]) {
  const totals = new Map<string, Amount>();
  let missing = 0;
  for (const { request } of rows) {
    const amount = billed(request);
    if (!amount) missing++;
    else totals.set(amount.currency, addAmount(amount.value, totals.get(amount.currency)));
  }
  if (!totals.size) return "费用未知";
  const amounts = [...totals].map(([unit, value]) => `${displayAmount(value)} ${publicText(unit)}`).join(" · ");
  return `已知费用小计 ${amounts}` + (missing ? `，另有 ${missing} 笔费用未知` : "");
}

function Summary({ rows, label }: { rows: Entry[]; label: string }) {
  return <section className="team-usage-summary" aria-label={label}>
    <strong>{label} · {rows.length} 次请求</strong>
    <div>输入 {tokenTotal(rows, "inputTokens")} · 输出 {tokenTotal(rows, "outputTokens")} Token</div>
    {rows.some(({ request }) => request.cacheReadTokens != null || request.cacheCreationTokens != null) &&
      <div>其中缓存读取 {tokenTotal(rows, "cacheReadTokens")} · 写入 {tokenTotal(rows, "cacheCreationTokens")} Token</div>}
    <small>{costs(rows)}</small>
  </section>;
}

function memberName({ member, request }: Entry, showNames: boolean) {
  if (!member) return !request.memberId || request.memberId === "system" ? "系统" : "历史成员";
  return showNames ? `${memberLabel(member)} · ${member.name}` : memberLabel(member);
}

function usageMembers(rows: Entry[], showNames: boolean) {
  const latest = new Map(rows.map(row => [row.request.memberId, row]));
  const options = new Map<string, string>();
  const seen = new Map<string, number>();
  const ordinals = new Map<string, string>();
  for (const [id, row] of latest) {
    const label = memberName(row, showNames);
    const count = (seen.get(label) ?? 0) + 1;
    seen.set(label, count);
    const ordinal = count > 1 ? "（" + count + "）" : "";
    ordinals.set(id, ordinal);
    options.set("member:" + id, label + ordinal);
  }
  return { options, ordinals };
}

function Receipt({ row, showNames, label }: { row: Entry; showNames: boolean; label: string }) {
  const { request, member, taskId, title } = row;
  const phase = request.parentCallId && request.phase === "work" ? "子代理" : phases[request.phase] ?? publicText(request.phase);
  const amount = billed(request);
  const state = states[request.status] ?? publicText(request.status);
  return <Collapsible.Root className="team-usage-receipt">
    <Collapsible.Trigger className="team-row">
      {member && <Portrait member={member} size={24} showName={showNames} />}
      <span className="team-grow team-ellipsis">{label} · {phase}</span>
      <small>{state}</small>
      <ChevronRight size={14} aria-hidden="true" />
    </Collapsible.Trigger>
    <small>输入 {request.inputTokens ?? "未知"} · 输出 {request.outputTokens ?? "未知"} Token · {
      amount ? displayAmount(addAmount(amount.value)) + " " + publicText(amount.currency) : "费用未知"
    }</small>
    <Collapsible.Content>
      <div>{taskId ? publicText(title) || "关联任务" : "群内公共"} · {modelName(request)}</div>
      <div>其中缓存读取 {request.cacheReadTokens ?? "未知"} · 写入 {request.cacheCreationTokens ?? "未知"} Token</div>
      <div>计价版本 · {publicText(request.priceVersion?.trim() || "未知")}</div>
      {request.priceBasis?.trim() && <div>计价依据 · {publicText(request.priceBasis)}</div>}
      {request.parentCallId && <div>父调用 ID · {publicText(request.parentCallId)}</div>}
      <div>{new Date(request.createdAt).toLocaleString("zh-CN")} · {request.elapsedMs == null
        ? "耗时未知" : formatToolDuration(request.elapsedMs)}</div>
      <div>请求 ID · {publicText(request.requestId)}</div>
      {request.runId && <div>执行 ID · {publicText(request.runId)}</div>}
    </Collapsible.Content>
  </Collapsible.Root>;
}

type PriceControls = Pick<TeamControls, "act" | "data">;
type PriceFields = Record<keyof TeamPrice, string>;
type Draft = { fields: PriceFields; version: number };
const unitMax = 4_294_967_295; // TeamPrice.unit is a Rust u32.
const priceFields = [
  ["unit", "计价单位（Token）"], ["input", "输入单价"], ["output", "输出单价"],
  ["cacheRead", "缓存读取单价"], ["cacheCreation", "缓存写入单价"],
] as const;

export function priceFieldsOf(price: TeamPrice | null): PriceFields {
  return {
    currency: price?.currency ?? "", unit: price?.unit.toString() ?? "",
    input: price?.input?.toString() ?? "", output: price?.output?.toString() ?? "",
    cacheRead: price?.cacheRead?.toString() ?? "", cacheCreation: price?.cacheCreation?.toString() ?? "",
  };
}

export function priceFromDraft(fields: PriceFields): TeamPrice | null {
  const currency = fields.currency.trim();
  const unit = Number(fields.unit);
  const input = Number(fields.input);
  const output = Number(fields.output);
  const cacheRead = fields.cacheRead.trim() ? Number(fields.cacheRead) : null;
  const cacheCreation = fields.cacheCreation.trim() ? Number(fields.cacheCreation) : null;
  if (!currency || /\p{Cc}/u.test(fields.currency) || !Number.isInteger(unit) || unit < 1 || unit > unitMax ||
      !fields.input.trim() || !fields.output.trim() ||
      [input, output, cacheRead, cacheCreation].some(n => n != null && (!Number.isFinite(n) || n < 0))) return null;
  return { currency, unit, input, output, cacheRead, cacheCreation };
}

function modelName(request: TeamRequestUsage) {
  const parts = [request.provider, request.model, request.apiFormat].filter(part => part?.trim());
  return publicText(parts.join(" · ")) || "模型未知";
}

function PriceSettings({ room, rows, controls }: { room: TeamRoom; rows: Entry[]; controls: PriceControls }) {
  const targets = useMemo(() => {
    const names = new Map<string, string>();
    for (const { request } of rows) {
      if (request.priceKey && !names.has(request.priceKey)) names.set(request.priceKey, modelName(request));
    }
    return names;
  }, [rows]);
  const [target, choose] = useState("");
  const [drafts, setDrafts] = useState(new Map<string, Draft>());
  const [pending, setPending] = useState(false);
  const key = targets.has(target) ? target : targets.keys().next().value;
  if (!key) return null;
  let current: TeamRate | undefined;
  for (const rate of controls.data.rates ?? []) {
    if (rate.roomId === room.id && rate.generation === room.generation && rate.key === key &&
        (!current || rate.version > current.version)) current = rate;
  }
  const version = current?.version ?? 0;
  const draft = drafts.get(key);
  const fields = draft?.fields ?? priceFieldsOf(current?.price ?? null);
  const conflict = !!draft && draft.version !== version;
  const price = priceFromDraft(fields);
  const saved = current?.price;
  const unchanged = !!saved && !!price && saved.currency === price.currency &&
    priceFields.every(([field]) => price[field] === saved[field]);
  const canSave = !pending && !conflict && !!draft && !!price && !unchanged;
  const change = (name: keyof TeamPrice, value: string) => {
    const next = { version: draft?.version ?? version, fields: { ...fields, [name]: value } };
    setDrafts(previous => new Map(previous).set(key, next));
  };
  const discard = () => setDrafts(previous => {
    const next = new Map(previous);
    next.delete(key);
    return next;
  });
  const save = async (price: TeamPrice | null) => {
    if (pending || conflict) return;
    setPending(true);
    try {
      await controls.act({ kind: "setPrice", roomId: room.id, generation: room.generation, key, version, price });
      discard();
    } finally {
      setPending(false);
    }
  };
  return <Collapsible.Root className="team-pricing">
    <Collapsible.Trigger className="team-link">
      <ChevronRight size={14} aria-hidden="true" />计价设置
    </Collapsible.Trigger>
    <Collapsible.Content>
      <form aria-label="群组模型计价" onSubmit={event => {
        event.preventDefault();
        if (canSave) void save(price).catch(() => {});
      }}>
        <Select disabled={pending} value={key} onValueChange={choose}>
          <SelectTrigger aria-label="计价模型" size="sm"><SelectValue /></SelectTrigger>
          <SelectContent>
            {[...targets].map(([id, name]) => <SelectItem key={id} value={id}>{name}</SelectItem>)}
          </SelectContent>
        </Select>
        <small>仅对本群后续请求生效。缓存单价留空时，使用该类缓存的请求费用未知。</small>
        {current && <small>版本 {current.version} · {new Date(current.effectiveAt).toLocaleString("zh-CN")} 生效
          {!current.price && " · 费用未知"}</small>}
        <div className="team-price-fields">
          <label className="field-label">币种
            <input required disabled={pending} value={fields.currency} onChange={e => change("currency", e.target.value)} />
          </label>
          {priceFields.map(([name, label]) => {
            const unit = name === "unit";
            const optional = name === "cacheRead" || name === "cacheCreation";
            return <label key={name} className="field-label">{label}
              <input type="number" min={unit ? 1 : 0} max={unit ? unitMax : undefined} step={unit ? 1 : "any"}
                inputMode={unit ? "numeric" : "decimal"} required={!optional} placeholder={optional ? "可选" : undefined}
                disabled={pending} value={fields[name]} onChange={e => change(name, e.target.value)} />
            </label>;
          })}
        </div>
        {conflict && <small role="alert">计价已在其他窗口更改。请重新载入后再编辑。</small>}
        <div className="team-row">
          {draft && <button className="team-link" type="button" disabled={pending}
            onClick={discard}>{conflict ? "重新载入" : "取消修改"}</button>}
          <span className="team-grow" />
          {current?.price && <button type="button" className="button button--secondary" disabled={pending || conflict}
            onClick={() => void save(null).catch(() => {})}>恢复未知</button>}
          <button className="button button--primary" type="submit" disabled={!canSave}>保存计价</button>
        </div>
      </form>
    </Collapsible.Content>
  </Collapsible.Root>;
}

export function TeamUsage({ turns, room, onBack, scope = "room", priceControls }: {
  turns: TeamTurn[]; room: TeamRoom; scope?: UsageScope; onBack?: () => void; priceControls?: PriceControls;
}) {
  const authorized = !priceControls || priceControls.data.rooms.some(r =>
    r.id === room.id && r.generation === room.generation && r.projectId === room.projectId);
  const { rows, incomplete } = useMemo(() => usageEntries(authorized ? turns : [], room, scope),
    [turns, room, scope, authorized]);
  const [selected, select] = useState("all");
  const [page, setPage] = useState(1);
  const { options, ordinals } = useMemo(() => usageMembers(rows, room.showNames), [rows, room.showNames]);
  const current = options.has(selected) ? selected : "all";
  const filtered = current === "all" ? rows : rows.filter(row => "member:" + row.request.memberId === current);
  const shared = filtered.filter(row => !row.taskId);
  const { items, currentPage, pageCount } = pageItems(filtered, page);
  const title = scope === "task" ? "任务用量" : "群组用量";
  return <section className="team-usage team-scroll" aria-label={title}>
    <header className="team-row">
      {onBack && <button type="button" className="icon-button" aria-label="返回" title="返回" onClick={onBack}>
        <ChevronLeft size={16} />
      </button>}
      <strong className="team-grow">{title}</strong>
      <Select value={current} onValueChange={value => { select(value); setPage(1); }} disabled={!rows.length}>
        <SelectTrigger aria-label="按成员筛选用量" size="sm"><SelectValue /></SelectTrigger>
        <SelectContent>
          <SelectItem value="all">全部成员</SelectItem>
          {[...options].map(([id, label]) => <SelectItem key={id} value={id}>{label}</SelectItem>)}
        </SelectContent>
      </Select>
    </header>
    {!rows.length ? <p className="team-empty">暂无实际请求明细，Token 和费用未知</p> : <>
      <Summary rows={filtered} label={options.get(current) ?? (scope === "task" ? "任务合计" : "群组合计")} />
      {scope === "room" && !!shared.length && <Summary rows={shared} label="其中群内公共" />}
      {incomplete && <small>部分历史执行缺少请求明细，用量和费用未计入。</small>}
      {scope === "room" && priceControls && <PriceSettings key={JSON.stringify([room.id, room.generation, room.projectId])}
        room={room} rows={rows} controls={priceControls} />}
      <div className="team-row">
        <strong className="team-grow">逐笔请求</strong>
        {pageCount > 1 && <PageControls
          previous={{ disabled: currentPage <= 1, onClick: () => setPage(currentPage - 1) }}
          next={{ disabled: currentPage >= pageCount, onClick: () => setPage(currentPage + 1) }}>
          {currentPage} / {pageCount}
        </PageControls>}
      </div>
      {items.map(row => <Receipt key={row.request.requestId} row={row} showNames={room.showNames}
        label={memberName(row, room.showNames) +
          (ordinals.get(row.request.memberId) ?? "")} />)}
    </>}
  </section>;
}
