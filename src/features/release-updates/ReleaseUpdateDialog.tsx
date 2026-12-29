import { DialogCloseButton } from "../../components/ui/DialogCloseButton";
import * as Tabs from "../../components/ui/ResponsiveTabs";
import XMarkdown from "@ant-design/x-markdown";
import { useInfiniteQuery, useMutation, useQueryClient } from "@tanstack/react-query";
import { History } from "lucide-react";
import { Dialog } from "radix-ui";
import { useState } from "react";
import { commands, type ReleaseNote, type ReleaseUpdateStatus } from "../../lib/ipc/bindings";
import { installedNote, mergeHistory } from "./release-history";
import { releaseData, releaseError, releaseStatusKey } from "./ReleaseUpdateControl";

type Props = {
  initialSection: "update" | "history";
  status: ReleaseUpdateStatus | undefined;
  checkError: unknown;
  checking: boolean;
  checked: boolean;
  onCheck: () => void;
  onClose: () => void;
  restoreFocus: () => void;
};

function ReleaseNotes({ release }: { release: ReleaseNote }) {
  return release.body?.trim() ? (
    <XMarkdown escapeRawHtml disableDefaultStyles
      dompurifyConfig={{ FORBID_TAGS: ["img", "a", "video", "audio", "iframe", "form"], FORBID_ATTR: ["style", "id", "name"] }}>
      {release.body}
    </XMarkdown>
  ) : <p className="release-update-muted">此版本未附更新说明。</p>;
}

function ReleaseHistory({ status }: { status: ReleaseUpdateStatus }) {
  const installed = installedNote(status.currentVersion);
  const [showOthers, setShowOthers] = useState(false);
  const online = showOthers && status.enabled;
  const history = useInfiniteQuery({
    queryKey: ["release-history"],
    enabled: online,
    initialPageParam: 1,
    queryFn: async ({ pageParam }) => releaseData(await commands.listReleaseHistory(pageParam)),
    getNextPageParam: (page) => page.nextPage ?? undefined,
    retry: false,
  });
  const releases = mergeHistory(installed, online ? history.data?.pages.flatMap(page => page.releases) ?? [] : []);
  return (
    <>
      {releases.map((release) => (
        <article className="release-update-history-entry" key={release.version}>
          <header>
            <h3>Aier {release.version}</h3>
            {release.version === installed?.version && <span className="release-update-muted">当前版本</span>}
            {release.publishedAt && (
              <time dateTime={release.publishedAt}>{new Date(release.publishedAt).toLocaleDateString("zh-CN")}</time>
            )}
          </header>
          <ReleaseNotes release={release} />
        </article>
      ))}
      {!installed && !online && <p className="release-update-muted">当前安装未附带对应版本的更新日志。</p>}
      {status.enabled && !online && (
        <button className="button button--secondary" type="button" onClick={() => setShowOthers(true)}>
          {installed ? "查看其他版本" : "从 GitHub 读取更新日志"}
        </button>
      )}
      {online && history.isPending && <p role="status">正在读取 GitHub 更新日志…</p>}
      {online && history.isError && <p role="alert">{releaseError(history.error)}</p>}
      {online && history.isSuccess && !history.hasNextPage && !releases.some(note => note.version !== installed?.version) && (
        <p className="release-update-muted">{installed ? "暂无其他版本的更新日志。" : "暂无已发布的更新日志。"}</p>
      )}
      {online && history.hasNextPage ? (
        <button className="button button--secondary" type="button" disabled={history.isFetching}
          onClick={() => { void history.fetchNextPage(); }}>
          {history.isFetchingNextPage ? "正在加载…" : "加载更早版本"}
        </button>
      ) : online && history.isError && (
        <button className="button button--secondary" type="button" disabled={history.isFetching}
          onClick={() => { void history.refetch(); }}>重试</button>
      )}
    </>
  );
}

