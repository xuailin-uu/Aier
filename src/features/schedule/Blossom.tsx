import { useLayoutEffect, useRef, useState } from 'react';
import { Palette } from 'lucide-react';
import { BlossomColorPicker, hexToHsl, lightnessToSliderValue } from '@dayflow/blossom-color-picker';
import '@dayflow/blossom-color-picker/styles.css';
import { colors, colorNames } from './model';

type Anchor = { x: number; y: number };
type Props = {
  anchor: Anchor;
  color: string;
  onPick: (hex: string) => void;
  close: () => void;
  action?: { label: string; run: () => void };
};

// Resolve project OKLCH tokens to sRGB only for initialization. Opening a picker
// must never replace an inherited or theme-dependent color in storage.
function initialColor(host: HTMLElement) {
  const canvas = document.createElement('canvas');
  canvas.width = canvas.height = 1;
  const ctx = canvas.getContext('2d')!;
  ctx.fillStyle = getComputedStyle(host).color;
  ctx.fillRect(0, 0, 1, 1);
  const rgb = ctx.getImageData(0, 0, 1, 1).data;
  const hex =
    '#' +
    Array.from(rgb.slice(0, 3))
      .map((n) => n.toString(16).padStart(2, '0'))
      .join('');
  const { h, s, l } = hexToHsl(hex);
  return {
    hue: h,
    originalSaturation: s,
    lightness: l,
    saturation: lightnessToSliderValue(l),
    alpha: 100,
    layer: l > 78 ? ('inner' as const) : ('outer' as const),
  };
}

// The top layer keeps the DayFlow widget above scroll containers and inside
// the active modal dialog's focus scope. Keep one instance for a whole gesture.
export function Blossom({ anchor, color, onPick, close, action }: Props) {
  const panel = useRef<HTMLDivElement>(null),
    host = useRef<HTMLDivElement>(null);
  const callbacks = useRef({ onPick, close });
  useLayoutEffect(() => {
    callbacks.current = { onPick, close };
  });
  useLayoutEffect(() => {
    const el = panel.current!,
      mount = host.current!;
    el.showPopover();
    const widget = new BlossomColorPicker(mount, {
      defaultValue: initialColor(mount),
      coreSize: 44,
      petalSize: 38,
      sliderPosition: 'right',
      adaptivePositioning: false,
      showShadeSlider: true,
      sliderOffset: 30,
      sliderWidth: 15,
      circularBarWidth: 15,
      animationDuration: matchMedia('(prefers-reduced-motion: reduce)').matches ? 0 : 180,
      onChangeComplete: (c) => callbacks.current.onPick(c.hex),
      onCollapse: () => callbacks.current.close(),
    });
    widget.expand();
    const trigger = mount.querySelector('.bcp-trigger-btn');
    trigger?.setAttribute('aria-label', '展开选色器');
    mount.querySelector('.bcp-core:not(.bcp-trigger-btn)')?.setAttribute('aria-label', '收起选色器');
    mount.querySelector('[role=slider]')?.setAttribute('aria-label', '颜色明暗');
    mount.querySelector<HTMLElement>('.bcp-petal[tabindex="0"]')?.focus({ preventScroll: true });
    return () => {
      widget.destroy();
      if (el.matches(':popover-open')) el.hidePopover();
    };
  }, [anchor]);
  return (
    <div
      ref={panel}
      className="flowerPanel"
      popover="auto"
      role="group"
      aria-label="花瓣选色器"
      style={{
        left: 'clamp(6px,' + (anchor.x - 107) + 'px, 100vw - 265px)',
        top: 'clamp(6px,' + (anchor.y - 107) + 'px, 100dvh - 263px)',
      }}
      onToggle={(e) => {
        if (e.newState === 'closed') close();
      }}
      onClick={(e) => e.stopPropagation()}
      onContextMenu={(e) => e.preventDefault()}
    >
      <div className="flowerMount" ref={host} style={{ color }} />
      {action && (
        <button
          type="button"
          className="flowerAction"
          onPointerDown={(e) => e.stopPropagation()}
          onClick={() => {
            close();
            action.run();
          }}
        >
          {action.label}
        </button>
      )}
    </div>
  );
}

export function ColorChoices({
  value,
  inherited,
  onPick,
}: {
  value: string;
  inherited?: string | undefined;
  onPick: (c: string) => void;
}) {
  const [anchor, show] = useState<Anchor>();
  const current = value || inherited || colors[0]!;
  const custom = !!value && !colors.includes(value);
  return (
    <div className="colorChoices">
      <div className="swatches">
        {colors.map((c, i) => (
          <button
            type="button"
            title={(inherited ? '卡片颜色 ' : '分组颜色 ') + colorNames[i]}
            key={c}
            style={{ background: c }}
            aria-pressed={value === c}
            onClick={() => onPick(c)}
          />
        ))}
      </div>
      <button
        type="button"
        className="moreColors"
        title="花瓣选色器"
        aria-label="花瓣选色器"
        aria-expanded={!!anchor}
        onClick={(e) => {
          const r = e.currentTarget.getBoundingClientRect();
          show({ x: r.left + r.width / 2, y: r.top + r.height / 2 });
        }}
      >
        {custom ? <i style={{ background: current }} /> : <Palette size={15} />}{' '}
        {custom ? current.toUpperCase() : '更多颜色'}
      </button>
      {anchor && <Blossom anchor={anchor} color={current} close={() => show(undefined)} onPick={onPick} />}
    </div>
  );
}
