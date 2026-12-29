import Progress from "antd/es/progress";
import { ChevronRight, CircleAlert, CircleCheck, FolderOpen, LoaderCircle, RefreshCw, RotateCcw, Save, ShieldCheck, X } from "lucide-react";
import { Dialog } from "radix-ui";
import type { EverythingStatus, FileIndexStatus } from "../../lib/ipc/bindings";
import { indexDetails, labels } from "./file-index-progress";
import { fileErrorMessage } from "./ipc";
import "./file-index-panel.css";

type Props = {
  local: boolean;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  index: FileIndexStatus | undefined;
  everything: EverythingStatus | undefined;
  error: unknown;
  rebuilding: boolean;
  onRebuild: () => void;
  authorizing: boolean;
  onAuthorize: () => void;
  onSwitch: () => void;
  onRetry: () => void;
  onInstall: () => void;
};

export function FileIndexPanel(props: Props) {
  const { local, index, everything, error } = props;
  const details = local && index ? indexDetails(index) : undefined;
  const ready = local ? details?.ready : everything?.canSearch;
  const busy = !error && (local ? !index || index.building || props.rebuilding
    : !everything || ["checking", "starting", "databaseLoading"].includes(everything.availability));
  const title = error ? "无法获取索引状态" : local ? details?.title ?? "正在加载索引"
    : ready ? "Everything 已就绪" : "Everything";
  const summary = local ? details?.items ?? "本地索引" : everything?.message ?? "正在检测服务";
  const estimate = !error && busy ? details?.estimate : undefined;
  const ring = estimate ?? (busy ? details?.writePercent : undefined);
  return (
    <Dialog.Root open={props.open} onOpenChange={props.onOpenChange}>
      <Dialog.Trigger asChild>
        <button type="button" className="fm-index-summary" data-engine={local ? "native" : "everything"}
          aria-label={`索引详情，${title}，${summary}`} title={details?.skipped ?? summary}>
          {ring != null ? (
            <Progress type="circle" size={20} strokeWidth={12} showInfo={false} percent={ring}
              strokeColor="var(--primary)" railColor="var(--file-index-track)" aria-label={estimate == null ? "快照写入进度" : "目录读取预估进度"} />
          ) : busy ? <LoaderCircle className="is-spinning" size={20} />
            : ready && !error && !details?.saveError ? <CircleCheck className="fm-index-ok" size={20} />
            : <CircleAlert size={20} />}
          <span><strong>{title}</strong><small>{summary}</small></span>
          <ChevronRight size={14} />
        </button>
      </Dialog.Trigger>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content className="dialog-content fm-index-dialog">
          <header className="dialog-heading">
            <Dialog.Title>索引详情</Dialog.Title>
            <Dialog.Close className="icon-button" aria-label="关闭索引详情"><X size={16} /></Dialog.Close>
          </header>
          <section>
            <Dialog.Description className="fm-index-overview" data-busy={busy}>
              {local ? `${summary} · ${title}` : `${title} ${everything?.version ?? ""}`}
            </Dialog.Description>
            {error != null && <p className="field-error">{fileErrorMessage(error)}</p>}
            {details && index && (
              <>
                <div className="fm-index-rows">
                  <div><span><RefreshCw />索引更新</span><span>{details.update}</span></div>
                  <div><span><RotateCcw />重建索引</span><span>{details.rebuild}</span></div>
                  <div>
                    <span><FolderOpen />目录读取</span><span>{details.read}</span>
                    {estimate != null && (
                      <Progress percent={estimate} showInfo={false} size="small" strokeColor="var(--primary)"
                        railColor="var(--file-index-track)" aria-label="目录读取预估进度" />
                    )}
                    <small>
                      {index.volumes.map((disk) => (
                        <span key={disk.driveId}>{disk.driveId}: {labels[disk.phase]} · 已扫描 {disk.scannedDirectories.toLocaleString()} 个目录</span>
                      ))}
                      {details.pending && <span>{details.pending}</span>}
                    </small>
                    {!error && (details.canAuthorize || index.administrator || props.authorizing) && (
                      <div className="fm-index-permission">
                        <small role="status">
                          {props.authorizing ? "请在 Windows 中确认管理员授权。"
                            : index.administrator ? "本次索引已启用管理员模式，完成后自动退出该模式。"
                            : "部分目录可能需要管理员权限。授权仅用于本次索引，读取文件名和目录名。"}
                        </small>
                        {!index.administrator && (
                          <button type="button" className="button button--secondary"
                            disabled={props.authorizing || props.rebuilding} onClick={props.onAuthorize}>
                            <ShieldCheck size={16} aria-hidden="true" />
                            {props.authorizing ? "等待授权…" : "以管理员模式启动"}
                          </button>
                        )}
                      </div>
                    )}
                  </div>
                  <div>
                    <span><Save />保存进度</span>
                    <span className={details.saveError ? "field-error" : undefined}>
                      {details.committed && <CircleCheck className="fm-index-ok" />}{details.save}
                    </span>
                    {details.writePercent != null && (
                      <Progress percent={details.writePercent} showInfo={false} size="small" strokeColor="var(--primary)"
                        railColor="var(--file-index-track)" aria-label="快照写入进度" />
                    )}
                  </div>
                </div>
                {details.skipped && <p>{details.skipped}</p>}
                {index.warning && <p>{index.warning}</p>}
              </>
            )}
            {!local && <p>{summary}</p>}
            {!local && !ready && everything?.cleanupWarning && <p>{everything.cleanupWarning}</p>}
          </section>
          <footer className="dialog-actions">
            <button className="button button--secondary" type="button" onClick={props.onSwitch}>
              {local ? "切换到 Everything" : "切换到本地索引"}
            </button>
            {local ? (
              <button type="button" className="button button--primary" disabled={index?.building || props.rebuilding || props.authorizing || index?.administrator}
                onClick={props.onRebuild}>重建索引</button>
            ) : !ready && (
              <>
                <button type="button" className="button button--secondary" disabled={everything?.canRetry === false}
                  onClick={props.onRetry}>重新检测</button>
                <button type="button" className="button button--primary" onClick={props.onInstall}>安装服务</button>
              </>
            )}
            <Dialog.Close className="button button--secondary">关闭</Dialog.Close>
          </footer>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