export default function ReleaseUpdateDialog({ initialSection, status, checkError, checking, checked, onCheck, onClose, restoreFocus }: Props) {
  const [section, setSection] = useState<string>(initialSection);
  const queryClient = useQueryClient();
  const candidate = status?.available;
  const action = useMutation({
    mutationFn: async ({ kind, version }: { kind: "install" | "skip"; version: string }) => {
      releaseData(kind === "install" ? await commands.installReleaseUpdate(version) : await commands.skipReleaseUpdate(version));
    },
    onSuccess: (_, request) => {
      if (request.kind === "skip") void queryClient.invalidateQueries({ queryKey: releaseStatusKey });
      onClose();
    },
  });
  const busy = checking || action.isPending;
  const canInstall = Boolean(candidate && checked && !checkError);
  const activeMessage = action.isPending
    ? action.variables?.kind === "install" ? "正在下载并验证安装包…" : "正在保存…"
    : checking ? "正在检查版本并为可用更新备份数据…" : null;
  const statusError = action.error ?? checkError;

  return (
    <Dialog.Root open onOpenChange={(open) => { if (!open && !action.isPending) onClose(); }}>
      <Dialog.Portal>
        <Dialog.Overlay className="dialog-overlay" />
        <Dialog.Content className="dialog-content release-update-dialog" onCloseAutoFocus={(event) => {
          event.preventDefault();
          restoreFocus();
        }}>
          <div className="dialog-heading">
            <div>
              <Dialog.Title className="release-update-title">{candidate ? `Aier ${candidate.version} 可更新` : "Aier 更新与安装"}</Dialog.Title>
              <Dialog.Description className="release-update-description">
                {status && `当前版本 ${status.currentVersion}。`}
                {candidate && "验证通过后将保存云文档，自动停止任务、安装更新并重启。其他未保存的草稿将丢弃。"}
              </Dialog.Description>
            </div>
            <DialogCloseButton aria-label="关闭" disabled={action.isPending} />
          </div>
          <Tabs.Root value={section} onValueChange={setSection}>
            <Tabs.List className="release-update-tabs" aria-label="更新面板">
              <Tabs.Trigger value="update">检查更新</Tabs.Trigger>
              <Tabs.Trigger value="history"><History size={15} aria-hidden="true" />更新日志</Tabs.Trigger>
            </Tabs.List>
            <Tabs.Content value="update" className="release-update-pane" tabIndex={0}>
              {activeMessage && <p role="status">{activeMessage}</p>}
              {statusError != null && !busy && <p className="release-update-error" role="alert">{releaseError(statusError)}</p>}
              {candidate && <ReleaseNotes release={candidate} />}
              {candidate && canInstall && !busy && <p className="release-update-muted">数据备份已完成。</p>}
              {!candidate && !busy && statusError == null && (
                <p>{checked ? "没有可用的正式版更新。" : status?.enabled ? "点击下方按钮检查新版本。" : "当前安装未配置签名更新源。"}</p>
              )}
            </Tabs.Content>
            <Tabs.Content value="history" className="release-update-pane" tabIndex={0}>
              {status ? <ReleaseHistory status={status} /> : (
                <p>{checking ? "正在读取版本信息…" : "暂时无法读取当前版本。"}</p>
              )}
            </Tabs.Content>
          </Tabs.Root>
          <div className="dialog-actions">
            {status?.enabled && section === "update" && <span className="release-update-source">更新源 GitHub Releases</span>}
            {section === "update" && candidate && (
              <button className="button button--secondary" type="button" disabled={busy}
                onClick={() => action.mutate({ kind: "skip", version: candidate.version })}>跳过此版本</button>
            )}
            <Dialog.Close className="button button--secondary" disabled={action.isPending}>
              {section === "update" && candidate ? "稍后" : "关闭"}
            </Dialog.Close>
            {section === "update" && status?.enabled && (
              canInstall && candidate ? (
                <button className="button button--primary" type="button" disabled={busy}
                  onClick={() => action.mutate({ kind: "install", version: candidate.version })}>安装并重启</button>
              ) : (
                <button className="button button--primary" type="button" disabled={busy}
                  onClick={() => { action.reset(); onCheck(); }}>{checked || checkError ? "重新检查" : "检查更新"}</button>
              )
            )}
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
