import { ChevronRight } from "lucide-react";
import type { ComponentProps } from "react";
import { cn } from "../../lib/cn";
import "./path-breadcrumbs.css";

// Shared extraction of the file manager's scrollable path navigation.
export function PathBreadcrumbs({ className, ...props }: ComponentProps<"nav">) {
  return <nav className={cn("path-breadcrumbs", className)} {...props} />;
}
export function PathBreadcrumb({ separator = false, children, className, ...props }: ComponentProps<"span"> & { separator?: boolean }) {
  return <span className={cn("path-breadcrumb", className)} {...props}>{separator && <ChevronRight size={13} aria-hidden="true" />}{children}</span>;
}
