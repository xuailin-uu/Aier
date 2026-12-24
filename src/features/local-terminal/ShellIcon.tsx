import { Server } from "lucide-react";
import type { ShellKind, TerminalAssetIconColor } from "../../lib/ipc/bindings";

export function assetIconColor(color?: TerminalAssetIconColor | null) {
  return color ? `var(--decorative-${color})` : undefined;
}

const shellColors: Record<ShellKind, TerminalAssetIconColor> = {
  powerShell7: "blue",
  windowsPowerShell: "blue",
  bash: "green",
  cmd: "purple",
  wslDefault: "amber",
};

type ShellIconProps = {
  remote?: boolean;
  iconColor?: TerminalAssetIconColor | null | undefined;
  kind: ShellKind;
  className?: string;
};

export function ShellIcon({ kind, remote, iconColor, className = "shell-icon" }: ShellIconProps) {
  const style = { color: assetIconColor(iconColor ?? (remote ? "cyan" : shellColors[kind])) };
  if (remote) return <Server className={className} size={15} style={style} aria-hidden="true" />;
  switch (kind) {
    case "powerShell7":
    case "windowsPowerShell":
      return (
        <svg style={style} className={className} viewBox="0 0 16 16" fill="none" aria-hidden="true">
          <rect x="2.25" y="3.25" width="11.5" height="9.5" rx="1.5" stroke="currentColor" strokeWidth="1.5" />
          <path d="m4.5 6 2 2-2 2M8 10h3.25" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" />
        </svg>
      );
    case "bash":
    case "cmd":
      return (
        <svg style={style} className={className} viewBox="0 0 16 16" fill="none" aria-hidden="true">
          <rect x="1.75" y="2.25" width="12.5" height="11.5" rx="1.5" stroke="currentColor" strokeWidth="1.5" />
          <path d="M2.5 5h11M4.25 7.5l1.75 1.5-1.75 1.5M7.75 10.5h3" stroke="currentColor" strokeWidth="1.25" strokeLinecap="round" strokeLinejoin="round" />
          <circle cx="3.75" cy="3.65" r=".5" fill="currentColor" />
          <circle cx="5.5" cy="3.65" r=".5" fill="currentColor" />
        </svg>
      );
    case "wslDefault":
      return (
        <svg style={style} className={className} viewBox="0 0 16 16" fill="none" aria-hidden="true">
          <path d="M5.25 6.25c0-2 1.1-3.5 2.75-3.5s2.75 1.5 2.75 3.5c1.2.9 2 2.3 2 3.75 0 1.8-1.25 3.25-2.75 3.25-.75 0-1.45-.35-2-.95-.55.6-1.25.95-2 .95-1.5 0-2.75-1.45-2.75-3.25 0-1.45.8-2.85 2-3.75Z" stroke="currentColor" strokeWidth="1.25" strokeLinejoin="round" />
          <circle cx="6.75" cy="6" r=".65" fill="currentColor" />
          <circle cx="9.25" cy="6" r=".65" fill="currentColor" />
          <path d="m7 7.35 1-.6 1 .6-1 .65-1-.65ZM5.5 10.75c.7.45 1.55.7 2.5.7s1.8-.25 2.5-.7" stroke="currentColor" strokeWidth="1.1" strokeLinecap="round" strokeLinejoin="round" />
        </svg>
      );
  }
}
