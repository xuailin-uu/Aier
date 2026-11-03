import ConfigProvider from "antd/es/config-provider";
import antDesignTheme from "antd/es/theme";
import { useEffect, useMemo, useState, type ReactNode } from "react";
import { useUiStore } from "../../stores/ui-store";

// The existing Ant Design provider belongs to feature content. The empty shell
// must not wait for its CSS-in-JS/theme runtime before it can paint navigation.
export default function FeatureTheme({ children }: { children: ReactNode }) {
  const preference = useUiStore(state => state.theme);
  const [systemDark, setSystemDark] = useState(() => window.matchMedia("(prefers-color-scheme: dark)").matches);
  useEffect(() => {
    const media = window.matchMedia("(prefers-color-scheme: dark)");
    const update = () => setSystemDark(media.matches);
    update(); media.addEventListener("change", update);
    return () => media.removeEventListener("change", update);
  }, []);
  const dark = preference === "dark" || preference === "system" && systemDark;
  const theme = useMemo(() => ({ algorithm: dark ? antDesignTheme.darkAlgorithm : antDesignTheme.defaultAlgorithm }), [dark]);
  return <ConfigProvider theme={theme}>{children}</ConfigProvider>;
}
