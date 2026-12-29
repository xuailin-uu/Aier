import { isTauri } from "@tauri-apps/api/core";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { CircleArrowDown } from "lucide-react";
import { createContext, lazy, Suspense, useCallback, useEffect, useRef, useState } from "react";
import { commands, events } from "../../lib/ipc/bindings";
import "./release-updates.css";

const ReleaseUpdateDialog = lazy(() => import("./ReleaseUpdateDialog"));
export const releaseStatusKey = ["release-update-status"] as const;

export function releaseData<T>(result: { status: "ok"; data: T } | { status: "error"; error: unknown }): T {
  if (result.status === "error") throw result.error;
  return result.data;
}

export function releaseError(error: unknown): string {
  if (error && typeof error === "object" && "message" in error && typeof error.message === "string") {
    return error.message;
  }
  return "暂时无法完成更新操作，请重试。";
}

export function useReleaseUpdates() {
  const desktop = isTauri();
  const queryClient = useQueryClient();
  const [open, setOpen] = useState<"update" | "history" | null>(null);
  const trigger = useRef<HTMLButtonElement | null>(null);
  const checkInFlight = useRef(false);
  const status = useQuery({
    queryKey: releaseStatusKey,
    queryFn: async () => releaseData(await commands.getReleaseUpdateStatus()),
    enabled: desktop,
    staleTime: Infinity,
    retry: false,
  });
  const check = useMutation({
    mutationFn: async () => releaseData(await commands.checkReleaseUpdate()),
    onSuccess: (value) => queryClient.setQueryData(releaseStatusKey, value),
    onSettled: () => { checkInFlight.current = false; },
  });
  const runCheck = check.mutate;
  const checkNow = useCallback(() => {
    if (!desktop || checkInFlight.current) return;
    checkInFlight.current = true;
    runCheck();
  }, [desktop, runCheck]);
  useEffect(() => {
    if (!desktop) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void events.releaseUpdateChanged.listen(({ payload }) => {
      if (disposed) return;
      if (payload.openPanel) {
        setOpen("update");
        checkNow();
      } else {
        void queryClient.invalidateQueries({ queryKey: releaseStatusKey });
      }
    }).then((unsubscribe) => {
      if (disposed) unsubscribe();
      else {
        unlisten = unsubscribe;
        void queryClient.invalidateQueries({ queryKey: releaseStatusKey });
      }
    }).catch(() => undefined);
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [checkNow, desktop, queryClient]);

  const candidate = status.data?.available;
  const label = candidate ? `Aier ${candidate.version} 可更新` : "检查更新";
  const panel = open ? (
    <Suspense fallback={null}>
      <ReleaseUpdateDialog
        key={open}
        initialSection={open}
        status={status.data}
        checkError={check.error ?? status.error}
        checking={check.isPending || (desktop && status.isPending)}
        checked={check.isSuccess}
        onCheck={checkNow}
        onClose={() => { setOpen(null); }}
        restoreFocus={() => {
          const current = trigger.current;
          if (current?.isConnected) current.focus();
          else document.querySelector<HTMLButtonElement>(".home-sidebar__footer-menu-trigger")?.focus();
        }}
      />
    </Suspense>
  ) : null;

  return {
    desktop,
    status: status.data,
    statusError: status.error,
    label,
    available: Boolean(candidate),
    panel,
    show: (button: HTMLButtonElement, section: "update" | "history" = "update") => {
      trigger.current = button;
      setOpen(section);
      if (section === "update") checkNow();
      else if (!checkInFlight.current) check.reset();
    },
  };
}

export const ReleaseUpdateContext = createContext<Pick<ReturnType<typeof useReleaseUpdates>,
  "desktop" | "status" | "statusError" | "show"> | null>(null);

type UpdateControlProps = Pick<ReturnType<typeof useReleaseUpdates>, "label" | "available" | "show"> & {
  className: string;
};

export function ReleaseUpdateControl({ label, available, className, show }: UpdateControlProps) {
  if (!available) return null;
  return (
    <button type="button" className={`release-update-trigger ${className}`}
      aria-label={label} title={label} aria-haspopup="dialog"
      data-update-available={available || undefined}
      onClick={(event) => show(event.currentTarget)}>
      <CircleArrowDown size={16} aria-hidden="true" />
    </button>
  );
}
