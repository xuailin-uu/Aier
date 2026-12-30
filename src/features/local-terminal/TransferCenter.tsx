import { useEffect, useState, useSyncExternalStore } from "react";
import dayjs from "dayjs";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Dialog, Progress } from "radix-ui";
import {
  ArrowDown, ArrowUp, ArrowUpDown, Ban, ChevronRight, CircleAlert, CircleCheck,
  CircleStop, Clock3, File, FolderOpen, Monitor, Pause, Play, Trash2,
} from "lucide-react";
import {
  Glimpse, GlimpseContent, GlimpseTitle, GlimpseTrigger, Select, SelectContent, SelectItem, SelectTrigger, SelectValue,
} from "../../components/ui";
import * as Tabs from "../../components/ui/ResponsiveTabs";
import { DialogCloseButton } from "../../components/ui/DialogCloseButton";
import { SearchField } from "../../components/ui/SearchField";
import { FileTypeIcon } from "./FileTypeIcon";
import { formatFileSize } from "./file-browser-model";
import { type EntryTransfer, type EntryTransfers, finished, openDownloadFolder, paused, transferPaths } from "./entry-transfers";
import "./transfer-center.css";

const phases = {
  queued: "排队中", held: "已暂停", starting: "提交中", preparing: "准备中", running: "传输中", paused: "已暂停",
  stopping: "正在取消", completed: "已完成", cancelled: "已取消", failed: "失败",
};
const groups = {
  pending: { label: "待处理", icon: Clock3 },
  running: { label: "传输中", icon: ArrowUpDown },
  waiting: { label: "等待中", icon: Pause },
  ended: { label: "已结束", icon: CircleCheck },
  failed: { label: "失败", icon: CircleAlert },
};
type Group = keyof typeof groups;
const order = Object.keys(groups) as Group[];
const byPhase = {
  queued: "pending", starting: "pending", preparing: "pending", running: "running", stopping: "running", held: "waiting",
  paused: "waiting", completed: "ended", cancelled: "ended", failed: "failed",
} satisfies Record<EntryTransfer["phase"], Group>;

function elapsed(ms: number) {
  const duration = Math.max(0, ms);
  const minutes = Math.floor(duration / 60_000);
  const seconds = (duration % 60_000 / 1000).toFixed(3);
  return minutes ? `${minutes} 分 ${seconds} 秒` : `${seconds}s`;
}

function volume({ done, total }: EntryTransfer) {
  return formatFileSize(done) + " / " + (total === null ? "计算中" : formatFileSize(total));
}

function TransferDetails({ job }: { job: EntryTransfer }) {
  const { request, started, ended } = job;
  const { local, remote } = transferPaths(job);
  const waiting = started === undefined;
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    if (ended !== undefined || waiting) return;
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [ended, waiting]);
  return <>
    <GlimpseTitle>传输详情</GlimpseTitle>
    <dl>
      <dt><File />文件名</dt><dd>{job.name}</dd>
      <dt><ArrowUpDown />方向</dt><dd>{request.upload ? "上传 (本机 → 服务器)" : "下载 (服务器 → 本机)"}</dd>
      <dt><Monitor />主机</dt><dd>{job.host}</dd>
      <dt><FolderOpen />本地路径</dt><dd>{local}</dd>
      <dt><FolderOpen />远程路径</dt><dd>{remote}</dd>
      <dt><File />传输量</dt><dd>{volume(job)}</dd>
      <dt><Clock3 />开始时间</dt><dd>{waiting ? "尚未开始" : dayjs(started).format("YYYY-MM-DD HH:mm:ss")}</dd>
      <dt><Clock3 />已用时间</dt><dd>{waiting ? "—" : elapsed((ended ?? now) - started)}</dd>
      <dt><Clock3 />结束时间</dt><dd>{ended === undefined ? "—" : dayjs(ended).format("YYYY-MM-DD HH:mm:ss")}</dd>
      {job.phase !== "completed" && job.detail && <><dt><CircleAlert />说明</dt><dd>{job.detail}</dd></>}
    </dl>
  </>;
}

