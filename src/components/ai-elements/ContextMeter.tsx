// Adapted from Bencho's Context meter. Copyright (c) 2026 Lorenzo Cabra, MIT.
import { ChartNoAxesColumn, Grid2X2 } from "lucide-react";
import { AnimatePresence, motion } from "motion/react";
import { useMemo, useState, useSyncExternalStore, type CSSProperties, type ReactNode } from "react";
import "./context-meter.css";
import type { ContextTokenBreakdown } from "../../lib/ipc/bindings";

type Kind = keyof ContextTokenBreakdown | "input" | "output" | "retained" | "room";
type Band = { kind: Kind; name: string; tokens: number };

export interface ContextMeterData {
  breakdown?: ContextTokenBreakdown | null | undefined;
  inputTokens?: number | null | undefined;
  outputTokens?: number | null | undefined;
  retained?: boolean | undefined;
  usedTokens: number | null;
  maxTokens?: number | null | undefined;
}

const categories = [
  ["chat", "Chat 对话"], ["files", "Files 文件"], ["tools", "Tools 工具定义"],
  ["system", "System 系统提示"], ["memory", "Memory 记忆"],
] as const;

export function meterTotal({ breakdown, usedTokens, outputTokens, retained }: ContextMeterData) {
  return breakdown ? categories.reduce((total, [kind]) => total + breakdown[kind], retained ? 0 : outputTokens ?? 0) : usedTokens;
}

const countFormat = new Intl.NumberFormat("en-US", { notation: "compact", maximumFractionDigits: 1 });
const percentFormat = new Intl.NumberFormat("zh-CN", { style: "percent", maximumFractionDigits: 1 });
const validCount = (value: number | null | undefined): value is number =>
  typeof value === "number" && Number.isFinite(value) && value >= 0;

const reducedMotionQuery = "(prefers-reduced-motion: reduce)";
function subscribeMotionPreference(listener: () => void) {
  const media = window.matchMedia(reducedMotionQuery);
  media.addEventListener("change", listener);
  return () => media.removeEventListener("change", listener);
}
const readReducedMotion = () => window.matchMedia(reducedMotionQuery).matches;

/* EVERY DOT IS AN INDEX. A dot never moves: compacting changes which kind
   each index belongs to, and the colour change is the animation. At 200K
   each dot is 1K. Other windows use the same 20 × 10 field. */
const dotCount = 200;
function ownersFor(bands: Band[], limit: number): Kind[] {
  const owners: Kind[] = [];
  let end = 0;
  for (const band of bands) {
    end += band.tokens;
    const boundary = Math.min(dotCount, Math.round(end / limit * dotCount));
    while (owners.length < boundary) owners.push(band.kind);
  }
  return owners;
}

function Roll({ value, reduced }: { value: number; reduced: boolean }) {
  const [last, setLast] = useState({ value, up: true });
  if (last.value !== value) setLast({ value, up: value > last.value });
  const text = countFormat.format(value);
  if (reduced) return <>{text}</>;
  /* The figure pops in: a digit that changes rises a hair out of a 2px
     blur and lands a touch past its mark, left to right 70ms apart.
     Places counted from the right, so a new leading digit does not
     shift the keys of the ones already there. */
  return (
    <>
      <span className="sr-only">{text}</span>
      <span className="ctx-roll" aria-hidden="true">
        {[...text].map((c, i) => {
          const place = text.length - 1 - i;
          if (!/[0-9]/.test(c)) return <span key={`s${place}`} className="ctx-sym">{c}</span>;
          return (
            <span key={`p${place}`} className="ctx-wheel">
              <AnimatePresence initial={false} mode="popLayout">
                <motion.span key={c} className="ctx-digit"
                  initial={{ y: last.up ? "0.18em" : "-0.18em", opacity: 0, filter: "blur(2px)" }}
                  animate={{ y: "0em", opacity: 1, filter: "blur(0px)" }}
                  exit={{ opacity: 0, filter: "blur(2px)", transition: { duration: 0.16 } }}
                  transition={{ duration: 0.5, ease: [0.34, 1.45, 0.64, 1], delay: i * 0.07 }}>
                  {c}
                </motion.span>
              </AnimatePresence>
            </span>
          );
        })}
      </span>
    </>
  );
}

function DotField({ owners, active, onPoint }: {
  owners: Kind[];
  active: Kind | null;
  onPoint: (kind: Kind | null) => void;
}) {
  const [frame, setFrame] = useState({ current: owners, previous: owners, revision: 0 });
  if (frame.current !== owners) {
    setFrame({ current: owners, previous: frame.current, revision: frame.revision + 1 });
  }
  const first = owners.findIndex((kind, i) => kind !== frame.previous[i]);
  let last = owners.length - 1;
  while (last > first && owners[last] === frame.previous[last]) last--;
  return (
    <div className="ctx-grid" aria-hidden="true" onPointerLeave={() => onPoint(null)}>
      {owners.map((kind, i) => {
        const was = frame.previous[i];
        const changed = kind !== was;
        /* The whole ripple fits inside the squeeze: every dot that changes
           has started by 220ms. Only changed indices replay the swap. */
        const ripple = changed ? {
          "--ctx-delay": `${1 + Math.round((i - first) / (last - first || 1) * 220)}ms`,
          "--ctx-was": `var(--ctx-${was})`,
        } as CSSProperties : undefined;
        return <i key={changed ? `${i}-${frame.revision}` : i} data-kind={kind}
          data-swap={changed ? (kind === "room" ? "drain" : "fill") : undefined}
          data-dim={active !== null && kind !== active || undefined}
          style={ripple} onPointerEnter={() => onPoint(kind)} />;
      })}
    </div>
  );
}

