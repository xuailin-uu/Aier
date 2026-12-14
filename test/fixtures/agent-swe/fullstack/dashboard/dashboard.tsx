import { Activity, AlertCircle, ArrowDownToLine, Boxes, ChevronRight, CircleCheck, Search } from "lucide-react";
import { useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import "../../../../../src/styles/tokens.css";
import "../../bash-only/dashboard/dashboard.css";
import "./fullstack.css";

type Level = "pending" | "running" | "passed" | "error" | "warning" | "recovered" | "info" | "blocked";
type EventRow = {
  seq: number;
  at: string;
  case: string;
  stage: string;
  level: Level;
  message: string;
  code?: string;
  detail?: string;
  attempt?: string;
  durationMs?: number;
};
type Case = { id: string; project: string; name: string; status: Level; result?: string; kind?: "claim" | "pilot";
  development?: Level; developmentResult?: string };
type Snapshot = {
  run: string;
  suite: string;
  cases: Case[];
  events: EventRow[];
  faults: EventRow[];
  active: EventRow[];
  failures: number;
  recovered: number;
  tokens: { input: number; output: number };
  observedAt: string;
};

const labels: Record<Level, string> = {
  pending: "未开始", running: "运行中", passed: "通过", error: "失败", warning: "警告",
  recovered: "已恢复", info: "记录", blocked: "受阻",
};
const clock = new Intl.DateTimeFormat("zh-CN", {
  timeZone: "Asia/Shanghai", hour: "2-digit", minute: "2-digit", second: "2-digit", hourCycle: "h23",
});
const number = new Intl.NumberFormat("zh-CN");

function Dashboard() {
  const [snapshot, setSnapshot] = useState<Snapshot>();
  const [online, setOnline] = useState<boolean>();
  const [showAll, setShowAll] = useState(false);
  const [project, setProject] = useState("");
  const [query, setQuery] = useState("");

  useEffect(() => {
    const preference = window.matchMedia("(prefers-color-scheme: dark)");
    const applyTheme = () => { document.documentElement.dataset.theme = preference.matches ? "dark" : "light"; };
    applyTheme();
    preference.addEventListener("change", applyTheme);
    return () => preference.removeEventListener("change", applyTheme);
  }, []);

  useEffect(() => {
    let stopped = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let request: AbortController | undefined;
    async function refresh() {
      request = new AbortController();
      const deadline = setTimeout(() => request?.abort(), 4000);
      try {
        const response = await fetch("/api/snapshot", { cache: "no-store", signal: request.signal });
        if (!response.ok) throw new Error(String(response.status));
        const current: Snapshot = await response.json();
        if (!stopped) {
          setSnapshot(current);
          setOnline(true);
        }
      } catch {
        if (!stopped) setOnline(false);
      } finally {
        clearTimeout(deadline);
        if (!stopped) timer = setTimeout(refresh, 2000);
      }
    }
    void refresh();
    return () => {
      stopped = true;
      clearTimeout(timer);
      request?.abort();
    };
  }, []);

  const allCases = snapshot?.cases ?? [];
  const passed = allCases.filter(item => item.kind === "claim" && item.status === "passed").length;
  const accounted = allCases.filter(item => item.kind === "pilot" && ["passed", "error", "blocked"].includes(item.status)).length;
  const developing = allCases.some(item => item.development);
  const delivered = allCases.filter(item => item.development === "passed").length;
  const visibleEvents = (showAll ? snapshot?.events : snapshot?.faults) ?? [];
  const needle = query.trim().toLocaleLowerCase();
  const filtered = visibleEvents.filter(event =>
    (!project || event.case.startsWith(project)) &&
    (!needle || [event.case, event.stage, event.message, event.code, event.detail].some(
      field => field?.toLocaleLowerCase().includes(needle),
    )),
  );

  function exportVisibleEvents() {
    const blob = new Blob([JSON.stringify(filtered, null, 2)], { type: "application/json" });
    const url = URL.createObjectURL(blob);
    const download = document.createElement("a");
    download.href = url;
    download.download = "agent-development-events.json";
    download.click();
    setTimeout(() => URL.revokeObjectURL(url), 500);
  }

  return (
    <>
      <header className="benchmark-header"><div className="benchmark-shell benchmark-header-inner">
        <span className="benchmark-brand"><Activity aria-hidden="true" />Agent 开发验收</span>
        <div className="benchmark-connection" role="status">
          <span className="run-state" data-tone={online === true ? "live" : online === false ? "error" : undefined}>
            {online === true ? "实时连接" : online === false ? "连接中断 · 正在重试" : "连接中"}
          </span>
          {snapshot && <time dateTime={snapshot.observedAt}>{clock.format(new Date(snapshot.observedAt))} CST</time>}
        </div>
      </div></header>
      <main className="benchmark-shell benchmark-main fullstack">
        <div className="benchmark-title">
          <div><h1>开发进度与错误记录</h1><p>{snapshot?.suite ?? "读取验收记录…"}</p></div>
          <span className="muted">{snapshot?.run}</span>
        </div>
        <section className="overview" aria-label="执行概览">
          <div className="benchmark-panel metric">
            <header><Boxes aria-hidden="true" />{developing ? "项目交付" : "整项目试做"}</header>
            <strong>{developing ? delivered : accounted}<span> / 3</span></strong>
            <progress aria-label={developing ? "已通过交付验证的项目" : "已有结论的整项目试做"} max={3} value={developing ? delivered : accounted} />
          </div>
          <div className="benchmark-panel metric">
            <header><CircleCheck aria-hidden="true" />正式验收通过</header>
            <strong>{passed}<span> / {allCases.length || 18} 题</span></strong>
            <div className="muted">{snapshot?.active.length
              ? `当前 ${snapshot.active.map(attempt => attempt.case).join("、")}`
              : "无在途题目"}</div>
          </div>
          <div className="benchmark-panel metric">
            <header><AlertCircle aria-hidden="true" />错误事件</header>
            <strong className={(snapshot?.failures ?? 0) > 0 ? "negative" : ""}>{snapshot?.failures ?? 0}<span> 条</span></strong>
            <div className="muted">恢复 {snapshot?.recovered ?? 0} 条</div>
          </div>
        </section>
        <section className="benchmark-panel" aria-labelledby="event-title">
          <div className="benchmark-case-header event-header">
            <div>
              <h2 id="event-title">执行记录</h2>
              <p>{filtered.length} 条 · 按发生时间倒序</p>
            </div>
            <div className="case-controls">
              <button className="benchmark-control view-toggle" type="button" aria-pressed={!showAll} onClick={() => setShowAll(false)}>错误与恢复</button>
              <button className="benchmark-control view-toggle" type="button" aria-pressed={showAll} onClick={() => setShowAll(true)}>全部事件</button>
              <select className="benchmark-control" aria-label="按项目筛选" value={project} onChange={event => setProject(event.target.value)}>
                <option value="">全部项目</option><option value="A">设备预约</option>
                <option value="B">仓库调拨</option><option value="C">工单服务</option>
              </select>
              <label className="benchmark-search"><Search aria-hidden="true" />
                <input className="benchmark-control" aria-label="搜索日志" placeholder="题号、错误码或关键词"
                  value={query} onChange={event => setQuery(event.target.value)} />
              </label>
              <button className="benchmark-control" type="button" disabled={!filtered.length} onClick={exportVisibleEvents}>
                <ArrowDownToLine aria-hidden="true" />导出
              </button>
            </div>
          </div>
          <div className="benchmark-scroll event-log">
            {filtered.length ? filtered.map(event => (
              <details key={event.seq} className="event-row">
                <summary>
                  <time dateTime={event.at}>{clock.format(new Date(event.at))}</time>
                  <code>{event.case}</code>
                  <span className="state-chip" data-level={event.level}>{labels[event.level]}</span>
                  <span className="event-stage">{event.stage}</span>
                  <span className="event-message">{event.message}</span>
                  <ChevronRight className="event-chevron" aria-hidden="true" />
                </summary>
                <div className="event-details">
                  {event.code && <code>{event.code}</code>}
                  {event.attempt && <span className="muted">试次 {event.attempt}</span>}
                  {typeof event.durationMs === "number" && <span className="muted">{number.format(event.durationMs)} ms</span>}
                  <pre>{event.detail || event.message}</pre>
                </div>
              </details>
            )) : <p className="log-empty">{snapshot ? "当前筛选下没有记录" : "等待验收事件"}</p>}
          </div>
        </section>
        <section className="benchmark-panel" aria-labelledby="case-title">
          <div className="benchmark-case-header">
            <h2 id="case-title">验收题目</h2>
            {snapshot && <span className="muted">Token {number.format(snapshot.tokens.input)} 输入 / {number.format(snapshot.tokens.output)} 输出</span>}
          </div>
          <div className="case-groups">
            {["A", "B", "C"].map(prefix => {
              const items = allCases.filter(item => item.id.startsWith(prefix));
              return <section key={prefix} className="project-cases">
                <h3>{items[0]?.project}</h3>
                {items.map(item => <div key={item.id} className="case-row">
                  <code>{item.id}</code><span>{item.name}</span>
                  <span className="state-chip" data-level={item.development ?? item.status} title={item.developmentResult ?? item.result}>
                    {item.development === "running" ? "开发中" : item.development ? labels[item.development] :
                      (item.kind === "pilot" ? "试做" : "") + labels[item.status]}
                  </span>
                </div>)}
              </section>;
            })}
          </div>
        </section>
      </main>
    </>
  );
}

const root = document.getElementById("dashboard");
if (!root) throw new Error("Dashboard root is missing");
createRoot(root).render(<Dashboard />);
