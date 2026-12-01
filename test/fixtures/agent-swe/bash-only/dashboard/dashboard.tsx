import { Activity, CircleCheck, CircleMinus, RefreshCw, Search, Terminal } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { createRoot } from "react-dom/client";
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from "../../../../../src/components/ui/Select";
import { Table, TableBody, TableCell, TableHead, TableHeader, TableRow } from "../../../../../src/components/ui/Table";
import "../../../../../src/styles/tokens.css";
import "./dashboard.css";

type Usage = { input: number; output: number; requests: number; metered: number; bashCalls: number };
type Case = {
  id: string;
  repo: string | null;
  status: "running" | "paused" | "pending" | "finished" | "blocked" | "interrupted";
  patch?: boolean | null;
  session?: boolean | null;
  codex: boolean | null;
  claude: boolean | null;
  error?: string | null;
  usage?: Usage | null;
};
type Snapshot = { model: string; total: number; observedAt: string; state: string; active: Case | null; cases: Case[] };
type Theme = "system" | "light" | "dark";

const number = new Intl.NumberFormat("zh-CN");
const percent = new Intl.NumberFormat("zh-CN", { style: "percent", maximumFractionDigits: 1 });
const dollars = new Intl.NumberFormat("en-US", { style: "currency", currency: "USD", minimumFractionDigits: 2, maximumFractionDigits: 4 });
const clock = new Intl.DateTimeFormat("zh-CN", { timeZone: "Asia/Shanghai", hour: "2-digit", minute: "2-digit", second: "2-digit", hour12: false });
const pageSize = 12;
const labels = { running: "运行中", paused: "待恢复", pending: "待运行", finished: "已结束", blocked: "环境阻塞", interrupted: "运行中断" };
const states: Record<string, string> = { running: "测评运行中", complete: "整卷已结束", offline: "测评服务离线", stopped: "测评已停止",
  disk_blocked: "磁盘空间不足", provider_blocked: "模型服务阻塞", worker_failed: "测评进程异常", unverified: "运行状态待确认" };
const errors: Record<string, string> = { "ai.agent_step_limit": "触发单题预算", "ai.context_length_exceeded": "上下文超限",
  "ai.agent_timeout": "单题超时", "ai.provider_unavailable": "模型服务不可用", "ai.network_failed": "网络异常" };

function stored(key: string) {
  try { return localStorage.getItem(key) ?? ""; } catch { return ""; }
}

function remember(key: string, value: string) {
  try { localStorage.setItem(key, value); } catch { /* The current view still works. */ }
}

