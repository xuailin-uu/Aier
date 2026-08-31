import type {
  ChangeEvent,
  ComponentProps,
  KeyboardEvent,
  ReactNode,
} from "react";
import {
  createContext,
  useCallback,
  useContext,
  useMemo,
  useState,
} from "react";

import { cn } from "../../lib/cn";

export interface WebPreviewContextValue {
  url: string;
  setUrl: (url: string) => void;
}

const WebPreviewContext = createContext<WebPreviewContextValue | null>(null);

function useWebPreview() {
  const context = useContext(WebPreviewContext);
  if (!context) {
    throw new Error("WebPreview components must be used within a WebPreview");
  }
  return context;
}

export type WebPreviewProps = ComponentProps<"div"> & {
  defaultUrl?: string;
  onUrlChange?: (url: string) => void;
};

export function WebPreview({
  className,
  children,
  defaultUrl = "",
  onUrlChange,
  ...props
}: WebPreviewProps) {
  const [url, setUrl] = useState(defaultUrl);
  const handleUrlChange = useCallback((nextUrl: string) => {
    setUrl(nextUrl);
    onUrlChange?.(nextUrl);
  }, [onUrlChange]);
  const contextValue = useMemo(
    () => ({ setUrl: handleUrlChange, url }),
    [handleUrlChange, url],
  );

  return (
    <WebPreviewContext.Provider value={contextValue}>
      <div className={cn("ai-element-web-preview", className)} {...props}>
        {children}
      </div>
    </WebPreviewContext.Provider>
  );
}

export type WebPreviewNavigationProps = ComponentProps<"div">;

export function WebPreviewNavigation({
  className,
  ...props
}: WebPreviewNavigationProps) {
  return (
    <div
      className={cn("ai-element-web-preview__navigation", className)}
      {...props}
    />
  );
}

export type WebPreviewNavigationButtonProps = ComponentProps<"button"> & {
  tooltip?: string;
};

export function WebPreviewNavigationButton({
  "aria-label": ariaLabel,
  className,
  title,
  tooltip,
  type = "button",
  ...props
}: WebPreviewNavigationButtonProps) {
  return (
    <button
      aria-label={ariaLabel ?? tooltip}
      className={cn("ai-element-web-preview__navigation-button", className)}
      title={title ?? tooltip}
      type={type}
      {...props}
    />
  );
}

export type WebPreviewUrlProps = ComponentProps<"input">;

export function WebPreviewUrl({
  className,
  value,
  onChange,
  onKeyDown,
  ...props
}: WebPreviewUrlProps) {
  const { url, setUrl } = useWebPreview();
  const [previousUrl, setPreviousUrl] = useState(url);
  const [inputValue, setInputValue] = useState(url);

  if (url !== previousUrl) {
    setPreviousUrl(url);
    setInputValue(url);
  }

  const handleChange = (event: ChangeEvent<HTMLInputElement>) => {
    setInputValue(event.target.value);
    onChange?.(event);
  };

  const handleKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === "Enter") {
      setUrl(event.currentTarget.value);
    }
    onKeyDown?.(event);
  };

  return (
    <input
      className={cn("ai-element-web-preview__url", className)}
      onChange={handleChange}
      onKeyDown={handleKeyDown}
      value={value ?? inputValue}
      {...props}
    />
  );
}

export type WebPreviewBodyProps = ComponentProps<"iframe"> & {
  loading?: ReactNode;
};

export function WebPreviewBody({
  className,
  loading,
  sandbox = "allow-scripts allow-same-origin allow-forms allow-popups allow-presentation",
  src,
  title = "Preview",
  ...props
}: WebPreviewBodyProps) {
  const { url } = useWebPreview();

  return (
    <div className="ai-element-web-preview__body">
      <iframe
        className={cn("ai-element-web-preview__frame", className)}
        sandbox={sandbox}
        src={(src ?? url) || undefined}
        title={title}
        {...props}
      />
      {loading}
    </div>
  );
}
