import { useEffect, useState } from "react";

/** AppShell has already resolved Light/Dark/System into data-theme. */
export function useDocumentDarkMode() {
  const [dark, setDark] = useState(() => document.documentElement.dataset.theme === "dark");
  useEffect(() => {
    const root = document.documentElement;
    const observer = new MutationObserver(() => setDark(root.dataset.theme === "dark"));
    observer.observe(root, { attributes: true, attributeFilter: ["data-theme"] });
    setDark(root.dataset.theme === "dark");
    return () => observer.disconnect();
  }, []);
  return dark;
}
