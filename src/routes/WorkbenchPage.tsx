import { Clock3, Command, ShieldCheck, Wrench } from "lucide-react";

const overviewItems = [
  {
    title: "常用工具",
    description: "从左侧功能区进入 AI、终端与系统工具。",
    icon: Wrench,
  },
  {
    title: "本机作用域",
    description: "所有能力围绕当前计算机组织，不依赖工作区。",
    icon: ShieldCheck,
  },
  {
    title: "快捷操作",
    description: "后续可通过命令面板快速定位和执行工具。",
    icon: Command,
  },
] as const;

export function WorkbenchPage() {
  return (
    <div className="page">
      <section className="welcome-panel" aria-labelledby="welcome-title">
        <div>
          <span className="panel-icon" aria-hidden="true">
            <Wrench size={18} />
          </span>
          <h2 id="welcome-title">欢迎使用开发者工具箱</h2>
          <p>主界面结构已经搭建完成，具体工具会按功能切片逐步接入。</p>
        </div>
        <div className="welcome-panel__meta">
          <Clock3 size={15} aria-hidden="true" />
          <span>当前会话</span>
        </div>
      </section>

      <section className="overview-grid" aria-label="工作台概览">
        {overviewItems.map((item) => (
          <article className="overview-card" key={item.title}>
            <item.icon size={18} aria-hidden="true" />
            <div>
              <h2>{item.title}</h2>
              <p>{item.description}</p>
            </div>
          </article>
        ))}
      </section>
    </div>
  );
}
