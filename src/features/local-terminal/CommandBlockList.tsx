import { useEffect, useRef, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { Terminal, type ITheme } from "@xterm/xterm";
import {
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  CircleStop,
  Clock3,
  LoaderCircle,
  TriangleAlert,
} from "lucide-react";

import type { CommandBlock } from "../../lib/ipc/bindings";
import { shellLabel } from "./workspace-model";

const stateLabels: Record<CommandBlock["state"], string> = {
  running: "运行中",
  succeeded: "成功",
  failed: "失败",
  interrupted: "已中断",
  completedUnknown: "已完成",
};

const TERMINAL_FONT_FAMILY = '"JetBrains Mono Variable", "Microsoft YaHei UI", ui-monospace, monospace';

function StateIcon({ state }: { state: CommandBlock["state"] }) {
  switch (state) {
    case "running":
      return <LoaderCircle className="is-spinning" size={14} />;
    case "succeeded":
      return <CheckCircle2 size={14} />;
    case "failed":
      return <TriangleAlert size={14} />;
    case "interrupted":
      return <CircleStop size={14} />;
    case "completedUnknown":
      return <CheckCircle2 size={14} />;
  }
}

function formatDuration(duration: number | null): string {
  if (duration === null) return "—";
  if (duration < 1_000) return `${duration} ms`;
  return `${(duration / 1_000).toFixed(duration < 10_000 ? 1 : 0)} s`;
}

function ReadonlyTerminalSnapshot({ snapshot }: { snapshot: string }) {
  const targetRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!targetRef.current) return;
    let disposed = false;
    const terminal = new Terminal({
      allowTransparency: false,
      convertEol: true,
      cursorBlink: false,
      disableStdin: true,
      fontFamily: TERMINAL_FONT_FAMILY,
      fontSize: 12,
      rows: 12,
      scrollback: 5_000,
      theme: terminalTheme(),
    });
    terminal.open(targetRef.current);
    terminal.write(snapshot, () => {
      if (!disposed) terminal.scrollToTop();
    });
    const observer = new MutationObserver(() => {
      terminal.options.theme = terminalTheme();
    });
    observer.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["data-theme"],
    });
    void document.fonts.load('12px "JetBrains Mono Variable"').then(() => {
      if (!disposed) terminal.refresh(0, Math.max(0, terminal.rows - 1));
    });
    return () => {
      disposed = true;
      observer.disconnect();
      terminal.dispose();
    };
  }, [snapshot]);
  return <div className="readonly-terminal" ref={targetRef} />;
}

export function CommandBlockList({
  blocks,
  onLocate,
}: {
  blocks: CommandBlock[];
  onLocate?: (block: CommandBlock) => void;
}) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const initialPositionedRef = useRef(false);
  const [expanded, setExpanded] = useState<Set<string>>(() => new Set());
  const virtualizer = useVirtualizer({
    count: blocks.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: (index) => (expanded.has(blocks[index]?.id ?? "") ? 260 : 62),
    overscan: 6,
    getItemKey: (index) => blocks[index]?.id ?? index,
  });

  useEffect(() => {
    if (blocks.length === 0 || initialPositionedRef.current) return;
    initialPositionedRef.current = true;
    const frame = requestAnimationFrame(() =>
      virtualizer.scrollToIndex(blocks.length - 1, { align: "end" }),
    );
    return () => cancelAnimationFrame(frame);
  }, [blocks.length, virtualizer]);

  if (blocks.length === 0) {
    return <div className="command-block-empty">命令完成后会在这里形成可折叠记录</div>;
  }

  return (
    <div className="command-block-scroll" ref={scrollRef}>
      <div className="command-block-virtual" style={{ height: virtualizer.getTotalSize() }}>
        {virtualizer.getVirtualItems().map((item) => {
          const block = blocks[item.index];
          if (!block) return null;
          const isExpanded = expanded.has(block.id);
          return (
            <article
              className={`command-block command-block--${block.state}`}
              data-index={item.index}
              key={block.id}
              ref={virtualizer.measureElement}
              style={{ transform: `translateY(${item.start}px)` }}
            >
              <button
                className="command-block__summary"
                type="button"
                aria-expanded={isExpanded}
                onClick={() =>
                  setExpanded((current) => {
                    const next = new Set(current);
                    if (next.has(block.id)) next.delete(block.id);
                    else next.add(block.id);
                    return next;
                  })
                }
              >
                {isExpanded ? <ChevronDown size={15} /> : <ChevronRight size={15} />}
                <span className="command-block__state" title={stateLabels[block.state]}>
                  <StateIcon state={block.state} />
                </span>
                <code>{block.command || (block.state === "running" ? "正在运行命令…" : "交互命令")}</code>
                <span className="command-block__duration">
                  <Clock3 size={12} /> {formatDuration(block.durationMs)}
                </span>
              </button>
              {isExpanded && (
                <div className="command-block__details">
                  <dl>
                    <div><dt>Shell</dt><dd>{shellLabel(block.shellKind)}</dd></div>
                    <div><dt>状态</dt><dd>{stateLabels[block.state]}</dd></div>
                    <div><dt>开始</dt><dd>{new Date(block.startedAt).toLocaleString()}</dd></div>
                    {block.exitCode !== null && <div><dt>退出码</dt><dd>{block.exitCode}</dd></div>}
                    <div className="command-block__wide"><dt>cwd</dt><dd>{block.cwd ?? "未知"}</dd></div>
                    <div className="command-block__wide"><dt>请求 ID</dt><dd>{block.requestId}</dd></div>
                  </dl>
                  {block.truncated && <div className="snapshot-truncated">输出快照已按存储上限截断</div>}
                  <div className="command-block__output-label">输出</div>
                  {block.snapshot ? (
                    <ReadonlyTerminalSnapshot snapshot={block.snapshot} />
                  ) : (
                    <div className="empty-compact">此命令没有可用输出快照</div>
                  )}
                  {onLocate && (
                    <button className="button button--quiet" type="button" onClick={() => onLocate(block)}>
                      定位到窗格
                    </button>
                  )}
                </div>
              )}
            </article>
          );
        })}
      </div>
    </div>
  );
}

export function terminalTheme(host: HTMLElement = document.documentElement): ITheme {
  // The local workspace scopes its canvas separately from embedded terminals.
  const styles = getComputedStyle(host);
  const token = (name: string) => styles.getPropertyValue(name).trim();
  const background = token("--terminal-background");
  return {
    background,
    // xterm defaults this to #ffffff and repaints the 1px ruler edge on every
    // decoration pass, which reads as a white line beside the pane divider.
    overviewRulerBorder: background,
    foreground: token("--terminal-foreground"),
    cursor: token("--terminal-cursor"),
    selectionBackground: token("--terminal-selection"),
    black: token("--terminal-black"),
    red: token("--terminal-red"),
    green: token("--terminal-green"),
    yellow: token("--terminal-yellow"),
    blue: token("--terminal-blue"),
    magenta: token("--terminal-magenta"),
    cyan: token("--terminal-cyan"),
    white: token("--terminal-white"),
  };
}
