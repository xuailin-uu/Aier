import { useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { isTauri } from "@tauri-apps/api/core";
import { toast } from "sonner";
import {
  ElementButton as Button,
  SettingsFooter,
  SettingsGroup,
  SettingsRow,
  Switch,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  showSaveSuccessToast,
} from "../components/ui";
import { selectSource, useScheduleSource } from "../features/schedule";
import { commands, type DiagnosticEntry } from "../lib/ipc/bindings";
import { developerLogKey, resolveDeveloperStack } from "../lib/developer-log";
import {
  acquireWorkspaceLease, usePageValue, useSettingsResidency, useWindowVisibility, useWorkspaceVisible,
} from "../lib/workspace-resources";

const path = "/settings/developer";

export default function DeveloperSettingsPage() {
  const source = useScheduleSource();
  const queryClient = useQueryClient();
  const [before, setBefore] = usePageValue<number | null>(path, "before", null);
  const [expandedIds, setExpandedIds] = usePageValue<number[]>(path, "expandedIds", []);
  const [resolving, setResolving] = useState<number[]>([]);
  const windowVisible = useWindowVisibility();
  const visible = useWorkspaceVisible() && windowVisible;
  const [saving, setSaving] = useState(false);
  const [exporting, setExporting] = useState(false);
  useSettingsResidency(path, saving || exporting || resolving.length > 0 ? "pending" : "clean");
  const native = isTauri();
  const query = useQuery({
    queryKey: [...developerLogKey, visible ? before : "inactive"],
    queryFn: async () => {
      const result = await commands.developerLogPage(before);
      if (result.status === "error") throw result.error;
      return result.data;
    },
    enabled: native && visible,
    refetchInterval: ({ state }) => visible && before === null && state.data?.enabled ? 2_000 : false,
    gcTime: 0,
  });
  const page = visible ? query.data : undefined;
  const omitted = page?.omitted;
  useEffect(() => {
    if (omitted && expandedIds.some(id => id <= omitted)) {
      setExpandedIds(ids => ids.filter(id => id > omitted));
      toast.info("已展开的旧日志已被淘汰。");
    }
  }, [omitted, expandedIds, setExpandedIds]);

  async function toggleStack(entry: DiagnosticEntry) {
    const open = expandedIds.includes(entry.id);
    setExpandedIds(ids => open ? ids.filter(id => id !== entry.id) : [...ids, entry.id]);
    if (open || resolving.includes(entry.id) ||
      (entry.stackState !== "pending" && entry.stackState !== "resolving")) return;
    const release = acquireWorkspaceLease(path, "pending");
    setResolving(ids => [...ids, entry.id]);
    try {
      await resolveDeveloperStack(queryClient, entry);
    } catch (error) {
      toast.error(diagnosticError(error));
      setExpandedIds(ids => ids.filter(id => id !== entry.id));
      await queryClient.invalidateQueries({ queryKey: developerLogKey });
    } finally {
      setResolving(ids => ids.filter(id => id !== entry.id));
      release();
    }
  }

  async function setCapture(enabled: boolean) {
    const release = acquireWorkspaceLease(path, "pending");
    setSaving(true);
    try {
      const result = await commands.developerLogSetEnabled(enabled);
      if (result.status === "error") throw result.error;
      await queryClient.invalidateQueries({ queryKey: developerLogKey });
      showSaveSuccessToast("开发者模式设置已保存");
    } catch (error) {
      toast.error(diagnosticError(error));
    } finally {
      setSaving(false);
      release();
    }
  }

  async function exportLogs() {
    const release = acquireWorkspaceLease(path, "pending");
    setExporting(true);
    try {
      const result = await commands.developerLogExport();
      if (result.status === "error") throw result.error;
      if (result.data) {
        showSaveSuccessToast("运行日志已导出");
        await queryClient.invalidateQueries({ queryKey: developerLogKey });
      }
    } catch (error) {
      toast.error(diagnosticError(error));
    } finally {
      setExporting(false);
      release();
    }
  }

  return (
    <section className="developer-settings" aria-labelledby="developer-heading">
      <div className="setting-description" data-selectable-text>
        <h2 id="developer-heading">开发者模式</h2>
        <p>查看应用诊断信息，或切换到独立的模拟日程。</p>
      </div>
      <SettingsGroup title="测试设置">
        <SettingsRow title="日程模拟数据" description="开启后在日程中显示模拟数据，关闭后返回个人日程。两套日程分别保存。">
          <Switch
            aria-label="日程模拟数据"
            checked={source === "examples"}
            onCheckedChange={(enabled) => {
              try {
                selectSource(enabled ? "examples" : "personal");
                showSaveSuccessToast("日程数据设置已保存");
              } catch {
                toast.error("无法保存日程数据设置");
              }
            }}
          />
        </SettingsRow>
        <SettingsRow title="记录运行日志" description="记录本次运行中已脱敏的宿主调用、错误栈和诊断事件。超出保留容量的旧记录会被淘汰。">
          <Switch aria-label="记录运行日志" checked={page?.enabled ?? false} disabled={!page || saving} onCheckedChange={(enabled) => void setCapture(enabled)} />
        </SettingsRow>
      </SettingsGroup>
      <SettingsGroup title="运行日志">
        <SettingsRow title="运行环境" description={page
          ? [page.os, page.arch, page.version, page.debug ? "调试构建" : "发行构建", "PID " + page.processId].join(" · ")
          : "应用版本、操作系统、架构和进程标识"}>
          <Button
            className="settings-action settings-action--primary"
            disabled={!page || exporting || (!page.entries.length && before === null)}
            onClick={() => void exportLogs()}
          >
            {exporting ? "正在导出" : "导出日志"}
          </Button>
        </SettingsRow>
        {!native && <p role="status">运行日志可在桌面应用中查看。</p>}
        {query.isPending && native && <p role="status">正在读取运行日志…</p>}
        {query.isError && <p role="alert">{diagnosticError(query.error)}</p>}
        {page && (
          <>
            {page.omitted > 0 && <p role="status">已滚动淘汰 {page.omitted} 条旧记录。</p>}
            {page.entries.length > 0 ? (
              <Table aria-label="运行日志">
                <TableHeader><TableRow>
                  <TableHead>时间</TableHead><TableHead>级别</TableHead><TableHead>执行位置与详情</TableHead>
                </TableRow></TableHeader>
                <TableBody>
                  {page.entries.map((entry) => (
                    <TableRow key={entry.id}>
                      <TableCell><time dateTime={entry.time}>{new Date(entry.time).toLocaleTimeString()}</time></TableCell>
                      <TableCell>{entry.level}</TableCell>
                      <TableCell data-selectable-text>
                        <code>{entry.target}{entry.location ? " · " + entry.location : ""}</code>
                        {Object.entries(entry.fields).map(([field, value]) => (
                          <div key={field}><code>{field} = {value}</code></div>
                        ))}
                        {entry.stackState !== "none" && (
                          <details open={expandedIds.includes(entry.id)}>
                            <summary onClick={(event) => {
                              event.preventDefault();
                              void toggleStack(entry);
                            }}>错误栈</summary>
                            {entry.stackState === "resolved" ? (
                              <pre>{entry.stack.join("\n")}</pre>
                            ) : (
                              <div role="status">
                                {entry.stackError ?? (resolving.includes(entry.id) || entry.stackState === "resolving"
                                  ? "正在解析错误栈…" : "等待解析错误栈，请收起后重新展开。")}
                              </div>
                            )}
                          </details>
                        )}
                      </TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            ) : (
              <p role="status">{page.enabled ? "这一页没有可显示的记录。" : "开启记录运行日志后可在这里查看。"}</p>
            )}
            <SettingsFooter>
              <div className="developer-settings__pagination">
                <Button className="settings-action" size="small" onClick={() => before === null ? void query.refetch() : setBefore(null)} disabled={query.isFetching}>最新记录</Button>
                <Button className="settings-action" size="small" disabled={page.nextBefore === null} onClick={() => setBefore(page.nextBefore)}>较早记录</Button>
              </div>
            </SettingsFooter>
          </>
        )}
      </SettingsGroup>
    </section>
  );
}

function diagnosticError(error: unknown) {
  if (error && typeof error === "object" && "message" in error && typeof error.message === "string") {
    return error.message;
  }
  return "运行日志操作失败";
}
