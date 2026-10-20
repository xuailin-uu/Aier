import Skeleton from "antd/es/skeleton";
import { ElementCard as Card } from "../../components/ui";

export const knowledgeSkeletonTheme = { components: { Skeleton: { gradientFromColor: "var(--muted)", gradientToColor: "var(--border-subtle)" } } };
export function KnowledgeCardSkeletons() {
  return <div className="knowledge-grid knowledge-card-skeletons" role="status"><span className="sr-only">正在加载知识库…</span>{Array.from({ length: 6 }, (_, index) => <div key={index} aria-hidden="true"><Card className="knowledge-card knowledge-card-skeleton" bodyStyle={{ padding: 0 }}><div className="knowledge-card-skeleton-cover"><Skeleton.Avatar active shape="square" size="small" /><Skeleton.Input active block size="small" style={{ width: "65%" }} /><Skeleton.Input active block size="small" style={{ width: "85%" }} /><Skeleton.Input active block size="small" style={{ width: "50%" }} /></div></Card></div>)}</div>;
}
