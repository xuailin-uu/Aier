import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  ArrowDown,
  ArrowUp,
  CircleAlert,
  CircleStop,
  ListTree,
  LoaderCircle,
  RefreshCw,
} from "lucide-react";
import { toast } from "sonner";

import {
  ConfirmDialog,
  Popover,
  PopoverContent,
  PopoverTrigger,
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "../../components/ui";
import {
  commands,
  type SshProcessInfo,
  type SshProcessSortBy,
} from "../../lib/ipc/bindings";
import { commandData, errorMessage } from "./ipc";

const PROCESS_COUNTS = [5, 10, 20] as const;
const PROCESS_REFRESH_INTERVAL_MS = 3_000;

type ProcessSort = {
  key: SshProcessSortBy;
  descending: boolean;
};

function formatMemory(bytes: number): string {
  const value = Math.max(0, bytes);
  if (value >= 1024 ** 3) return `${(value / 1024 ** 3).toFixed(1)} GiB`;
  if (value >= 1024 ** 2) return `${(value / 1024 ** 2).toFixed(1)} MiB`;
  if (value >= 1024) return `${(value / 1024).toFixed(1)} KiB`;
  return `${Math.round(value)} B`;
}

function formatCpu(percent: number | null): string {
  if (percent === null || !Number.isFinite(percent)) return "--";
  return `${Math.max(0, percent).toFixed(1)}%`;
}

export function SshProcessPopover({ sessionId }: { sessionId: string }) {
  const [open, setOpen] = useState(false);
  const [limit, setLimit] = useState<(typeof PROCESS_COUNTS)[number]>(5);
  const [sort, setSort] = useState<ProcessSort>({ key: "cpu", descending: true });
  const [processToStop, setProcessToStop] = useState<SshProcessInfo | null>(null);
  const [stopPending, setStopPending] = useState(false);
  const [stopError, setStopError] = useState<string | null>(null);
  const queryKey = ["ssh-processes", sessionId, sort.key, sort.descending, limit] as const;
  const processesQuery = useQuery({
    queryKey,
    queryFn: () => commandData(commands.listSshProcesses({
      sessionId,
      sortBy: sort.key,
      descending: sort.descending,
      limit,
    })),
    enabled: open,
    retry: false,
    staleTime: PROCESS_REFRESH_INTERVAL_MS - 500,
    gcTime: 60_000,
    refetchInterval: open ? PROCESS_REFRESH_INTERVAL_MS : false,
    refetchIntervalInBackground: false,
    refetchOnWindowFocus: false,
    refetchOnReconnect: false,
  });

  const changeSort = (key: SshProcessSortBy) => {
    setSort((current) => ({
      key,
      descending: current.key === key ? !current.descending : true,
    }));
  };
  const sortHeading = (key: SshProcessSortBy, label: string) => (
    <TableHead
      className={`ssh-process-popover__metric-column is-${key}`}
      aria-sort={sort.key === key ? (sort.descending ? "descending" : "ascending") : "none"}
    >
      <button type="button" onClick={() => changeSort(key)}>
        {label}
        {sort.key === key && (
          sort.descending
            ? <ArrowDown size={12} aria-hidden="true" />
            : <ArrowUp size={12} aria-hidden="true" />
        )}
      </button>
    </TableHead>
  );
  const stopProcess = async () => {
    if (!processToStop || stopPending) return;
    setStopPending(true);
    setStopError(null);
    try {
      await commandData(commands.stopSshProcess({
        sessionId,
        pid: processToStop.pid,
        expectedName: processToStop.name,
      }));
      toast.success("已发送进程终止请求", {
        description: `${processToStop.name} · PID ${processToStop.pid}`,
      });
      setProcessToStop(null);
      await processesQuery.refetch();
    } catch (error) {
      setStopError(errorMessage(error));
    } finally {
      setStopPending(false);
    }
  };

  return (
    <>
      <Popover open={open} onOpenChange={setOpen}>
        <PopoverTrigger asChild>
          <button
            className="bottom-status-bar__item ssh-process-popover__trigger"
            type="button"
            aria-label="查看 SSH 进程"
            title="查看 SSH 进程"
          >
            <ListTree size={13} aria-hidden="true" />
            <span>进程</span>
          </button>
        </PopoverTrigger>
        <PopoverContent
          className="ssh-process-popover terminal-scroll-surface"
          align="end"
          side="top"
          sideOffset={8}
          aria-label="SSH 进程列表"
        >
          <div className="ssh-process-popover__header">
            <strong>进程</strong>
            <Select
              value={String(limit)}
              onValueChange={(value) => setLimit(Number(value) as (typeof PROCESS_COUNTS)[number])}
            >
              <SelectTrigger
                className="ssh-process-popover__count"
                size="sm"
                aria-label="显示进程数量"
                title="显示进程数量"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent className="terminal-scroll-surface" align="end">
                {PROCESS_COUNTS.map((count) => (
                  <SelectItem key={count} value={String(count)}>{count}</SelectItem>
                ))}
              </SelectContent>
            </Select>
          </div>
          <div className="ssh-process-popover__table-scroll">
            {processesQuery.isPending ? (
              <div className="ssh-process-popover__state" role="status">
                <LoaderCircle className="is-spinning" size={18} aria-hidden="true" />
                <span>正在读取进程…</span>
              </div>
            ) : processesQuery.isError ? (
              <div className="ssh-process-popover__state is-error" role="alert">
                <CircleAlert size={18} aria-hidden="true" />
                <span>{errorMessage(processesQuery.error)}</span>
                <button type="button" onClick={() => void processesQuery.refetch()}>
                  <RefreshCw size={13} aria-hidden="true" />重试
                </button>
              </div>
            ) : (processesQuery.data?.length ?? 0) === 0 ? (
              <div className="ssh-process-popover__state" role="status">
                <ListTree size={18} aria-hidden="true" />
                <span>没有可显示的用户进程</span>
              </div>
            ) : (
              <Table stickyHeader className="ssh-process-popover__table" aria-label="SSH 进程">
                <TableHeader>
                  <TableRow>
                    <TableHead>进程</TableHead>
                    <TableHead className="ssh-process-popover__pid-column">进程 ID</TableHead>
                    {sortHeading("cpu", "CPU")}
                    {sortHeading("memory", "内存")}
                    <TableHead className="ssh-process-popover__action-column">操作</TableHead>
                  </TableRow>
                </TableHeader>
                <TableBody>
                  {processesQuery.data?.map((process) => (
                    <TableRow key={process.pid}>
                      <TableCell className="ssh-process-popover__name-cell" title={process.name}>
                        <span>{process.name}</span>
                      </TableCell>
                      <TableCell className="ssh-process-popover__pid-column">
                        <code>{process.pid}</code>
                      </TableCell>
                      <TableCell className="ssh-process-popover__metric-column is-cpu">
                        {formatCpu(process.cpuUsagePercent)}
                      </TableCell>
                      <TableCell className="ssh-process-popover__metric-column is-memory">
                        {formatMemory(process.memoryBytes)}
                      </TableCell>
                      <TableCell className="ssh-process-popover__action-column">
                        <button
                          className="ssh-process-popover__stop"
                          type="button"
                          aria-label={`终止进程 ${process.name}，PID ${process.pid}`}
                          title={`终止 ${process.name}`}
                          onClick={() => {
                            setStopError(null);
                            setProcessToStop(process);
                          }}
                        >
                          <CircleStop size={15} aria-hidden="true" />
                        </button>
                      </TableCell>
                    </TableRow>
                  ))}
                </TableBody>
              </Table>
            )}
          </div>
        </PopoverContent>
      </Popover>
      <ConfirmDialog
        open={processToStop !== null}
        title={`终止进程“${processToStop?.name ?? ""}”？`}
        description={(
          <>
            <span>
              将向 PID <code>{processToStop?.pid ?? ""}</code> 发送 SIGTERM，进程中未保存的数据可能丢失。
            </span>
            {stopError && <span className="ssh-process-popover__stop-error" role="alert">{stopError}</span>}
          </>
        )}
        confirmLabel="终止进程"
        pending={stopPending}
        pendingLabel="正在终止…"
        onOpenChange={(nextOpen) => {
          if (!nextOpen) {
            setProcessToStop(null);
            setStopError(null);
          }
        }}
        onConfirm={stopProcess}
      />
    </>
  );
}
