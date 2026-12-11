import { A2uiSurface, type ReactCatalogComponent } from "@a2ui/react";
import { MessageProcessor, STRICT_VALIDATION, type ActionListener, type Catalog, type SurfaceModel } from "@a2ui/web_core";
import { CreateSurfaceMessageSchema } from "@a2ui/web_core/v1_0";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { ReplySurface } from "../../lib/ipc/bindings";

export function AgentSurfaceView({ message, catalog, onAction }: {
  message: ReplySurface;
  catalog: Catalog<ReactCatalogComponent>;
  onAction?: ActionListener;
}) {
  const [surface, setSurface] = useState<SurfaceModel<ReactCatalogComponent> | null>();
  const actionRef = useRef(onAction);
  useLayoutEffect(() => {
    actionRef.current = onAction;
  }, [onAction]);

  useEffect(() => {
    const processor = new MessageProcessor([catalog], action => actionRef.current?.(action),
      { validationConfig: STRICT_VALIDATION });
    try {
      const payload = CreateSurfaceMessageSchema.parse(message);
      processor.processMessages(payload);
      setSurface(processor.getSurfaces().get(payload.createSurface.surfaceId) ?? null);
    } catch {
      setSurface(null);
    }
    return () => processor.dispose();
  }, [catalog, message]);

  if (surface === null) return <p role="status">回复组件无法显示</p>;
  return surface ? <A2uiSurface surface={surface} /> : null;
}
