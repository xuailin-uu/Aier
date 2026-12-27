import { useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Dialog } from "radix-ui";
import { CheckCircle2, CircleAlert, LoaderCircle } from "lucide-react";
import { ElementButton } from "../../components/ui";
import { DialogCloseButton } from "../../components/ui/DialogCloseButton";
import type { AiModel } from "../../lib/ipc/bindings";
import { AiEntityIcon } from "./AiEntityIcon";

export type ModelTestReport = {
  models: readonly Pick<AiModel, "id" | "providerName" | "modelId" | "displayName" | "icon" | "providerIcon">[];
  results: ReadonlyMap<string, string | null>;
  cancelled: boolean;
};

export function ModelTestProgressDialog({ report, testing, onClose, onCancel, cancelling }: {
  report: ModelTestReport;
  testing: ReadonlySet<string>;
  onClose: () => void;
  onCancel: () => void;
  cancelling: boolean;
}) {
  const { models, results } = report;
  const total = models.length;
  const pending = !report.cancelled && results.size < total;
  const failed = [...results.values()].filter(value => value !== null).length;
  const [viewport, setViewport] = useState<HTMLDivElement | null>(null);
  const virtualizer = useVirtualizer({
    count: total,
    getScrollElement: () => viewport,
    estimateSize: () => 60,
    getItemKey: index => models[index]!.id,
  });

  return <Dialog.Root open onOpenChange={open => { if (!open) onClose(); }}>
    <Dialog.Portal>
      <Dialog.Overlay className="dialog-overlay" />
      <Dialog.Content className="dialog-content remote-model-dialog model-test-progress">
        <div className="dialog-heading">
          <div>
            <Dialog.Title>{report.cancelled ? "模型测试已停止" : pending ? "模型测试进度" : "模型测试完成"}</Dialog.Title>
            <Dialog.Description aria-live="polite">
              已完成 {results.size} / {total}　可用 {results.size - failed}　不可用 {failed}
            </Dialog.Description>
          </div>
          {pending && <ElementButton className="settings-action settings-action--quiet" onClick={onCancel} disabled={cancelling}>
            {cancelling ? "正在取消" : "取消测试"}
          </ElementButton>}
          <DialogCloseButton aria-label={pending ? "隐藏测试进度" : "关闭测试结果"} title={pending ? "隐藏进度，测试继续" : "关闭"} />
        </div>
        <progress aria-label="模型测试进度" value={results.size} max={total} />
        <div className="remote-model-list" ref={setViewport} aria-label="测试模型列表" role="list">
          <div className="remote-model-list__canvas" style={{ height: virtualizer.getTotalSize() }}>
            {virtualizer.getVirtualItems().map(item => {
              const model = models[item.index]!;
              const failure = results.get(model.id);
              const status = failure === undefined ? testing.has(model.id) ? "running" : "waiting" : failure === null ? "success" : "failed";
              return <div className="remote-model-row" key={model.id} role="listitem" data-index={item.index}
                ref={virtualizer.measureElement} style={{ transform: `translateY(${item.start}px)` }}>
                <AiEntityIcon icon={model.icon} kind="model" modelId={model.modelId} providerIcon={model.providerIcon} size={20} />
                <div className="model-test-details">
                  <strong title={model.modelId}>{model.displayName}</strong>
                  <small>{model.providerName} · {model.modelId}</small>
                  {failure && <p>{failure}</p>}
                </div>
                <span data-test-status={status}>
                  {status === "running" ? <><LoaderCircle className="is-spinning" size={14} />测试中</>
                    : status === "success" ? <><CheckCircle2 size={14} />可用</>
                    : status === "failed" ? <><CircleAlert size={14} />不可用</> : report.cancelled ? "未完成" : "等待中"}
                </span>
              </div>;
            })}
          </div>
        </div>
      </Dialog.Content>
    </Dialog.Portal>
  </Dialog.Root>;
}
