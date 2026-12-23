import { Search } from "lucide-react";
import type {
  AiIcon,
  TranslationProviderKind,
  VectorDatabaseEngine,
  WebSearchProviderKind,
} from "../../lib/ipc/bindings";
import { AiEntityIcon } from "./AiEntityIcon";

type Service = TranslationProviderKind | VectorDatabaseEngine | WebSearchProviderKind |
  "firecrawl" | "markItDown" | "minerU";

// Keep brand assets local. Settings must remain usable before any service is connected.
const icons = {
  postgresql: { source: "url", value: "/database-icons/postgresql.svg" },
  qdrant: { source: "url", value: "/settings-icons/qdrant.svg" },
  milvus: { source: "url", value: "/settings-icons/milvus.svg" },
  weaviate: { source: "url", value: "/settings-icons/weaviate.ico" },
  elasticsearch: { source: "url", value: "/settings-icons/elasticsearch.svg" },
  markItDown: { source: "lobe", value: "Microsoft" },
  minerU: { source: "url", value: "/settings-icons/mineru.png" },
  tavily: { source: "lobe", value: "Tavily" },
  serpApi: { source: "url", value: "/settings-icons/serpapi.svg" },
  exa: { source: "lobe", value: "Exa" },
  firecrawl: { source: "lobe", value: "Firecrawl" },
  tencent: { source: "lobe", value: "TencentCloud" },
  baidu: { source: "lobe", value: "Baidu" },
  youdao: { source: "url", value: "/settings-icons/youdao.png" },
  aliyun: { source: "lobe", value: "AlibabaCloud" },
} satisfies Record<Exclude<Service, "duckDuckGo">, AiIcon>;

export function SettingsServiceIcon({ service, size = 24 }: { service: Service; size?: number }) {
  return (
    <span className="settings-service-icon" data-service={service} aria-hidden="true">
      {service === "duckDuckGo"
        ? <Search className="ai-entity-icon ai-entity-icon--fallback" size={size} />
        : <AiEntityIcon icon={icons[service]} kind="provider" size={size} />}
    </span>
  );
}
