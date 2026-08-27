import { createRequire } from "node:module";

const testRequire = createRequire(import.meta.url);

// XMarkdown 的 CJS 入口会直接加载 CSS；Node 测试不渲染样式，因此注册空加载器。
testRequire.extensions[".css"] = () => undefined;
