import { useEffect, useState } from "react";
import { Shimmer } from "../../components/ai-elements";
import { Blocks } from "lucide-react";
import type { AgentActivityIconName } from "./agent-execution-model";
import "./agent-activity.css";

const sprites = new Set<AgentActivityIconName>(["memory", "web-search", "code-thinking", "code-searching", "image-generation", "image-scanning"]);

export function AgentActivityIcon({ name, playing = false, pulse }: {
  name: AgentActivityIconName; playing?: boolean; pulse?: string | undefined;
}) {
  const [held, setHeld] = useState(false);
  const [lastPulse, setLastPulse] = useState<string>();
  // Keep the visual alive through a fast terminal event without delaying its receipt.
  if (pulse && lastPulse !== pulse) {
    setLastPulse(pulse);
    setHeld(true);
  }
  useEffect(() => {
    if (!lastPulse) return;
    const timer = window.setTimeout(() => setHeld(false), 1000);
    return () => window.clearTimeout(timer);
  }, [lastPulse]);
  if ((held || playing) && name !== "search-files" && !sprites.has(name)) {
    name = ["read-file", "list-files", "read-skill"].includes(name) ? "code-searching" : "code-thinking";
  }
  if (name === "mcp") return <Blocks aria-hidden="true" className="ai-chat-agent-stage__kind" size={14} />;
  return <span aria-hidden="true" className="ai-chat-activity-icon" data-icon={name}
    data-sprite={sprites.has(name) || undefined} data-playing={playing || held} />;
}

export function ImageScanningStatus() {
  return <span className="ai-chat-agent-current-stage" role="status">
    <AgentActivityIcon name="image-scanning" playing />
    <Shimmer as="span" className="ai-chat-thinking">正在理解图片</Shimmer>
  </span>;
}
