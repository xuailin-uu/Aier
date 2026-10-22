import { useEffect, useRef } from "react";
import { toast } from "sonner";

// Errors remain available to the owning form without inserting an extra layout row.
export function useDatabaseNotice(message: string, severity: "error" | "warning" | "success" = "error") {
  const last = useRef("");
  useEffect(() => {
    if (message && last.current !== message) toast[severity](message);
    last.current = message;
  }, [message, severity]);
}
