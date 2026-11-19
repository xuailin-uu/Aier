/** Object color menus share the cloud-document palette; stored legacy colors remain readable. */
export const menuColorOptions = [
  { value: "none", label: "默认" },
  { value: "blue", label: "蓝色" },
  { value: "cyan", label: "青色" },
  { value: "green", label: "绿色" },
  { value: "purple", label: "紫色" },
  { value: "rose", label: "红色" },
] as const;

export type MenuColor = typeof menuColorOptions[number]["value"];

// Capture and collection contracts call the shared rose swatch "red".
const highlightColors = { none: "none", blue: "blue", cyan: "cyan", green: "green", purple: "purple", rose: "red" } as const;
export const highlightMenuColor = <T extends MenuColor>(color: T) => highlightColors[color];
