// Adapted from shadcn/ui's MIT-licensed Table component.
import type { ComponentProps } from "react";
import { cn } from "../../lib/cn";
import "./table.css";

type TableProps = ComponentProps<"table"> & {
  variant?: "default" | "list";
  stickyHeader?: boolean;
};

export function Table({ className, variant, stickyHeader = variant === "list", ...props }: TableProps) {
  return <table data-slot="table" className={cn(
    "w-full caption-bottom text-sm",
    variant === "list" && "ui-list-table",
    stickyHeader && "ui-table-sticky",
    className,
  )} {...props} />;
}
export function TableHeader({ className, ...props }: ComponentProps<"thead">) {
  return <thead data-slot="table-header" className={cn("[&_tr]:border-b", className)} {...props} />;
}
export function TableBody({ className, ...props }: ComponentProps<"tbody">) {
  return <tbody data-slot="table-body" className={className} {...props} />;
}
export function TableRow({ className, ...props }: ComponentProps<"tr">) {
  return <tr data-slot="table-row" className={cn("border-b transition-colors hover:bg-[var(--table-row-hover)] data-[state=selected]:bg-[var(--table-row-selected)] data-[state=selected]:hover:bg-[var(--table-row-selected)]", className)} {...props} />;
}
export function TableHead({ className, ...props }: ComponentProps<"th">) {
  return <th data-slot="table-head" className={cn("h-10 px-2 text-left align-middle font-medium whitespace-nowrap", className)} {...props} />;
}
export function TableCell({ className, ...props }: ComponentProps<"td">) {
  return <td data-slot="table-cell" className={cn("p-2 align-middle whitespace-nowrap", className)} {...props} />;
}
