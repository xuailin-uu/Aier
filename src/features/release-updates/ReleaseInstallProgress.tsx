import { LoaderCircle } from "lucide-react";
import { Progress } from "radix-ui";
import type { ReleaseUpdateProgress } from "../../lib/ipc/bindings";

function formatSize(bytes: number) {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 ** 2) return `${(bytes / 1024).toFixed(1)} KiB`;
  return `${(bytes / 1024 ** 2).toFixed(1)} MiB`;
}

const phases = {
  downloading: "正在下载安装包",
  verifying: "正在校验安装包…",
  preparingInstall: "正在准备安装并重启…",
} satisfies Record<ReleaseUpdateProgress["phase"], string>;

export function ReleaseInstallProgress({ progress }: { progress: ReleaseUpdateProgress | null }) {
  const download = progress?.phase === "downloading" ? progress : null;
  const percent = download ? Math.floor(download.downloaded * 100 / download.total) : null;
  const sizes = download ? `${formatSize(download.downloaded)} / ${formatSize(download.total)}` : null;
  return (
    <div className="release-update-feedback">
      <div className="release-update-summary">
        <span className="release-update-label" role="status">
          {!download && <LoaderCircle className="is-spinning" size={15} aria-hidden="true" />}
          {progress ? phases[progress.phase] : "正在准备下载…"}
        </span>
        {percent !== null && (
          <span className="release-update-amount">
            {sizes} <strong>{percent}%</strong>
          </span>
        )}
      </div>
      {(!progress || download) && (
        <Progress.Root className="release-update-progress" aria-label="安装包下载进度"
          value={percent} getValueLabel={value => `${value}%，${sizes}`}>
          <Progress.Indicator style={percent === null ? undefined : { width: `${percent}%` }} />
        </Progress.Root>
      )}
    </div>
  );
}