function TransferRow({ job, transfers }: { job: EntryTransfer; transfers: EntryTransfers }) {
  const { phase, done, total, speed, request, detail, started, ended } = job;
  const percent = total ? Math.min(100, done / total * 100) : null;
  const disabled = !!job.pending || phase === "stopping";
  const action = paused(job) ? "继续" : "暂停";
  const timestamp = ended !== undefined && <time dateTime={new Date(ended).toISOString()}>{dayjs(ended).format("MM-DD HH:mm:ss")}</time>;
  return <Glimpse openDelay={300} closeDelay={100}>
    <GlimpseTrigger asChild>
      <div className="transfer-row" data-phase={phase} role="group" tabIndex={0} aria-label={job.name}>
        <FileTypeIcon name={job.name} isDirectory={request.isDirectory} />
        <div className="transfer-row__identity">
          <strong>{job.name}</strong>
          <span>{job.host}</span>
        </div>
        <span className="transfer-row__direction" data-upload={request.upload}>
          {request.upload ? <ArrowUp size={14} /> : <ArrowDown size={14} />}
          {request.upload ? "上传" : "下载"}
        </span>
        <div className="transfer-row__progress">
          {phase === "completed" && ended !== undefined ? <>
            <CircleCheck size={16} aria-hidden="true" />
            <span>已完成{started !== undefined && " · 用时 " + elapsed(ended - started)}</span>
            {timestamp}
          </> : <>
            <div>
              <strong>{phases[phase]}</strong>
              <span>{volume(job)}</span>
              {phase === "running" && percent !== null && <span>{Math.floor(percent)}%</span>}
              {speed > 0 && phase === "running" && <span>{formatFileSize(speed)}/s</span>}
            </div>
            {!finished(job) && <Progress.Root className="transfer-meter" aria-label={job.name + " 传输进度"} value={percent}>
              <Progress.Indicator style={{ width: (percent ?? 0) + "%" }} />
            </Progress.Root>}
            {phase === "failed" && detail ? <span>{detail}</span> : timestamp ||
              <span>{request.upload && request.isDirectory ? "SFTP" : "SCP"} · {request.remotePath}</span>}
          </>}
        </div>
        <div className="transfer-row__actions">
          {phase === "completed" && !request.upload &&
            <button className="icon-button" type="button" title="打开对应文件夹" aria-label={"打开对应文件夹 " + job.name}
              onClick={() => void openDownloadFolder(job)}><FolderOpen size={16} /></button>}
          {finished(job) ?
            <button className="icon-button" type="button" title="删除记录" aria-label={"删除记录 " + job.name}
              onClick={() => transfers.clear(job)}><Trash2 size={15} /></button> : <>
            <button className="icon-button" type="button" disabled={disabled} title={action} aria-label={action + " " + job.name}
              onClick={() => transfers.control(job, paused(job) ? "resume" : "pause")}>
              {paused(job) ? <Play size={15} /> : <Pause size={15} />}
            </button>
            <button className="icon-button" type="button" disabled={disabled} title="取消传输" aria-label={"取消传输 " + job.name}
              onClick={() => transfers.control(job, "cancel")}><CircleStop size={16} /></button>
          </>}
        </div>
      </div>
    </GlimpseTrigger>
    <GlimpseContent className="transfer-details terminal-scroll-surface" aria-label="传输详情" side="bottom" align="start" hideWhenDetached>
      <TransferDetails job={job} />
    </GlimpseContent>
  </Glimpse>;
}

