let pending: Promise<typeof import("./FeatureTheme")> | undefined;
export function loadFeatureTheme() {
  return pending ??= import("./FeatureTheme").catch((error: unknown) => { pending = undefined; throw error; });
}
