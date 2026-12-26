import Avatar from "boring-avatars";
import type { CSSProperties } from "react";

const subagentColorTokens = Array.from({ length: 5 }, (_, index) => `--ai-chat-subagent-avatar-color-${index + 1}`);
const subagentColors = subagentColorTokens.map(token => `var(${token})`);

function subagentAvatarStyle(id: string): CSSProperties | undefined {
  // The runtime derives this stable ID from the random task UUID. Each color uses six different hex digits.
  const seed = /^subagent:([\da-f]{64})$/i.exec(id)?.[1];
  if (!seed) return undefined;
  return Object.fromEntries(subagentColorTokens.map((token, index) => [
    token, "#" + seed.slice(index * 6, (index + 1) * 6),
  ])) as CSSProperties;
}
export function SubagentAvatar({ id, size = "var(--ai-chat-activity-icon-size)", className = "ai-chat-agent-tool__avatar" }: {
  id: string;
  size?: number | string;
  className?: string;
}) {
  return (
    <Avatar
      name={id}
      variant="marble"
      colors={subagentColors}
      style={subagentAvatarStyle(id)}
      aria-hidden="true"
      size={size}
      className={className}
    />
  );
}