function useSnapshot() {
  const [data, setData] = useState<Snapshot>();
  const [failed, setFailed] = useState(false);
  const [busy, setBusy] = useState(false);
  const trigger = useRef<() => void>(() => {});
  useEffect(() => {
    let timer: number | undefined;
    let request: AbortController | undefined;
    let closed = false;
    let backoff = 5_000;
    async function refresh() {
      if (closed || request || document.hidden) return;
      clearTimeout(timer);
      request = new AbortController();
      setBusy(true);
      try {
        const reply = await fetch("/api/snapshot", { signal: AbortSignal.any([request.signal, AbortSignal.timeout(7500)]), cache: "no-store" });
        if (!reply.ok) throw Error("snapshot unavailable");
        const snapshot: Snapshot = await reply.json();
        if (!closed) {
          setData(snapshot);
          setFailed(false);
          backoff = snapshot.state === "running" ? 5_000 : 15_000;
        }
      } catch {
        if (!closed) { setFailed(true); backoff = Math.min(backoff * 2, 30_000); }
      } finally {
        request = undefined;
        if (!closed) {
          setBusy(false);
          if (!document.hidden) timer = window.setTimeout(refresh, backoff);
        }
      }
    }
    function onVisibility() { if (document.hidden) clearTimeout(timer); else void refresh(); }
    trigger.current = () => { void refresh(); };
    void refresh();
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      closed = true;
      request?.abort();
      clearTimeout(timer);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, []);
  return { data, failed, busy, refresh: () => trigger.current() };
}

function Dropdown({ label, value, items, onChange }: { label: string; value: string; items: [string, string][]; onChange: (value: string) => void }) {
  return <Select value={value} onValueChange={onChange}>
    <SelectTrigger className="benchmark-control benchmark-select" aria-label={label}><SelectValue /></SelectTrigger>
    <SelectContent className="benchmark-select-menu" align="end">
      {items.map(([key, text]) => <SelectItem className="benchmark-select-option" key={key} value={key}>{text}</SelectItem>)}
    </SelectContent>
  </Select>;
}

function Verdict({ value }: { value?: boolean | null }) {
  if (value == null) return <span className="muted">—</span>;
  return <span className={`verdict ${value ? "positive" : "muted"}`}>
    {value ? <CircleCheck aria-hidden="true" /> : <CircleMinus aria-hidden="true" />}{value ? "通过" : "未通过"}
  </span>;
}

function price(value: string) {
  const amount = Number(value);
  return value.trim() && Number.isFinite(amount) && amount >= 0 && amount <= 1_000_000 ? amount : null;
}

function Dashboard() {
  const { data, failed, busy, refresh } = useSnapshot();
  const [theme, setTheme] = useState<Theme>(() => {
    const saved = stored("swebench.theme");
    return saved === "light" || saved === "dark" ? saved : "system";
  });
  const [inputRate, setInputRate] = useState(() => stored("swebench.inputRate"));
  const [outputRate, setOutputRate] = useState(() => stored("swebench.outputRate"));
  const [query, setQuery] = useState("");
  const [filter, setFilter] = useState("all");
  const [page, setPage] = useState(0);

  useEffect(() => {
    const media = matchMedia("(prefers-color-scheme: dark)");
    const apply = () => { document.documentElement.dataset.theme = theme === "system" ? (media.matches ? "dark" : "light") : theme; };
    apply();
    remember("swebench.theme", theme);
    media.addEventListener("change", apply);
    return () => media.removeEventListener("change", apply);
  }, [theme]);

  const cases = data?.cases ?? [];
  const complete = cases.filter(item => item.status === "finished" || item.status === "blocked" || item.status === "interrupted");
  const graded = complete.filter(item => typeof item.patch === "boolean");
  const passed = graded.filter(item => item.patch).length;
  const sessions = complete.filter(item => item.session).length;
  const blocked = complete.filter(item => item.status === "blocked" || item.status === "interrupted").length;
  const usage = cases.reduce<Usage>((total, item) => ({
    input: total.input + (item.usage?.input ?? 0), output: total.output + (item.usage?.output ?? 0),
    metered: total.metered + (item.usage?.metered ?? 0), requests: total.requests + (item.usage?.requests ?? 0),
    bashCalls: total.bashCalls + (item.usage?.bashCalls ?? 0),
  }), { input: 0, output: 0, metered: 0, requests: 0, bashCalls: 0 });
  const missingJournal = cases.some(item => item.usage === null);
  const rates = [price(inputRate), price(outputRate)] as const;
  function estimate(seen?: Usage | null) {
    return seen?.metered && rates[0] !== null && rates[1] !== null
      ? dollars.format((seen.input * rates[0] + seen.output * rates[1]) / 1_000_000) : "—";
  }

  const filterMatch = (item: Case) => filter === "all" || filter === item.status ||
    (filter === "passed" && item.patch === true) || (filter === "failed" && item.patch === false);
  const search = query.trim().toLowerCase();
  const order = { running: 0, paused: 0, finished: 1, blocked: 1, interrupted: 1, pending: 2 };
  const results = cases.filter(item => filterMatch(item) && `${item.id} ${item.repo ?? ""}`.toLowerCase().includes(search))
    .sort((left, right) => order[left.status] - order[right.status]);
  const pages = Math.max(1, Math.ceil(results.length / pageSize));
  const currentPage = Math.min(page, pages - 1);
  const visible = results.slice(currentPage * pageSize, (currentPage + 1) * pageSize);
  const switchFilter = (value: string) => { setFilter(value); setPage(0); };
  const status = failed ? "更新连接中断" : data ? (states[data.state] ?? data.state) : "连接测评数据";

  return <>
    <header className="benchmark-header">
      <div className="benchmark-shell benchmark-header-inner">
        <a href="/" className="benchmark-brand"><Activity aria-hidden="true" />Developer Toolbox</a>
        <nav aria-label="显示设置">
          <Dropdown label="显示主题" value={theme} onChange={value => setTheme(value as Theme)} items={[["system", "跟随系统"], ["light", "浅色"], ["dark", "深色"]]} />
          <button className="benchmark-control" type="button" onClick={refresh} disabled={busy} aria-busy={busy}>
            <RefreshCw className={busy ? "refreshing" : ""} aria-hidden="true" />刷新
          </button>
        </nav>
      </div>
    </header>
    <main className="benchmark-shell benchmark-main">
      <header className="benchmark-title">
        <div><h1>SWE-bench 实测看板</h1><p>Verified · Bash Only{data && <> <span className="separator" aria-hidden="true">/</span> <code>{data.model}</code></>}</p></div>
        <div className="benchmark-connection">
          <span className="run-state" role="status" data-tone={failed ? "error" : data?.state === "running" ? "live" : "neutral"}>{status}</span>
          {data && <time dateTime={data.observedAt}>北京时间 {clock.format(new Date(data.observedAt))}</time>}
        </div>
      </header>
      {failed && <p className="benchmark-notice" role="alert">当前无法读取测评数据。{data ? "页面保留上一次成功获取的结果。" : "页面会自动重试。"}</p>}
      <div className="benchmark-overview">
        <section className="benchmark-panel benchmark-progress" aria-labelledby="progress-title">
          <header><h2 id="progress-title">整卷进度</h2>{data && <span className="number muted">{percent.format(complete.length / data.total)}</span>}</header>
          <p className="progress-total"><strong>{data ? number.format(complete.length) : "—"}</strong><span> / {data ? number.format(data.total) : "—"} 题已登记</span></p>
          <progress value={complete.length} max={data?.total ?? 1} aria-label="已登记题目" />
          <dl className="benchmark-tallies">
            <div><dt>补丁通过 / 已判题</dt><dd><strong className="positive">{data ? number.format(passed) : "—"}</strong> / {data ? number.format(graded.length) : "—"}</dd></div>
            <div><dt>会话通过</dt><dd>{data ? number.format(sessions) : "—"}</dd></div>
            <div><dt>阻塞或中断</dt><dd>{data ? number.format(blocked) : "—"}</dd></div>
          </dl>
          <div className="benchmark-active">
            <Terminal aria-hidden="true" />
            <div><p>{data?.active ? (data.active.status === "paused" ? "最后处理" : "当前题目") : "任务队列"}</p>
              <strong>{data?.active ? <code>{data.active.id}</code> : data ? "暂无在途题目" : "等待测评数据"}</strong></div>
            {data?.active && <span className="muted active-counts">{number.format(data.active.usage?.requests ?? 0)} 次请求 · {number.format(data.active.usage?.bashCalls ?? 0)} 次 Bash</span>}
          </div>
        </section>
        <section className="benchmark-panel benchmark-cost" aria-labelledby="cost-title">
          <header><h2 id="cost-title">模型用量与成本</h2><span className="muted">USD</span></header>
          <div className="benchmark-cost-summary"><strong>{estimate(usage)}</strong><span>累计估算</span></div>
          <p className="muted cost-note">网关未提供账单。按已返回的 token 用量和下方单价估算。</p>
          <dl className="benchmark-token-counts">
            <div><dt>输入 token</dt><dd>{data ? number.format(usage.input) : "—"}</dd></div>
            <div><dt>输出 token</dt><dd>{data ? number.format(usage.output) : "—"}</dd></div>
          </dl>
          <div className="benchmark-rates">
            <label>输入单价 / 百万 token<input className="benchmark-control" type="number" step="any" min="0" max="1000000" placeholder="USD" value={inputRate}
              aria-invalid={inputRate !== "" && rates[0] === null} onChange={event => { setInputRate(event.target.value); remember("swebench.inputRate", event.target.value); }} /></label>
            <label>输出单价 / 百万 token<input className="benchmark-control" type="number" step="any" min="0" max="1000000" placeholder="USD" value={outputRate}
              aria-invalid={outputRate !== "" && rates[1] === null} onChange={event => { setOutputRate(event.target.value); remember("swebench.outputRate", event.target.value); }} /></label>
          </div>
          <p className="muted meter-note">{(inputRate !== "" && rates[0] === null) || (outputRate !== "" && rates[1] === null)
            ? "请输入有效的非负单价。" : data ? <>用量覆盖 {number.format(usage.metered)} / {number.format(usage.requests)} 次请求{missingJournal ? "，部分日志超出读取范围" : ""}</> : "等待模型用量"}</p>
        </section>
      </div>
      <section className="benchmark-panel benchmark-cases" aria-labelledby="cases-title">
        <header className="benchmark-case-header">
          <div><h2 id="cases-title">逐题结果</h2><p>补丁通过表示独立判题通过。会话通过还要求 Agent 正常结束。</p></div>
          <div className="case-controls">
            <label className="benchmark-search"><Search aria-hidden="true" /><input className="benchmark-control" aria-label="搜索题号或仓库" type="search" placeholder="搜索题号或仓库" value={query}
              onChange={event => { setQuery(event.target.value); setPage(0); }} /></label>
            <Dropdown label="按题目状态筛选" value={filter} onChange={switchFilter} items={[["all", "全部状态"], ["running", "运行中"],
              ["passed", "补丁通过"], ["failed", "补丁未通过"], ["finished", "已结束"], ["blocked", "环境阻塞"], ["interrupted", "运行中断"], ["pending", "待运行"], ["paused", "待恢复"]]} />
          </div>
        </header>
        <div className="benchmark-scroll" tabIndex={0} role="region" aria-label="逐题结果表格">
          <Table><TableHeader><TableRow>
            <TableHead scope="col">题目</TableHead><TableHead scope="col">状态</TableHead><TableHead scope="col">项目补丁</TableHead>
            <TableHead scope="col">项目会话</TableHead><TableHead scope="col" title="GPT-5.2-Codex · mini-SWE-agent 2.0.0">Codex 基线</TableHead>
            <TableHead scope="col" title="Claude Opus 4.6 · mini-SWE-agent 2.0.0">Claude 基线</TableHead><TableHead scope="col">估算成本</TableHead>
          </TableRow></TableHeader><TableBody>
            {visible.map(item => <TableRow key={item.id} data-state={item.status === "running" ? "selected" : undefined}>
              <TableCell><code>{item.id}</code></TableCell><TableCell><span className="case-state" data-status={item.status}>{labels[item.status]}</span>
                {item.error && <small title={item.error}>{errors[item.error] ?? item.error}</small>}</TableCell>
              <TableCell><Verdict value={item.patch} /></TableCell><TableCell><Verdict value={item.session} /></TableCell>
              <TableCell><Verdict value={item.codex} /></TableCell><TableCell><Verdict value={item.claude} /></TableCell>
              <TableCell className="number">{estimate(item.usage)}</TableCell>
            </TableRow>)}
            {visible.length === 0 && <TableRow><TableCell className="benchmark-empty" colSpan={7}>{data ? "没有匹配的题目，请调整搜索或筛选。" : failed ? "暂时无法读取题目。" : "正在读取冻结题单。"}</TableCell></TableRow>}
          </TableBody></Table>
        </div>
        <footer className="benchmark-pagination">
          <span className="muted number">{results.length > 0 ? `${currentPage * pageSize + 1}–${Math.min((currentPage + 1) * pageSize, results.length)} / ${results.length} 题` : "0 题"}</span>
          <div><button className="benchmark-control" type="button" disabled={currentPage === 0} onClick={() => setPage(currentPage - 1)}>上一页</button>
            <button className="benchmark-control" type="button" disabled={currentPage + 1 >= pages} onClick={() => setPage(currentPage + 1)}>下一页</button></div>
        </footer>
      </section>
    </main>
  </>;
}

createRoot(document.getElementById("dashboard")!).render(<Dashboard />);