export function ContextMeter({ usedTokens, maxTokens, inputTokens, outputTokens, retained, breakdown, action }:
  ContextMeterData & { action?: ReactNode }) {
  const [view, setView] = useState<"bar" | "field">("bar");
  const [pointed, setPointed] = useState<Kind | null>(null);
  const [focused, setFocused] = useState<Kind | null>(null);
  const reduced = useSyncExternalStore(subscribeMotionPreference, readReducedMotion, () => true);
  const limit = validCount(maxTokens) && maxTokens > 0 ? maxTokens : null;
  const total = meterTotal({ breakdown, usedTokens, outputTokens, retained });
  const used = validCount(total) ? total : null;
  const [previous, setPrevious] = useState({ used, retained, wave: 0 });
  if (used !== previous.used || retained !== previous.retained) {
    const compressed = retained && used !== null && previous.used !== null && used < previous.used;
    setPrevious({ used, retained, wave: compressed ? previous.wave % 2 + 1 : 0 });
  }
  const bands = useMemo(() => {
    const result: Band[] = [];
    if (used === null) return result;
    /* Fixed order, so compacting shrinks the bands in place rather than
       reshuffling them. A summary request's bill is separate from the
       estimated context retained for the next turn. */
    if (breakdown) {
      for (const [kind, name] of categories) {
        const reply = kind === "chat" && !retained ? outputTokens ?? 0 : 0;
        result.push({ kind, name, tokens: breakdown[kind] + reply });
      }
    } else if (retained) {
      result.push({ kind: "retained", name: "压缩后估算", tokens: used });
    } else {
      if (validCount(inputTokens)) result.push({ kind: "input", name: "输入", tokens: inputTokens });
      if (validCount(outputTokens)) result.push({ kind: "output", name: "输出", tokens: outputTokens });
    }
    if (limit !== null) result.push({ kind: "room", name: "剩余", tokens: Math.max(0, limit - used) });
    return result;
  }, [used, retained, inputTokens, outputTokens, limit, breakdown]);
  const scale = limit === null ? 0 : Math.max(limit, used ?? 0);
  const owners = useMemo(() => scale && used !== null && view === "field" ? ownersFor(bands, scale) : [], [bands, scale, used, view]);
  const activeBand = bands.find(band => band.kind === (pointed ?? focused));
  const active = activeBand?.kind ?? null;
  const number = activeBand?.tokens ?? used;
  const visibleBands = bands.filter(band => band.tokens > 0);
  const switchLabel = view === "bar" ? "切换为点阵图" : "切换为堆叠条";

  return (
    <section className="context-meter" data-wave={previous.wave || undefined}
      aria-label="上下文窗口用量" onPointerLeave={() => setPointed(null)}>
      <header className="ctx-head">
        <h3>上下文窗口</h3>
        <div className="ctx-actions">
          {limit !== null && used !== null && (
            <button type="button" className="ctx-view" aria-label={switchLabel} title={switchLabel}
              onClick={() => { setPointed(null); setView(view === "bar" ? "field" : "bar"); }}>
              {view === "bar" ? <Grid2X2 size={14} /> : <ChartNoAxesColumn size={14} />}
            </button>
          )}
          {action}
        </div>
      </header>
      <div className="ctx-figure" aria-live="polite" aria-atomic="true">
        <strong className="ctx-num">{number === null ? "—" : <Roll value={number} reduced={reduced} />}</strong>
        <span className="ctx-of">{activeBand?.name ?? (limit === null ? "窗口上限未知" : `/ ${countFormat.format(limit)} Tokens`)}</span>
        {limit !== null && number !== null && <span className="ctx-percent">{percentFormat.format(number / limit)}</span>}
      </div>
      {used === null ? <p className="ctx-empty">暂无用量数据</p> : limit !== null && (
        view === "bar" ? (
          /* The bar is one rounded shape cut into pieces: round at its two
             ends, nearly square where two pieces meet. The widths are real
             flex-grow transitions so the corners stay true every frame. */
          <div className="ctx-bar" aria-hidden="true" onPointerLeave={() => setPointed(null)}>
            {visibleBands.map(band => (
              <i key={band.kind} data-kind={band.kind} style={{ flexGrow: band.tokens }}
                data-dim={active !== null && active !== band.kind || undefined}
                onPointerEnter={() => setPointed(band.kind)} />
            ))}
          </div>
        ) : <DotField owners={owners} active={active} onPoint={setPointed} />
      )}
      {bands.length > 0 && <div className="ctx-chips" onPointerLeave={() => setPointed(null)}>
        {bands.map(band => (
          <button type="button" key={band.kind} className="ctx-chip" data-on={active === band.kind || undefined}
            aria-label={`${band.name}，${band.tokens.toLocaleString("zh-CN")} Tokens`}
            onPointerEnter={() => setPointed(band.kind)} onFocus={() => { setPointed(null); setFocused(band.kind); }}
            onClick={() => setFocused(band.kind)} onBlur={() => setFocused(null)}>
            <i className="ctx-swatch" aria-hidden="true" data-kind={band.kind} />{band.name}
          </button>
        ))}
      </div>}
      {breakdown ? <p className="ctx-note">{retained ? "压缩后的摘要与保留对话估算" : "按请求内容估算，Chat 含本轮输出。"}
        {!retained && <span title="输入和输出优先采用供应商回执；普通聊天缺少回执时使用本地估算。">
          本轮输入 {validCount(inputTokens) ? countFormat.format(inputTokens) : "—"} · 输出 {validCount(outputTokens) ? countFormat.format(outputTokens) : "—"}
        </span>}
      </p> : used !== null && <p className="ctx-note">此记录仅有汇总用量</p>}
    </section>
  );
}
