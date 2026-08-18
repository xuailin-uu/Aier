import {
  Activity,
  Cable,
  FileText,
  Image,
  MessageSquare,
  Server,
  Terminal,
  Wrench,
  type LucideIcon,
} from "lucide-react";

type RouteKey =
  | "ai-chat"
  | "ai-image"
  | "prompt"
  | "local-terminal"
  | "ssh"
  | "ports"
  | "processes";

type PlaceholderPageProps = {
  routeKey: RouteKey;
};

type PageMeta = {
  icon: LucideIcon;
  title: string;
};

const pageMeta: Record<RouteKey, PageMeta> = {
  "ai-chat": {
    title: "AI 对话",
    icon: MessageSquare,
  },
  "ai-image": {
    title: "AI 生图",
    icon: Image,
  },
  prompt: {
    title: "Prompt",
    icon: FileText,
  },
  "local-terminal": {
    title: "本地终端",
    icon: Terminal,
  },
  ssh: {
    title: "SSH",
    icon: Server,
  },
  ports: {
    title: "端口",
    icon: Cable,
  },
  processes: {
    title: "进程",
    icon: Activity,
  },
};

export function PlaceholderPage({ routeKey }: PlaceholderPageProps) {
  const meta = pageMeta[routeKey];

  return (
    <div className="page">
      <section className="empty-panel" aria-labelledby="empty-title">
        <span className="empty-panel__icon" aria-hidden="true">
          <meta.icon size={22} />
        </span>
        <h2 id="empty-title">{meta.title}界面已预留</h2>
        <p>当前版本先完成应用外壳与导航结构，功能将在后续切片中接入。</p>
        <span className="empty-panel__badge">
          <Wrench size={13} aria-hidden="true" />
          待开发
        </span>
      </section>
    </div>
  );
}
