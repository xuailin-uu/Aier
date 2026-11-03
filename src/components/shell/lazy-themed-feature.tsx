import { lazy, type ComponentType } from "react";
import { loadFeatureTheme } from "./feature-theme-loader";

// Resolve the feature and its existing provider together, avoiding an extra
// download waterfall when the first feature is opened without prior hover.
export function lazyThemedFeature<T>(load: () => Promise<T>, select: (module: T) => ComponentType) {
  return lazy(async () => {
    const [module, { default: Theme }] = await Promise.all([load(), loadFeatureTheme()]);
    const Page = select(module);
    return { default: function ThemedFeature() { return <Theme><Page /></Theme>; } };
  });
}
