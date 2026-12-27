import { useEffect, useState } from "react";
import { toast } from "sonner";
import { usePageValue, useWorkspaceLease } from "../../lib/workspace-resources";

const path = "/settings/ai/usage";

// The host filters historical calls by display name, including renamed and
// deleted models that have no stable model ID. Persist only a comparison key.
async function modelKey(value: string) {
  const bytes = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(value));
  return Array.from(new Uint8Array(bytes), byte => byte.toString(16).padStart(2, "0")).join("");
}

export function useUsageModelSelection(models: readonly string[] | undefined) {
  const [key, setKey] = usePageValue<string | null>(path, "modelKey", null);
  const [model, setModel] = useState<string | null | undefined>(key ? undefined : null);
  const select = (next: string | null) => {
    setKey(null);
    setModel(next);
  };
  // Missing Web Crypto is not a reason to discard or substitute the filter.
  useWorkspaceLease(path, model != null && !key, "dirty");

  useEffect(() => {
    let active = true;
    if (model != null && !key) {
      void modelKey(model).then(next => { if (active) setKey(next); }).catch(() => {});
    }
    return () => { active = false; };
  }, [key, model, setKey]);

  useEffect(() => {
    if (model !== undefined || !models || !key) return;
    let active = true;
    const find = async () => {
      for (const name of models) {
        if (!active) return;
        if (await modelKey(name) === key) return name;
      }
    };
    void find().then(match => {
      if (!active) return;
      if (match !== undefined) setModel(match);
      else {
        setKey(null);
        setModel(null);
        toast.info("原模型已不在当前筛选范围，已显示全部模型。");
      }
    }).catch(() => {
      if (!active) return;
      toast.error("无法恢复模型筛选，请重新选择模型。");
    });
    return () => { active = false; };
  }, [key, model, models, setKey]);
  return [model, select] as const;
}