export function TransferCenter({ transfers, onClose }: { transfers: EntryTransfers; onClose: () => void }) {
  const jobs = useSyncExternalStore(transfers.subscribe, transfers.snapshot);
  const [tab, setTab] = useState("all");
  const [host, setHost] = useState("all");
  const [direction, setDirection] = useState("all");
  const [query, setQuery] = useState("");
  const [collapsed, setCollapsed] = useState<Partial<Record<Group, boolean>>>({});
  const hosts = [...new Set(jobs.map(job => job.host))];
  const selectedHost = hosts.includes(host) ? host : "all";
  const active = jobs.filter(job => !finished(job));
  const running = active.filter(job => job.phase === "running");
  const speed = running.reduce((sum, job) => sum + job.speed, 0);
  const resume = active.length > 0 && active.every(paused);
  const visible = jobs.filter(job =>
    (selectedHost === "all" || job.host === selectedHost) &&
    (direction === "all" || job.request.upload === (direction === "upload")) &&
    job.name.toLocaleLowerCase().includes(query.trim().toLocaleLowerCase()));
  const sections = order.map(key => ({ key, items: visible.filter(job => byPhase[job.phase] === key) }));
  const rows: (Group | EntryTransfer)[] = [];
  for (const { key, items } of sections) {
    if (!items.length || (tab !== "all" && key !== tab)) continue;
    rows.push(key);
    if (!collapsed[key]) rows.push(...items);
  }
  const [scroll, setScroll] = useState<HTMLDivElement | null>(null);
  const list = useVirtualizer({
    count: rows.length, getScrollElement: () => scroll,
    getItemKey: index => typeof rows[index] === "string" ? rows[index] : rows[index]!.request.transferId,
    estimateSize: index => {
      const row = rows[index]!;
      return typeof row === "string" ? 36 : finished(row) ? 48 : 72;
    },
  });
  const available = active.some(job => !job.pending && job.phase !== "stopping");
  return <Dialog.Root open onOpenChange={open => { if (!open) onClose(); }}>
    <Dialog.Portal>
      <Dialog.Overlay className="dialog-overlay" />
      <Dialog.Content className="dialog-content terminal-dialog transfer-center">
        <div className="dialog-heading">
          <ArrowUpDown size={20} />
          <Dialog.Title>传输中心</Dialog.Title>
          <Dialog.Description>所有连接的上传、下载与传输记录</Dialog.Description>
          <DialogCloseButton aria-label="关闭传输中心" />
        </div>
        <div className="transfer-center__summary">
          <strong>{active.length ? `${running.length} 项传输中 · ${active.length - running.length} 项等待` : "当前没有正在传输的任务"}</strong>
          {speed > 0 && <span>{formatFileSize(speed)}/s</span>}
          <button type="button" className="button button--secondary" disabled={!available}
            onClick={() => transfers.controlAll(resume ? "resume" : "pause")}>
            {resume ? <Play size={15} /> : <Pause size={15} />}{resume ? "全部继续" : "全部暂停"}
          </button>
          <button type="button" className="button button--destructive" disabled={!available}
            onClick={() => transfers.controlAll("cancel")}>
            <Ban size={15} />全部取消
          </button>
        </div>
        <Tabs.Root value={tab} onValueChange={setTab}>
          <Tabs.List aria-label="传输状态">
            <Tabs.Trigger value="all">全部<span>{visible.length}</span></Tabs.Trigger>
            {sections.map(({ key, items }) => <Tabs.Trigger key={key} value={key}>{groups[key].label}<span>{items.length}</span></Tabs.Trigger>)}
          </Tabs.List>
          <div className="transfer-center__filters">
            <Select value={selectedHost} onValueChange={setHost}>
              <SelectTrigger aria-label="按主机筛选"><SelectValue /></SelectTrigger>
              <SelectContent><SelectItem value="all">全部主机</SelectItem>
                {hosts.map(item => <SelectItem key={item} value={item}>{item}</SelectItem>)}
              </SelectContent>
            </Select>
            <Select value={direction} onValueChange={setDirection}>
              <SelectTrigger aria-label="按方向筛选"><SelectValue /></SelectTrigger>
              <SelectContent>
                <SelectItem value="all">全部方向</SelectItem>
                <SelectItem value="upload">上传</SelectItem>
                <SelectItem value="download">下载</SelectItem>
              </SelectContent>
            </Select>
            <SearchField value={query} onValueChange={setQuery} aria-label="搜索文件名" placeholder="搜索文件名" />
            <button type="button" className="button button--destructive" disabled={!jobs.some(finished)}
              onClick={() => { transfers.clear(); setHost("all"); }}><Trash2 size={15} />清空记录</button>
          </div>
          <Tabs.Content value={tab} forceMount ref={setScroll} className="transfer-center__list terminal-scroll-surface">
            {!rows.length ? <p className="transfer-center__empty">{jobs.length ? "没有匹配的传输任务" : "暂无传输记录"}</p> :
              <div style={{ height: list.getTotalSize(), position: "relative" }}>
                {list.getVirtualItems().map(item => {
                  const row = rows[item.index]!;
                  const Icon = typeof row === "string" ? groups[row].icon : null;
                  return <div key={item.key} style={{ position: "absolute", top: item.start, width: "100%", height: item.size }}>
                    {typeof row === "string" && Icon ?
                      <button className="transfer-center__group toolbar-button" type="button" data-group={row}
                        aria-expanded={!collapsed[row]} onClick={() => setCollapsed({ ...collapsed, [row]: !collapsed[row] })}>
                        <ChevronRight size={15} /><Icon size={16} />{groups[row].label} ({sections.find(section => section.key === row)?.items.length})
                      </button> : typeof row !== "string" && <TransferRow job={row} transfers={transfers} />}
                  </div>;
                })}
              </div>}
          </Tabs.Content>
        </Tabs.Root>
        {transfers.historyTrimmed && <small>传输记录缓存已满，仅显示本次终端工作区的最近记录</small>}
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>;
}
