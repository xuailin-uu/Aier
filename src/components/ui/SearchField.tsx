import { Search, X } from "lucide-react";
import { useRef, type ComponentPropsWithoutRef, type RefObject } from "react";

import { cn } from "../../lib/cn";

type SearchFieldProps = Omit<ComponentPropsWithoutRef<"input">, "children" | "value" | "onChange" | "defaultValue"> & {
  value: string;
  onValueChange: (value: string) => void;
  inputRef?: RefObject<HTMLInputElement | null>;
  clearLabel?: string;
  onClear?: () => void;
};

export function SearchField({ className, inputRef, clearLabel = "清空搜索", onValueChange, onClear, ...input }: SearchFieldProps) {
  const localRef = useRef<HTMLInputElement>(null);
  const ref = inputRef ?? localRef;
  return (
    <div className={cn("search-field", className)}>
      <Search size={16} aria-hidden="true" />
      <input {...input} ref={ref} onChange={event => onValueChange(event.currentTarget.value)} />
      {input.value && !input.readOnly && (
        <button
          className="icon-button feature-sidebar-search__clear"
          type="button"
          aria-label={clearLabel}
          title={clearLabel}
          disabled={input.disabled}
          onClick={() => {
            if (onClear) onClear();
            else onValueChange("");
            ref.current?.focus();
          }}
        >
          <X size={14} aria-hidden="true" />
        </button>
      )}
    </div>
  );
}
