# Aier Design System

> 状态：已确认  
> 适用范围：Tauri 桌面应用全部 React UI  
> 平台：Windows-first  
> 主题：Light / Dark / System  
> 最近核对：云文档基准、通用状态、水平切换及共享组件，2026-12-25

## 0. 样式设计前置检查（强制）

每次提出配色、设计组件或修改 UI 样式之前，必须读取本文并核对 `src/styles/tokens.css`、已有公共组件和目标页面的样式来源；不得仅凭记忆或组件库默认主题设计。先检查全局选择器、继承、层叠顺序与 specificity，再决定覆盖位置。

### 0.1 云文档作为功能页基准

同一用途优先复用下表中的公共实现。核对时同时打开源码和实际样式，页面覆盖只负责内容布局。遇到旧章节的不同写法，以此处的组件边界和第 3.4、7.8 节为准。

| 用途 | 核对位置 | 复用和验收 |
|---|---|---|
| 分栏、搜索、导航 | [CloudDocumentPage](src/features/cloud-documents/CloudDocumentPage.tsx) | 使用 Resizable、`.split-pane-page`、`.search-field.feature-sidebar-search`、`.feature-sidebar-menu`，保留清空和键盘操作 |
| 树行与更多操作 | [CloudDocumentTree](src/features/cloud-documents/CloudDocumentTree.tsx) 与 [云文档样式](src/features/cloud-documents/cloud-documents.css) | 整行承载悬停和选中背景，行内按钮透明。活动行存在时只标记该行，缺少活动行时由树容器显示焦点 |
| 标题、面包屑、数据行 | [CloudDocumentsHome](src/features/cloud-documents/CloudDocumentsHome.tsx) | 复用 PathBreadcrumbs 与 Table。工具栏、空态、加载和错误提示与内容同属一个分栏 |
| 弹出操作和状态 | [公共组件](src/components/ui) | 普通菜单项、危险项、独立编辑按钮分别遵循第 7 节。页面状态进入 AppShell 全局状态栏 |
| 固定水平切换 | [系统网络实时流量](src/features/network/NetworkPage.tsx) | 使用第 7.8 节分段样式，保留原有业务选中值和键盘行为 |

通用弱高亮使用 `--accent` 与 `--accent-foreground`。Light 为 `#f0f0f1` 和黑色，Dark 使用中性选中表面和正文前景。主操作、真实链接、用户指定的项目颜色、代码和图表的数据色保留各自语义。复合控件只显示一个焦点位置。输入时由外框变色，焦点移到清空、复制或关闭按钮时由该按钮显示焦点。禁止同时叠加容器阴影、边框和子控件描边。

用户指定的视觉调整优先，并必须同批更新本文、语义令牌和目标页面。交付前逐项检查 Light/Dark/System 与 default、hover、focus-visible、active、selected、disabled，明确区分源码检查、编译检查和实际界面验证；未验证项必须说明。

### 0.2 共享组件与页面职责

新增页面先在下表选择入口。业务页传入内容、事件和容器约束。相同用途的高度、图标、间距、前景、背景和交互状态在公共实现中调整。判断能否复用时，同时核对键盘操作、滚动容器和状态来源。

| 场景 | 公共实现 | 页面保留的职责与验收 |
|---|---|---|
| 列表搜索 | [SearchField](src/components/ui/SearchField.tsx) 与 `.search-field` | 通过 `value` 与 `onValueChange` 传递文本。清空时传空串并恢复输入焦点，需要单独重置查询时可传 `onClear`。复合搜索可以附加计数或收起入口，沿用同一外框 |
| 工具栏图标 | [公共样式](src/styles/app.css) 的 `.icon-button` | 32px 正方形，悬停用 `--split-pane-button-hover`，按下和展开用 `--split-pane-item-selected`。主操作加 `.icon-button--primary`。行内背景由所属行控制 |
| 复制 | [CopyButton](src/components/ui/CopyButton.tsx) | 纯图标传 `iconOnly`，保留可访问名称与实时反馈。普通模式显示文字。业务只处理复制数据、权限和错误提示 |
| 路径导航 | [PathBreadcrumbs、PathBreadcrumb](src/components/ui/PathBreadcrumbs.tsx) | 由公共组件负责间距、分隔与焦点。目录跳转、地址编辑、当前节点和可用宽度仍由业务控制 |
| 主页与工具栏 | [列表布局](src/styles/list-page.css) 的 `.ui-list-page`、`.ui-list-toolbar`、`.ui-list-action` | 参照云文档标题与工具栏。单行页头直接使用工具栏类，标题和操作分行时将工具栏置于 header 内 |
| 吸顶表格 | [Table](src/components/ui/Table.tsx) 与 [表格样式](src/components/ui/table.css) | 标准列表用 `variant="list"`，共用吸顶、分隔线、文字省略与虚拟占位行。专用表格仅传 `stickyHeader`。列宽、固定列及虚拟行测量归业务页 |
| 弹窗底部操作 | `.dialog-content .dialog-actions` | 按第 7.7 节选择确认、取消或危险语义。公共规则同时覆盖普通按钮与设置页 Element 按钮的高度、最小高度和边距 |
| 空状态 | `.empty-panel` | 图标、标题、正文和可选操作纵向居中，间距 12px。按容器选 `--fill` 或 `--card` 修饰类。表格单行提示可保留单元格排版 |
| 加载状态 | `.loading-state`、`.is-spinning` | 图标与文案间距 8px。旋转周期 800ms，偏好减少动态时停转。保留状态文案、进度来源和既有页面就绪标记 |
| 数字指标 | [KpiCard](src/components/ui/KpiCard.tsx) | 概览复用部件外层标题，主数字 24px。带 `label` 的紧凑卡片主数字 20px。趋势图、计量单位和数据色由业务提供 |
| 上下页 | [PageControls](src/components/ui/PageControls.tsx) | 箭头按钮 28px，图标 16px。分页边界、页码输入、偏移量和查询仍由业务控制。完整分页器和目录菜单保持各自交互 |
| 拖拽排序 | [DragHandle](src/components/ui/DragDrop.tsx) 与 `.drag-owner` | 24px 手柄，在支持悬停的设备上移入、键盘聚焦、编辑或拖动时显示。保留原有拖动范围、键盘监听、取消与提交 |
| 弹窗关闭 | [DialogCloseButton](src/components/ui/DialogCloseButton.tsx) | 复用 Radix Dialog.Close、32px 图标按钮和 16px 关闭图标。传入可访问名称和禁用状态。草稿保护和关闭决定留在所属弹窗 |


## 1. 设计定位

这是一个面向开发者的高信息密度桌面工作台。视觉目标是安静、精确、克制，重点突出命令、数据和状态，不使用营销网页式的大标题、渐变背景或装饰性卡片。

参考方向：

- 主要借鉴 Linear 的紧凑信息组织、表面层级、细边框和克制强调色。
- 辅助借鉴 Raycast 的命令面板、键帽提示与快速操作，以及 GitHub/Primer 的中性表面、系统字体、细分边框和高密度开发者工具质感。
- 参考系统的主题与产品语境各不相同；本项目只吸收其设计方法，重新建立自己的明暗双主题。
- 不使用参考品牌的名称、标志、专有字体、文案、红色条纹或其他识别性资产。

设计原则：

1. 内容优先：系统数据、命令和任务状态是界面主体。
2. 层级克制：主要依靠背景层级和 1px 边框，不依赖大阴影。
3. 强调色稀缺：主色只用于主要操作、选中和焦点。
4. 状态有语义：成功、警告、错误、信息不能共用主色。
5. 密度可切换：舒适与紧凑模式共享组件，不创建两套界面。
6. 明暗对称：组件只消费语义令牌，不为主题写两套业务样式。
7. 桌面优先：为键盘、鼠标、可调整窗口和高密度数据设计。

## 2. 令牌架构

令牌只保留三层，禁止继续增加中间抽象：

```text
基础令牌：字体、字号、间距、圆角、尺寸、动效
→ 语义令牌：background、foreground、primary、border、success 等
→ 少量专用令牌：sidebar、table、terminal、code
```

规则：

- 业务组件必须使用语义令牌，禁止直接使用 HEX、RGB、OKLCH 或 Tailwind 固定颜色。
- Light 与 Dark 只替换语义令牌的值，组件类名保持不变。
- 新颜色只有在现有语义无法准确表达时才能增加。
- 不为每个组件创建自己的颜色集合。
- 终端、编辑器、侧边栏等确有独立表面语义的组件可以使用专用令牌。
- 描述性图标可使用 `--decorative-blue`、`--decorative-green`、`--decorative-yellow`、`--decorative-amber` 区分信息类别；黄色与琥珀色分别适配深浅主题，仅用于图标，不表示连接或告警状态。
- 令牌实现统一放在 `src/styles/tokens.css`；本文是命名和行为的事实来源。

## 3. 颜色令牌

颜色使用 OKLCH，便于在明暗主题中保持可控的亮度和色相。以下数值是首版基线；调整时必须同时检查普通、Hover、Selected、Focus、Disabled 和语义状态。

### 3.1 Light

```css
:root,
[data-theme="light"] {
  color-scheme: light;

  --background: oklch(1 0 0);
  --foreground: oklch(0.254 0.011 254);

  --card: oklch(1 0 0);
  --card-foreground: var(--foreground);
  --popover: oklch(1 0 0);
  --popover-foreground: var(--foreground);
  --popover-border: var(--border);

  --primary: oklch(0.5399 0.1906 257.48); /* GitHub Primer #0969da */
  --primary-hover: oklch(0.4509 0.1641 258.18); /* GitHub Primer #0550ae */
  --primary-foreground: oklch(0.985 0 0);
  --secondary: oklch(0.978 0.003 248);
  --secondary-foreground: var(--foreground);

  --muted: oklch(0.965 0.005 248);
  --muted-foreground: oklch(0.531 0.017 251);
  --accent: #f0f0f1;
  --accent-foreground: #000000;
  --menu-background: var(--popover);
  --menu-foreground: var(--popover-foreground);
  --menu-muted-foreground: var(--muted-foreground);
  --menu-item-selected-foreground: var(--primary);
  --menu-item-destructive-foreground: var(--destructive);
  --menu-item-warning-foreground: var(--warning);
  --menu-item-success-foreground: var(--success);
  --menu-item-hover-background: #ecf0f4;
  --menu-item-hover-foreground: #000000;

  --border: oklch(0.876 0.012 248);
  --border-subtle: oklch(0.947 0.007 248);
  --border-strong: color-mix(in oklab, var(--border) 72%, var(--foreground));
  --input: var(--border);
  --ring: var(--primary);

  --destructive: oklch(0.552 0.205 24.5);
  --destructive-foreground: oklch(0.985 0 0);
  --dialog-action-foreground: #ffffff;
  --dialog-cancel-border: #d0d7de;
  --dialog-cancel-background: transparent;
  --dialog-cancel-foreground: #000000;
  --dialog-delete-background: #e7594a;
  --success: oklch(0.524 0.14 148);
  --success-foreground: oklch(0.99 0 0);
  --warning: oklch(0.75 0.14 80);
  --warning-foreground: oklch(0.25 0.06 70);
  --info: oklch(0.62 0.14 245);
  --info-foreground: oklch(0.99 0 0);

  --decorative-blue: oklch(0.61 0.16 264);
  --decorative-cyan: oklch(0.68 0.12 215);
  --decorative-green: oklch(0.65 0.14 151);
  --decorative-amber: oklch(0.76 0.15 78);
  --decorative-purple: oklch(0.63 0.16 305);
  --decorative-rose: oklch(0.65 0.18 12);

  --overlay: oklch(0.16 0.01 264 / 0.42);
  --selection: #cddaf5;
  --copy-action-background: var(--secondary);
  --copy-action-foreground: var(--foreground);
  --copy-action-border: var(--border);

  --sidebar: var(--secondary);
  --sidebar-foreground: var(--foreground);
  --sidebar-muted: var(--muted-foreground);
  --sidebar-active: var(--accent);
  --sidebar-active-foreground: var(--accent-foreground);

  --settings-navigation-background: #f4f2f5;
  --settings-navigation-hover: #eceaed;
  --settings-navigation-active: #e9ebf1;
  --settings-navigation-group-foreground: #b1b0b3;
  --settings-primary: var(--primary);
  --settings-primary-hover: var(--primary-hover);
  --settings-primary-foreground: var(--primary-foreground);

  --table-header: var(--secondary);
  --table-row-hover: var(--split-pane-item-hover);
  --table-row-selected: var(--split-pane-item-selected);
  --table-fixed-column-shadow: #e3e5e7;
  --draft-list-background: var(--split-pane-sidebar-background);
  --draft-list-row-active: var(--split-pane-item-selected);

  --terminal-background: var(--secondary);
  --terminal-foreground: var(--foreground);
  --terminal-selection: oklch(0.86 0.075 250);
  --terminal-cursor: var(--primary);

  --code-background: var(--border-subtle);
  --code-foreground: var(--foreground);
}
```

### 3.2 Dark

```css
[data-theme="dark"] {
  color-scheme: dark;

  --background: oklch(0.176 0.014 258);
  --foreground: oklch(0.943 0.011 244);

  --card: oklch(0.22 0.016 257);
  --card-foreground: var(--foreground);
  --popover: var(--card);
  --popover-foreground: var(--foreground);
  --popover-border: var(--border);

  --primary: oklch(0.5399 0.1906 257.48); /* GitHub Primer #0969da */
  --primary-hover: oklch(0.4509 0.1641 258.18); /* GitHub Primer #0550ae */
  --primary-foreground: oklch(0.985 0 0);
  --secondary: oklch(0.267 0.015 257);
  --secondary-foreground: var(--foreground);

  --muted: oklch(0.267 0.015 257);
  --muted-foreground: oklch(0.666 0.018 251);
  --accent: var(--split-pane-item-selected);
  --accent-foreground: var(--foreground);
  --menu-background: #30363d;
  --menu-foreground: #ffffff;
  --menu-muted-foreground: #ffffff;
  --menu-item-selected-foreground: #ffffff;
  --menu-item-destructive-foreground: var(--destructive);
  --menu-item-warning-foreground: #ffffff;
  --menu-item-success-foreground: #ffffff;
  --menu-item-hover-background: #292e34;
  --menu-item-hover-foreground: #ffffff;

  --border: oklch(0.33 0.015 252);
  --border-subtle: oklch(0.267 0.015 257);
  --border-strong: color-mix(in oklab, var(--border) 72%, var(--foreground));
  --input: var(--border);
  --ring: var(--primary);

  --destructive: oklch(0.665 0.205 27);
  --destructive-foreground: var(--background);
  --dialog-action-foreground: #ffffff;
  --dialog-cancel-border: #505050;
  --dialog-cancel-background: transparent;
  --dialog-cancel-foreground: #ffffff;
  --dialog-delete-background: #e7594a;
  --success: oklch(0.622 0.166 146);
  --success-foreground: oklch(0.16 0.03 146);
  --warning: oklch(0.72 0.14 80);
  --warning-foreground: oklch(0.18 0.04 70);
  --info: oklch(0.715 0.152 253);
  --info-foreground: oklch(0.17 0.025 253);

  --decorative-blue: oklch(0.69 0.15 264);
  --decorative-cyan: oklch(0.74 0.12 215);
  --decorative-green: oklch(0.72 0.14 151);
  --decorative-amber: oklch(0.78 0.13 78);
  --decorative-purple: oklch(0.72 0.14 305);
  --decorative-rose: oklch(0.72 0.17 12);

  --overlay: oklch(0.06 0.01 264 / 0.66);
  --selection: #33466f;
  --copy-action-background: var(--secondary);
  --copy-action-foreground: var(--foreground);
  --copy-action-border: var(--border);

  --sidebar: var(--card);
  --sidebar-foreground: var(--foreground);
  --sidebar-muted: var(--muted-foreground);
  --sidebar-active: var(--accent);
  --sidebar-active-foreground: var(--accent-foreground);

  --settings-navigation-background: var(--background);
  --settings-navigation-hover: var(--muted);
  --settings-navigation-active: color-mix(in oklab, var(--muted) 72%, var(--foreground));
  --settings-navigation-group-foreground: var(--muted-foreground);
  --settings-primary: var(--primary);
  --settings-primary-hover: var(--primary-hover);
  --settings-primary-foreground: var(--primary-foreground);

  --table-header: var(--card);
  --table-row-hover: var(--split-pane-item-hover);
  --table-row-selected: var(--split-pane-item-selected);
  --table-fixed-column-shadow: oklch(0.02 0.01 264 / 0.48);
  --draft-list-background: var(--split-pane-sidebar-background);
  --draft-list-row-active: var(--split-pane-item-selected);

  --terminal-background: oklch(0.125 0.01 264);
  --terminal-foreground: oklch(0.88 0.008 264);
  --terminal-selection: oklch(0.36 0.09 264);
  --terminal-cursor: var(--primary);

  --code-background: var(--secondary);
  --code-foreground: var(--foreground);
}
```

### 3.3 主题切换

- 设置值只有 `system`、`light`、`dark`。
- 默认使用 `system`；用户显式选择后保存到应用设置。
- `system` 使用 `prefers-color-scheme` 解析，并监听系统主题变化。
- 根节点统一设置 `data-theme="light|dark"`，组件不得自行判断主题。
- 主题切换不使用大面积过渡动画，避免整屏闪烁。
- Terminal/Editor 使用专用令牌跟随主题；未来允许增加独立终端配色，但不能覆盖应用通用语义色。

### 3.4 功能页左右布局（全局）

适用于功能区内容页内部的左侧列表／树与右侧内容布局，包括 AI 对话、云文档、速记、知识库配置、终端资产和数据库对象树。新页面使用 `.split-pane-page` 作为主题边界，左栏和列表状态直接消费下列令牌；现有页面由同一边界规则适配。应用外层功能导航与设置导航不属于该布局。

后续功能页优先参照云文档已实现的样式与交互：同时检查分栏、标题与工具栏、搜索、列表、预览、空/加载/错误状态、菜单、弹窗和全局状态栏。不得只统一正文而遗漏外围控件。保留功能本身的布局用途，用户后续指出的遗漏需补入对应规范与验收项。

| 样式位置 | 语义令牌 | Light | Dark |
|---|---|---|---|
| 左侧列表背景 | `--split-pane-sidebar-background` | `#f6f6f6` | `#202020` |
| 列表项选中背景 | `--split-pane-item-selected` | `#e9eaea` | `#383838` |
| 列表项悬停背景 | `--split-pane-item-hover` | `#eeeeee` | `#2c2c2c` |
| 次要文本 | `--split-pane-muted-foreground` | `#666d76` | `#a1a7b0` |
| 右侧内容背景 | `--split-pane-content-background` | `#ffffff` | `#181818` |
| 普通按钮悬停背景 | `--split-pane-button-hover` | `#e9ebf1` | `#33363e` |

- System 跟随根节点解析后的 Light/Dark；不得另建一套页面主题。上述用户指定精确色值优先于首版通用颜色基线。
- 页面边界将 `--background`、`--muted-foreground`、`--sidebar-muted` 和普通图标按钮的悬停令牌映射到对应布局令牌；左栏独立使用侧栏背景，右侧编辑器的内容画布也应映射内容背景。
- 历史 `--conversation-list-*`、`--draft-list-background` 与 `--draft-list-row-active` 只作兼容别名；新页面不得再以 AI 会话命名通用布局样式。
- 选中态优先于悬停态：列表项选中后，移入行或其内部按钮均不得改变行背景或按钮背景。普通列表项悬停时，行内按钮也保持透明背景，由整行提供悬停表面；选中行由整行提供选中表面。按钮图标仍可保留前景色变化，键盘焦点环和更多按钮的显隐反馈必须保留。禁用按钮不应用悬停或按压反馈。
- 新左右布局页面在 `.split-pane-page` 内使用 `.split-pane-list-item`，以 `aria-selected="true"`、`aria-current="page"` 或 `data-state="selected"` 标记选中；中性行内操作使用 `.split-pane-list-action` 接入共享规则。既有页面按自身选中语义适配，不通过全局 button 选择器覆盖菜单、弹窗或编辑、删除等专用语义按钮。
- 普通按钮悬停色不覆盖蓝色主要操作、编辑、删除、收藏、菜单与弹窗底部操作的专用语义。代码语法、画布对象、表格数据选区继续保留自身语义。
- 云文档列表、空状态、标题栏、内容画布及普通工具栏按钮必须使用本节令牌，不另设页面配色表。
- 文件管理、云文档、终端、接口与 AI 预览的多行代码编辑器共用弱化行号和透明行号槽。行号宽度至少 `--code-line-gutter-width`，文字使用 `--code-line-number`。当前行使用 `--document-editor-active-line-background`，从行号左侧到正文末端连续显示，最左侧使用 `--code-line-accent-width`（2px）的蓝色标记。当前行号使用 `--document-editor-active-line-number-foreground`。单行输入框不展示行号或标记。
- 代码预览与编辑参考 [Kibo Code Block](https://www.kibo-ui.com/components/code-block)。Markdown 代码块、代码文件中的行尾注释 `[!code highlight]`、`[!code ++]`、`[!code --]` 分别使用蓝色高亮、绿色新增、红色删除。diff、patch 识别增删前缀，文件头保持中性。颜色和左侧标记共用 `--code-line-*`，仅改变显示，复制和保存保留原文。Agent 版本差异以宿主返回的前后版本为准，删除行展示旧版行号，新增和未改动行展示新版行号，长行换行不重复编号。
- 两处文档编辑器都保留原始换行符，右键菜单末尾为“删除”，撤销和重做放在编辑区右上角并随历史状态启用或禁用。文件管理的保存继续遵守其后端 4 MB 字节限制及文件修订冲突校验，不使用云文档的 2 MiB 字符输入上限。其他复用文本编辑器仍可保留右键菜单中的历史操作入口。

#### 文件管理

- “此电脑”最后一个驱动器下方显示索引摘要，使用 --file-index-summary-surface 和 --file-index-track。已知总量时使用环形预估进度，未知时显示活动图标和实际数量。点击打开 --file-index-dialog-width 宽的索引详情，按盘展示更新、重建、读取和保存情况。全局状态栏不重复展示。
- 本地索引扫描目录或存在未完整读取的目录时，在索引详情的目录读取行内使用 `--file-index-permission-surface` 说明整个 Aier 将以管理员身份重启，仅本次运行有效，使用带盾牌的次要按钮。等待系统授权时禁用，启用后显示本次状态。Everything 不显示此入口。
- 文件管理的顶部面包屑在原有内容左侧增加 --file-breadcrumb-inset（3px）。搜索输入与终端文件树目录路径共用 navigation-path-input 对应的编辑样式，使用单层焦点边框。盘符、过滤、搜索和关闭操作独立于输入框，窄栏将范围与过滤移至下一行。Windows 全盘检索与各 WSL 发行版分开，WSL 不依赖 Everything。
- 当前目录和下级目录的列表、网格与树按显示顺序选择。Ctrl 切换单项，Shift 按锚点连选，Ctrl+Shift 追加区间。拖动选框使用 --file-selection-border 与 --file-selection-fill，命中行继续使用 --split-pane-item-selected。多选显示数量，复制、剪切与移至回收站按所选目录去重，重命名和永久删除只操作单项。复制路径每级显示一次，正斜杠路径或 WSL 的 Linux 绝对路径放入独立子菜单。移入更多选项打开系统菜单。单个压缩包支持在原目录或其他路径下解压至同名文件夹。
- 文件管理的 HTML、HTM 和 XHTML 复用代码编辑器。云文档网页预览保持隔离沙箱。Office 文档展示只读正文或基于公共 Table 与 Select 的工作表。CSV 默认以表格预览，符合编辑窗口大小限制时可切换到原文。内嵌预览文件上限为 50 MiB。文本编辑上限为 4 MiB，更大的文本显示只读预览。预览截断时明确提示，并提供定位原文件的操作。音视频使用现有播放器和有界分段读取。
- 图片预览默认适应窗口。工具栏支持放大、缩小和点按当前比例恢复适应窗口。缩放按钮复用全局中性图标按钮，比例按钮宽度使用 `--file-image-zoom-control-width`。Ctrl + 滚轮以指针位置为缩放中心。放大后由鼠标拖拽查看，缩放视口裁剪超出区域并隐藏滚动轴。
- 搜索支持仅按文件类型过滤，也可组合文件名过滤。筛选、排序和更多菜单的选中勾统一放在右侧，保留公共菜单的键盘和焦点状态。

- 按《云文档前端样式手册》使用公共 Resizable 左右分栏。侧栏默认 18rem、最小 14rem、最大 45%，右侧最小 320px。顺序为主页、收藏夹、回收站、此电脑。保留 8px 内边距、4px 区块间隔、36px 虚拟树行和 16px 层级缩进。箭头仅展开目录，名称打开目录。右侧选中文件时出现可调宽预览，切换搜索保留未保存的编辑内容。
- 主页收藏按可用宽度换行，侧栏收藏每行三项。桌面、下载、文档、图片、视频和自定义文件夹分别映射全局 cyan、green、blue、purple、rose、amber 装饰令牌。本地磁盘卡片依次展示名称、容量条、可用与总容量，空间未知时隐藏进度条。主页、此电脑和侧栏的 WSL 卡片只展示发行版与路径，不查询或显示容量。使用 --file-drive-icon、--file-space-track、--file-space-used，条长表示已用比例。
- 回收站使用共享 Table、ContextMenu 和 ConfirmDialog。项目按删除日期倒序，名称、原位置、删除日期和大小可排序，44px 虚拟行与 --file-recycle-row-height 同步。删除与清空使用删除语义，永久操作和批量操作先确认，确认仅作用于当时列出的项目。
- 目录、预览和文本编辑工具栏共用 `--feature-header-height`（32px 控件加 12px 间距，共 44px）。搜索文字13px、图标16px且不收缩；预览文件图标24px。按实际栏宽隐藏修改时间、类型等低优先级列，保留文件名与大小及完整路径提示，不通过缩至11px适配窄栏。文本与代码预览共用单行标题栏，文件名后依次显示保存状态徽章与 Info。移入或聚焦 Info 显示路径、大小、创建和修改日期。撤销、重做、搜索、保存、定位在右侧对齐。窄栏优先省略文件名并压缩间距，保留保存状态和操作入口。其他预览保留原有属性与定位入口，窄栏收起属性。
- 文件列表保留虚拟化和36px行高；大图标超过200项仍回退到虚拟列表，并在视图入口说明。选中优先于hover/active，键盘焦点保持可见；提供选中语义、上下方向键及Home/End定位、Enter进入目录。面包屑右侧的目录显示控件仅用图标，保留 title 提示和可访问名称。两个 ToggleGroup 分别切换自动、大图标、列表和分栏、树状，按钮尺寸使用 --file-view-button-size。排序保持独立，省略号“更多”菜单收纳显示隐藏的项目、目录层级跳转和分栏显示范围。窄屏将控件整体换行。状态进入全局底栏。原生索引显示当前阶段、百分比与已扫描目录数，历史索引可提供可辨识的估算。目录总量未知时显示已完成磁盘的比例。只有全部磁盘成功写入索引快照且结果完整才显示 100%，未完整读取和失败保留文字说明。Everything 模式显示对应服务状态。
- 分栏单击目录显示下一级，树状使用列表，展开箭头和名称分别操作。树状缩进取 --file-directory-indent，按同级排序，隐藏开关同时作用于左侧树。缩略图按比例放入列表图标位或大图标的 --file-thumbnail-size 方框，缺失时回退彩色文件图标。大小未完成时显示省略号，跳过不可读项目时标示下限。
- 收藏夹以 Windows 快速访问固定的文件夹为准。保留系统顺序，已知目录沿用彩色图标；窗口重新获得焦点及手动刷新时重新读取。
- 目录与文件的右键菜单复用 ContextMenu。上排居中横向排列纯图标快捷操作，尺寸使用 --file-menu-action-size，保留提示和左右键导航。包括重命名与删除在内的所有快捷图标统一用 --file-menu-action-foreground 中性灰色和透明底，悬停与聚焦用 --file-menu-action-hover 灰色底。顶部删除确认后移到回收站，下方不重复列出。下方按对象类型展示命令和子菜单，永久删除使用警示色、独立确认并展示完整路径。更多选项交由 Windows 原生 Shell 菜单处理。
- 目录读取失败不得显示为空目录；磁盘、目录、搜索及文本/文件预览失败均提供重试。搜索追加读取保留已加载结果。空状态使用紧凑图标、标题、说明或相关操作，不增加装饰性容器。
- 本地文件保持显式保存；切换文件、目录、盘符、重命名/删除及关闭工作区前复用工作区未保存保护，等待已发起的保存完成，取消离开保留缓冲区。切换工作标签保留编辑内容；失焦或网络恢复不得重新读取并覆盖未保存正文。新建、重命名、删除使用公共弹窗的pending状态和同步防重入锁，新建与重命名成功使用统一保存Toast。
- 滚动条与云文档共用 `src/styles/feature-scrollbars.css` 的显式页面/Portal边界，遵循7.0节。沙箱网页、PDF与媒体内部仍需独立验证。快捷键只作用于当前获得焦点的文件浏览区域，菜单、弹窗、编辑器及隐藏工作区不接收浏览器快捷操作。

#### 系统与进程连接

- 系统为单工作区，外层直达。内部复用云文档的 Resizable、18rem 侧栏（14rem 至 45%）、分栏菜单和全局状态栏。依次为进程与连接、环境变量、网络。右侧最小 320px，工具栏换行。网络页以可搜索的 Dialog 打开已保存的 Wi-Fi，选中单条复制时遵守 Windows 权限，密码不进入界面。
- 进程表使用共享 Table、ContextMenu、ToggleGroup 与虚拟列表。双层吸顶表头（--process-header-height，60px）在列名上方显示进程和隐藏数量、可用资源统计。名称列在首位且空间充足时固定，组内显示应用图标、应用名、数量和可执行文件名，展开后按 PID 区分。行高 --process-row-height 为 36px，表宽按可见列宽求和，窄栏横向滚动。端口默认紧邻 PID。筛选行右侧依次放调整字段按钮和按应用／按列表分段切换。字段面板（--process-column-panel-width）复用 DragDropContext、DragHandle 与 useSortableDrag 调整顺序，支持键盘排序、显隐和恢复默认，至少保留一列。标题行右侧放自动刷新间隔 Select（最小宽度 --process-refresh-width）和手动刷新按钮。默认每 2 秒刷新，可选 5、10、30、60 秒或关闭，进程与流量共用所选间隔，隐藏时暂停。表头分隔线支持拖动、方向键调宽和双击复位。不显示冲突标记及仅监听、仅冲突筛选。排序字段强调，数字右对齐。按进程指纹去重后统计资源，缺失值显示长横线，零值弱化。
- 资源单元格以 --process-heat-1 至 --process-heat-4 标记四档非零负载，随主题解析。选中行使用映射到云文档选中表面的 `--process-selection`，保留左侧 `--primary` 标记。分组操作仅作用于确认时列明的成员。截图中的进程数、速率和应用均由运行时数据替换。

#### 环境变量

- 顶部仅显示当前视图标题“环境变量”或“PATH 管理”。两页均参照云文档内容表面，搜索与来源 Select 在左，同一行右侧以文字按钮切换到另一视图，后接普通变量的刷新、新建与更多操作，或 PATH 的新增与保存。小于36rem时搜索独占一行。来源默认“全部来源”，可选用户变量或系统变量。工具栏控件统一32px，图标16px。搜索宽度 `--environment-search-width` 为26rem。
- 环境变量与PATH两页的所有图标按钮统一取消蓝色背景，新建变量、添加目录与保存PATH复用中性普通图标按钮，default透明、hover/open使用分栏按钮悬停表面、active使用中性选中表面，保留焦点环和disabled反馈；文字确认按钮沿用全局弹窗规范。所有图标按钮均有可访问名称与悬停说明。系统设置、撤销最近修改仍收纳于公共 DropdownMenu。搜索复用 `.search-field`，13px文字、16px图标、24px清空按钮，清空后回到输入框。
- 普通变量表格复用公共 Table，包含序号、变量、值、来源、操作列，不显示创建日期列。操作列常显打开目录、复制与更多图标；复制格式为 `变量=值`，脱敏变量禁用复制，非目录值禁用打开。双击可编辑行或聚焦行后按 Enter 打开原编辑弹窗，按钮双击不得误触编辑；右键和更多菜单共用操作定义。
- PATH 在页内展示序号、目录、来源和操作。行首 GripVertical 拖拽手柄调整同一来源内的顺序，支持空格/方向键键盘排序，不显示上移/下移按钮；用户与系统 PATH 不交叉排序。双击行或聚焦行后按 Enter 切换输入框，Enter/失焦保留草稿，Escape 还原本次编辑。操作列常显打开文件夹、复制和 ListMinus 移除图标；移除只更新 PATH 草稿，显式保存后生效。目录打开由后端继续校验，仅对可识别的绝对路径启用。
- 两页来源列均复用现有 `.badge`，高度 --environment-source-tag-height，水平内边距 --space-3，保留用户变量/系统变量文字。用户变量使用浅蓝标签，系统变量使用浅绿标签；语义令牌 `--environment-user-tag-background/foreground` 的Light为 `#e0f2fe/#075985`、Dark为 `#173a50/#bae6fd`，`--environment-system-tag-background/foreground` 的Light为 `#dcfce7/#166534`、Dark为 `#163e2b/#bbf7d0`。System跟随根主题，标签颜色不随行hover/selected改变。
- PATH 管理器仅在首次进入 PATH 管理时挂载，避免隐藏表格和拖拽状态增加普通变量页进入开销；首次访问后持续保留实例。PATH 草稿在筛选、视图切换和后台刷新时保留；来源独立持有原值并作乐观锁校验。保存按来源串行写入，部分成功时已成功来源更新为干净状态，失败来源保留草稿以便修正重试。关闭工作区与应用复用全局未保存保护，不自动写入系统环境变量。保存期间冻结修改与视图切换，成功复用统一保存Toast；失败保留输入并显示具体错误。
- 表格尺寸共用 `--environment-table-min-width`（45rem）、`--environment-table-row-height`（3rem）、`--environment-index-column-width`（3rem）、`--environment-name-column-width`（10–15rem）、`--environment-source-column-width`（7rem）、`--environment-scope-width`（8rem）和 `--environment-actions-column-width`（3个32px图标、两处4px间距及两侧12px留白）。PATH手柄宽度为 `--environment-path-handle-width`（48px）；窄表横向滚动，不挤压目录和值。
- 普通变量超过20项、PATH超过100项使用 TanStack Virtual，48px行高、6行overscan；普通变量默认展示全部来源，提前按视口渲染，避免行内菜单与复制按钮的挂载成本拖慢页面进入。两页行内CopyButton使用静态图标反馈，不为每行创建动画实例；保留复制成功/失败图标、颜色和无障碍播报，其他场景默认动效保持。菜单或编辑打开时保留对应行。刷新保留已有列表，首次失败有重试入口；来源不可用与截断不能显示成空列表成功。当前来源、显示数量、未保存与保存状态进入全局状态栏，仅当前路由输出。
- 所有样式限定在 `.environment-variables-page` 与 `.environment-scroll-surface`，复用 `--split-pane-*` 中性表面、hover/selected与共享滚动条。选中优先于悬停，普通行内操作背景透明；复制成功/失败只改变语义前景。Light/Dark/System共用令牌映射，保留hover、focus-visible、active、selected、disabled，减少动态效果时停止装饰性转圈。编辑弹窗沿用全局按钮与离开保护。

### 网络流量与适配器

- 页首使用第 7.8 节的 ResponsiveTabs 水平切换流量与配置、代理检测，不显示下分割线，右侧排列刷新与已保存 Wi-Fi 图标按钮。弹窗宽度使用 --network-wifi-dialog-width 并受视口约束，标题旁显示网络数或匹配数，下方为权限说明、搜索和刷新、可滚动网络列表及标准关闭操作。

- 实时流量范围使用第 7.8 节的公共分段样式。三个时间范围等宽，保留方向键、切换动效和减少动态效果偏好。
- 下载速度与下载量的标签、图标使用 `--decorative-blue`，上传速度与上传量使用 `--decorative-cyan`，活跃连接标签使用 `--success`；数值保持主文本色。适配器实时／累计流量的上下箭头复用相同下载／上传颜色，数据文字保持不变。
- 适配器Select按名称自适应，受标题剩余空间约束；长名称单行截断并提供完整title，弹层保留键盘选择与选中标记。正在使用的网卡用 `--network-adapter-active`（success）绿色涟漪点标识，辅助技术仍可读“正在使用”；减少动态效果时静止。描述直接显示设备名称，不追加“以太网”等类型前缀。
- 适配器详情行共用 `--network-adapter-row-height`（40px）。IPv6展开使用24px图标按钮与aria-expanded，多地址展开后每地址独占等高行；长地址截断并保留完整title。链接速度按接收／传输顺序显示 `1000/1000 (Mbps)`，缺失值明确为“未知”。

### 网络测速

- 网络标题栏与卡片的图标操作复用 32px 的 `.icon-button`，重新测速等文字按钮跟随 `--control-height`。
- 网络测速按站点展示紧凑单元：官方站点图标、名称、最近 8 次真实请求的圆点（由旧到新）、最新延迟与单站测试入口；不显示下载带宽。响应式网格最小列宽 `--network-speed-column-min-width`（13.6rem，相对原值缩小20%），行高 `--network-speed-row-height`（58px），不要求横向滚动。
- 每卡复用公共 ContextMenu，提供移除、重新测试、编辑；默认站点与自定义站点均可编辑和移除，移除二次确认，测试期间禁用修改与重复测试。新增站点使用带title和可访问名称的加号图标按钮，直接打开原新增弹窗，不再显示下拉菜单。配置保存完整站点列表，兼容旧自定义站点格式，重启后不恢复已移除站点；全部移除后显示空状态并保留新增入口。
- 默认 8 个国内站点依次为 DeepSeek、抖音、哔哩哔哩、京东、腾讯QQ、微信、飞书、小红书，官方 favicon 随应用打包。进入可见页面后自动测试全部站点，各站独立连续请求 8 次；重新测速重置本批 8 个位置，单站完成一轮立即显示最新毫秒值，无需等待其他站点。保留自定义站点管理，卡片不再展示选择复选框。
- 每个卡片始终有 8 个圆点位置。待测／进行中用空心 `--network-speed-pending`（映射 `--border`），已完成按真实结果着色；通道请求失败用灰点并在提示中明确说明。悬停时圆点本身放大，不新增蓝色外框；键盘聚焦保留中性焦点轮廓，减少动态效果时停止缩放。结果复用 Radix Tooltip，只显示“优 · 28ms · HTTP 206”等质量、耗时、HTTP状态或具体失败原因，不显示时间与测量口径长说明；未测试位置不能冒充完成结果。页面隐藏或卸载后停止后续轮次，重新进入等待旧在途请求结束后再开始新批，StrictMode 不重复运行。不增加定时轮询。
- 图例为“优 / 良 / 慢 / 超时”，阈值分别为 ≤100ms、101–300ms、>300ms、4 秒超时；连接失败同样用灰点，最新值及提示明确显示失败原因。测量为请求发起至响应头到达的耗时，含 DNS、连接及 TLS，不宣称为 ICMP 延迟。
- 圆点颜色令牌 `--network-speed-excellent/good/slow/unavailable`：Light 为 `#13862b / #65cd79 / #f6bf38 / #acb9bd`，Dark 为 `#43c763 / #7dd68e / #f6c654 / #77868c`。圆点大小 `--network-speed-dot-size`（8px）、间距 `--network-speed-dot-gap`（3px）。延迟文字“良”使用 `--network-speed-good-foreground`（Light `#267f39`、Dark `#7dd68e`），慢使用 `--network-speed-slow-foreground`（Light `#9a6100`、Dark 映射慢速圆点色），失败复用 `--muted-foreground`，保持文字对比。
- System 跟随根主题。站点表面、hover、按钮 active、disabled、圆点及按钮 focus-visible 复用现有语义令牌，保留按钮可访问名称；Tooltip Portal 限定在 `.network-speed-tooltip` 边界。不增加页面状态栏或轮询。

### 代理检测

- 外网延迟与流量页共用 `NetworkTestCards` 和连续8次测试生命周期：HTTP响应头计时、轻量favicon探测、4秒单次超时、逐站更新、八个圆点、相同阈值和精简Tooltip。站点全部测试、单站重测、右键移除／编辑和空状态沿用同一组件；默认外网站点也允许编辑／移除，v1配置升级后保留原有自定义站点和空列表。外网HTTP与出口元数据共用原有4个网络槽，不增加Win32 Ping线程。
- 代理摘要四个图标取消背景。公网IP、风险、网络类型、地理位置分别使用 `--network-proxy-ip-icon/risk-icon/type-icon/location-icon`，映射既有blue／高对比amber／cyan与主文字混色／purple语义色；已提供风险分时风险图标仍可使用success/warning/destructive语义。值保持原文字颜色，三主题只替换语义令牌。
- 新增检测、重新测试、公网出口重新检测与全局刷新使用有title和可访问名称的静态图标按钮；代理与测速工具栏图标复用 `.icon-button`，disabled、hover、active与focus-visible不改变尺寸。外网重新测试图标按钮保留主要操作蓝底白图标及主操作hover语义，其他普通图标按钮保持中性。全局刷新只反映主动操作的忙碌状态，不再随每秒流量轮询旋转、变灰或闪动。
- 出口来源复用公共Select：自动多源补全、IPPure、Cloudflare、ipwho.is。选择器最大宽度使用 `--network-egress-source-width`（15rem），长文本在容器内截断。手动来源只请求选定服务并用RIPE NCC补充匹配路由前缀／ASN；自动模式合并同一出口的补充信息。不同服务观察到不同IP时分开展示，不拼接不同出口的风险、位置或归属。保留原有全部字段并增加ISP、网络域名、洲／邮编、路由前缀、Cloudflare节点、HTTP／TLS与WARP；明确展示评分和分类来源。
- 网络数据读取期间保持代理页和外网测试入口可操作，以真实“正在检测”状态表达外部任务。未提供风险分或网络分类时展示具体原因；IPv6明确“未评分”，不得用ASN／ISP、系统代理开关、连接成功或缺失值伪造住宅属性、安全结论或0分。

### 3.5 接口捕获工作台

- 接口沿用云文档的中性分栏与文字层级，并限定在接口组件边界内：侧栏标题为 `--api-ui-font-size`（13px）/600，一级导航为 `--api-navigation-font-size`（14px）/500；目录、搜索、页签、紧凑工具与数据表格为 13px，计数及辅助信息为 12px，36px 的主要文字操作为 14px。搜索使用 `--feature-sidebar-search-font-size`（13px）及 `--feature-sidebar-search-icon-size`（16px），图标禁止收缩；侧栏搜索表面为分栏内容背景。普通工具栏图标使用 `--api-action-icon-size`（16px），紧凑文字按钮与图标按钮统一 32px。输入、Select 和搜索仅切换原有 1px 边框，不叠加焦点环；按钮与列表保留键盘焦点。普通图标按钮的 hover/active 不覆盖删除及脚本清空语义。空工作区使用 `--api-empty-icon-size`（24px）图标、标题、说明纵向排列，没有工作标签时不显示空标签栏。单行变量编辑器样式仅作用于 `.collection-variable-input`，不改变其他功能文字。
- 调试筛选按 All、传输类型、HTTP 版本、状态码、内容类型、资源类型水平排列。组间竖线使用 `--capture-filter-divider` 和 `--capture-filter-divider-height`，按组换行，行首不留竖线。单选组再次点击可取消，CSS 和 JS 可多选，与内容类型互斥。集合搜索与菜单外边界对齐，根集合箭头与菜单箭头左对齐。环境变量列表默认 14rem、最小 10rem、最大 45%，右侧编辑区最小 15rem，继续复用 Resizable 的拖拽、键盘及收起功能；折叠与新建同排，搜索独占下一行，防止窄栏将输入与图标压扁。三主题继续消费既有令牌，不修改捕获表格指定选中色、状态色或语法色。

- “历史记录”和“配置”使用现有中性图标按钮，位于左栏顶部“接口”文字同一行的右侧，顺序为历史记录、配置；尺寸使用 `--capture-navigation-action-size`（`--control-height-sm`），保留可访问名称、标题、焦点环和选中优先于悬停的反馈。默认依次显示调试、收藏、集合。打开历史后，入口变为“关闭历史记录”的 X，历史列表取代常规导航，关闭后返回原调试、收藏或集合工作区。配置按钮始终在右侧打开配置页并恢复常规导航。历史列表顶部左侧复用公共 ToggleGroup 的内嵌样式切换“调试 / 接口”，默认接口。右侧同排放批量管理和刷新图标，激活批量管理后在下一行显示全选和删除。历史列表复用 3.4 节中性侧栏令牌，按本地日期折叠，32px 虚拟行显示方法与省略 URL；方法沿用集合方法色。批量管理支持复选、全选（接口为全选已加载记录）与批量删除；调试支持重命名，接口支持打开、复制脱敏 URL 与删除。菜单、重命名及删除确认复用公共组件，选中优先于悬停。右侧复用集合工作区的 Radix Tabs，允许调试和接口历史同时打开、去重、切换和关闭；切换左侧类型或其他功能页保留标签元数据。调试标签直接显示原捕获字段的虚拟表格、搜索和已有详情抽屉。调试和历史捕获的搜索结果共用 `--capture-search-match` 标出命中文字，保留行选中和手动着色。接口标签直接显示方法、URL 与可调整的请求/响应分栏，含参数、头、正文、原始数据。标签复用终端样式，搜索宽度用 `--api-history-search-width`（26rem）；保留所有已打开标签的元数据，仅活动标签挂载数据视图，离开后释放正文缓存，不新增状态栏。
- 配置“历史缓存”复用现有设置页兼容控件和 ElementButton，保留 1 / 7 / 30 天及自定义整数天数，选择器宽度使用 `--capture-history-retention-width`（10rem）。默认 7 天，保存后立即清理过期调试会话；保存成功使用全局 Toast。Light/Dark/System 统一由语义令牌解析。

- 接口左栏复用云文档 ResizablePanel：初始 18rem（`--feature-list-width`），最小 14rem、最大 45%，可拖拽。调试工具栏采用 32px 中性图标按钮并保留标题、可访问名称和完整状态；清空保持删除语义。配置以 44px 高的“HTTPS 证书”页签组织，内容最大 48rem，仅显示状态、名称、信任范围、可换行指纹与操作；不重复展示说明段落。对应令牌为 `--capture-settings-tab-height`、`--capture-settings-width`。

- “接口”使用 `.split-pane-page`；左侧导航沿用 3.4 节云文档分栏配色。调试下方的收藏入口复用当前捕获列表、详情和右键菜单，只展示本次已收藏的数据。调试与收藏独立保留筛选条件，清空全部捕获仅在调试页提供。收藏下方常显集合搜索框，输入时展开目录。搜索框下方是 Radix Collapsible 集合菜单，左侧箭头、黄色文件夹和名称共用触发区，最右侧为独立的新建集合图标按钮。菜单与根集合使用相同的 `--capture-switcher-width`，目录箭头与名称共用整行悬停和选中背景，点击箭头切换展开，点击名称打开内容。菜单、集合和文件夹使用 `--collection-folder-color`，展开和折叠分别显示 FolderOpen 和 Folder，保留键盘焦点和展开状态。历史列表直接位于顶部标题行下方，不嵌套为菜单分支。折叠或切换历史模式均不销毁集合目录实例、已打开工作标签与草稿。集合行右侧提供复用 DropdownMenu 的“新建接口或文件夹”入口与原有配置入口，右键菜单继续可用；目录树复用已有 Ant Design Tree 的受控展开、键盘和虚拟化能力，行高使用 `--collection-row-height`（28px），选中优先于悬停。
- 集合与历史工作标签保留 Radix Tabs 的键盘切换，复用终端 `.terminal-tabs` 和 `.terminal-tab` 的 32px 圆角标签、分隔线、选中背景和关闭图标。悬停、键盘聚焦或选中时显示关闭按钮，未保存标记始终可见。标签栏下方的层级路径复用 PathBreadcrumbs，点击上级进入对应标签，当前项仅标明位置。集合请求历史保留右上角关闭图标和 Esc，省略底部关闭按钮。集合、文件夹和接口定义的保存复用主操作和保存成功 Toast，关闭脏页签及工作区复用全局弹窗保护；不创建页面底部状态栏。真实发生删除清理待完成时，状态放入全局左槽，右槽复用状态栏图标按钮重试原操作；关闭工作区前等待清理完成。
- 集合搜索复用现有 `.search-field`，独占一行。搜索结果以 `--collection-search-method-width` 对齐 HTTP 方法，名称与祖先路径分两行独立省略，滚动条与结果行保留 2px 间距。行高使用 `--collection-search-row-height`（44px）。目录菜单复用 Radix ContextMenu，删除沿用全局破坏性语义。目录显示复用 Ant Design Tree，拖拽复用 7.0.1 节的共享实现，支持放在同行上方、下方或移入目录，悬停可展开有效目录；同时支持 Alt+方向键移动和 Shift+F10 菜单。清空搜索恢复展开及滚动，所有行保留选中优先于悬停规则；选中行的方法文字使用 `--foreground` 保证可读，未选中行保留原有方法语义色。
- 集合、文件夹和接口的共用配置使用第 7.8 节的蓝色下划线页签，包含参数、请求头、脚本、授权。键值表复用公共 Table 与现有输入/复选控件，TanStack Virtual 按 `--collection-grid-row-height`（36px）虚拟化；滚动上限为 `--collection-grid-max-height`（18rem），单元格不增加卡片表面。有效配置预览显示来源和敏感值掩码，右侧向上箭头按钮收起预览。授权类型复用 Select，密码、Token 和敏感键值通过全局 Dialog 表单编辑，正文和按钮沿用统一弹窗语义；确认后只在标签状态保存受保护引用。Python 编辑器复用 TextCodeEditor，初始高度为 `--collection-script-editor-height`（18rem），启用复选框与语言提示同排。右侧的 Python 环境、导入、导出、模板和清空图标复用普通图标按钮；清空使用 `--delete-action-*` 删除语义与全局确认弹窗。替换模板/导入内容使用确认语义。环境对话框复用全局 Dialog、Select 和按钮，宽度沿用 `--capture-settings-width`；解释器路径允许换行，探测/创建状态只在有任务时展示，取消等待资源释放，三主题均使用现有语义令牌。
- HTTP 方法、URL、跟随调试与发送/取消同排，控件使用 `--collection-address-height`（36px）垂直居中。方法选择器的当前值与选项使用同一组 `--collection-method-*` 语义文本色。请求体选择器上下和各区间距统一用 `--collection-body-gap`（12px），设置复选框与右侧首行标题居中对齐。发送按钮使用主操作语义与 `--collection-send-min-width`（5rem）；名称通过目录菜单编辑。下方复用 Resizable 的请求/响应分栏，初始为 60% / 40%，优先保证请求配置空间，请求配置与响应均独立滚动，分隔条保留键盘焦点。配置页签按可用宽度收起多余项，使用公共“更多”菜单；切换后让当前页签保持可见，不用明显的原生横向滚动条占用页签高度。响应复用 TextCodeEditor、Table 与按需加载的 @uiw/react-json-view；有脚本诊断时追加同一套水平页签“脚本输出”，使用已脱敏的只读编辑器，后续无输出时回到响应体，不增加第二套配色或全局状态；正文视图的选中态优先于悬停态；状态码和实际协议在页签右端同排显示，1xx–5xx 分别使用 `--api-response-informational`、`--api-response-success`、`--api-response-redirect`、`--api-response-client-error`、`--api-response-server-error`，无状态码使用中性文字。耗时和大小只在“原始”工具栏左侧显示。
- 集合 HTTP 请求和响应、接口历史详情、WebSocket 请求及接口配置分类均用蓝色下划线页签。响应区沿用调试详情的工具栏高度、表格与搜索样式，Text / JSON / Tree 视图模式保留内嵌切换。Text 保留原文并按内容高亮，JSON 只调整缩进与空白，Tree 的键使用与编辑器相同的 `--api-response-json-key` 配色，值与结构复用现有语法和分栏令牌。搜索、复制图标固定在视图切换行右端。正文和原始内容使用编辑器搜索，响应头与 Tree 在图标左侧展开筛选。保留截断提示和宿主脱敏，省略常驻凭据提示。取消中与释放中禁用重复动作，未发送时显示空状态；有效状态进入全局状态栏，不添加页面底栏。
- WebSocket 复用 HTTP 地址栏与 Resizable 分栏，左侧只显示消息、参数、请求头三个页签；连接时冻结握手字段，消息编辑仍可使用六种格式。右侧消息表复用 Table 与 TanStack Virtual，行高沿用 `--collection-grid-row-height`，列表上限高度沿用 `--collection-grid-max-height`；选中行优先于悬停。消息正文按需读取到只读 TextCodeEditor，二进制支持 Hex/Base64；握手对话框复用全局 Dialog 和 `--capture-settings-width`。连接状态及收发计数进入全局状态栏。
- 集合内输入框和选择器沿用单边框焦点，按钮与复选框保留键盘焦点环。HTTP 请求体、Python 脚本、WS 消息与响应编辑器均选择 TextCodeEditor 的 `document` 表面变体，内容背景映射 `--split-pane-content-background`；集合多行编辑器的活动行与行号使用共享代码行样式。响应复制复用 CopyButton 的图标及状态反馈，标签文字采用屏幕阅读器可读的收起样式，按钮与响应页签各自保留宽度，避免窄栏溢出。
- `--capture-navigation-width` 为 18rem，`--capture-inspector-width` 为 46rem；抽屉最大不超过内容区。`--capture-table-header` 映射 `--split-pane-sidebar-background`，Light/Dark/System 均不增加独立配色。
- 顶部代理地址、端口与启动／暂停／停止／清空同排；代理左侧圆点以 `running` 为准，启动成功后使用 `--capture-running-indicator`（映射绿色 `--success`），暂停时因代理仍运行而保持绿色，停止或未启动时使用中性弱化色；搜索收敛为筛选栏右对齐的图标，点击打开搜索框。横向筛选保留 1xx–5xx，默认 All，不显示“全部版本／全部类型／全部状态”。方法、状态码、服务器 IP、应用程序在各自表头提供下拉复选筛选；菜单只列选项，不重复显示字段标题或“清除筛选”，勾选图标在右侧。同列取并集、跨列取交集，未选择表示不限；点击 All 重置当前页面的搜索、全部分类及字段过滤，保留当前导航。捕获表格使用虚拟滚动，斑马纹按过滤后行索引计算，使用 `--capture-table-stripe`（映射分栏侧栏表面）；捕获数据行选中态使用 `--capture-row-selected-background`（`#d3def6`）和 `--capture-row-selected-foreground`（`#336df4`），Light/Dark/System 均使用用户指定值；选中态优先于悬停、按压、斑马纹及高亮背景，悬停／按压选中行不变色。状态图标和高亮色条保留语义色。删除收藏列，保留详情星标和右键收藏操作；新增应用程序列。表头复用数据库表格原生水平拖拽与 ResizeObserver，同步列宽；观察表格视口的实际可用宽度，未手动调宽时将剩余宽度优先分配给 URL，再分配其他列，填满可用空间；首次鼠标或键盘调宽时快照固定所有当前字段宽度，后续只改变被操作的字段，空余宽度由最右侧无字段的留白区吸收，禁止自动转移到 ID 或其他字段。表格与拖拽区共用最终列宽，避免浏览器额外扩列造成错位。仅表头显示竖分割线，数据行不绘制竖线；表头竖分割线使用 `--capture-column-divider`（映射 `--border-strong`），拖拽区与分割线净距使用 `--capture-column-resize-gap`（2px）；计算列宽时统一计入净距及 1px 分割线。支持方向键与 Shift 调宽，范围 48–1200px。鼠标点击导航、数据行或面板空白不出现焦点框；键盘使用 `--capture-keyboard-focus`（中性强边框）保留焦点反馈。
- 捕获数据行支持左键滑动连续多选、Ctrl/Cmd 加选／切换、Shift 连选和 Space 切换；拖动时不打开详情，靠近视口上下边缘时使用单个 requestAnimationFrame 有界滚动并在结束／取消／卸载时清理。全选、反选及相同域名／路径／URL 作用于当前筛选结果，包含未挂载的虚拟行。右键已选行保留多选，右键未选行改为单选；普通单击继续打开详情。
- 捕获右键菜单复用现有 shadcn/Radix ContextMenu，提供复制 cURL，复制 URL／域名／路径／TSV 行，选择全选／反选／相同域名／相同路径／相同 URL，浏览器打开当前行，重发 1–5 次及“自定义…”，高亮、收藏／取消收藏、删除。批量操作作用于当前筛选中的选中记录；删除只移除会话内捕获数据，沿用删除语义背景和红色文字。高亮使用第 7 节统一颜色菜单；使用 `--capture-highlight-*` 映射既有描述性图标色和 `--capture-highlight-tint`（28%）生成高亮行表面，左侧保留色条；选中行背景／文字使用本节用户指定选中令牌，所有捕获数据行取消鼠标移入的底色变化，普通行、斑马纹、高亮行及选中行移入前后均保持原背景；高亮不遮盖状态图标或焦点反馈。选中数量进入全局状态栏。
- 自定义重发弹窗复用 Radix Dialog、既有 `.field-label` 数字输入和全局 `.dialog-content/.dialog-actions`。标题“重发选项”居中，次数、延时 (ms)、间隔 (ms) 三项按参考图纵向排列，默认 1／0／0，首次打开聚焦并选中次数。弹窗宽度使用 `--capture-replay-dialog-width`（32rem），表单面与输入面分别映射 `--capture-replay-form-background`（muted）、`--capture-replay-input-background`（popover）；颜色、焦点和错误态均沿用语义令牌，支持 Light/Dark/System。底部“取消／重发”沿用全局 32px 语义按钮，不建立专用页脚按钮规则。取消和 Escape 不发送请求；确认时使用打开弹窗时快照的记录，延时等待首次发送，间隔在上一请求完成后开始等待。
- 详情抽屉从筛选按钮组下方的捕获列表区域滑出，顶部不覆盖代理栏和筛选栏。上下分为请求与响应，两区独立标签与滚动；请求区顶部同排放置“总览”等水平标签，右侧依次放置请求方法、收藏、关闭；仅总览标签在下方显示 URL 及其复制按钮，再显示总览内容；其他标签不显示 URL 行。不单独显示“捕获详情”标题行。URL 的 http/https、://、域名、路径分别使用 `--capture-url-scheme`（decorative-green）、`--capture-url-separator`（用户指定黑色 #000000）、`--capture-url-domain`（decorative-purple）、`--capture-url-path`（primary）；分隔符按用户要求保持黑色。
- 抽屉的文本／JSON代码内容搜索复用全局代码编辑器右上浮动搜索面板与大小写、正则开关（只读，不提供替换）；表格及Tree筛选仍在搜索图标左侧同排展开输入框；总览不显示搜索及复制工具栏，其他标签的搜索和复制仍在内容区右上方，工具栏高度统一使用 `--capture-inspector-tools-height`。支持 Enter／Shift+Enter 跳转、Ctrl/Cmd+F 打开此输入框、Escape 先关闭搜索框。原始标签不显示“重建的 HTTP 文本”提示；复用 TextCodeEditor，通过 CodeMirror 视口内标记对 HTTP 方法、HTTP/1.x／2／3 协议、路径、头部键名及 JSON 键着色，复用上述颜色令牌。JSON 与 Tree 切换、Hex 和截断提示仍保留。
- 证书配置复用兼容 ElementButton，主要动作使用设置页蓝色令牌。安装／移除使用全局确认弹窗，支持键盘操作与焦点环；普通工具栏保持中性，收藏仅图标使用收藏语义色。
- 状态与捕获数量进入 AppShell 全局状态栏，不在页面创建底栏。抽屉进场遵循减少动态效果偏好；点击左侧任何非抽屉区域关闭，包括数据行、空白、代理栏、筛选和导航；同一次鼠标手势不立即重新打开详情，下一次单击记录可重新打开。抽屉内部编辑器菜单与搜索保持可操作。URL 展示隐藏协议默认端口但保留非默认端口；服务器 IP 列不展示端口，原始捕获保留连接地址。应用程序仅取当前本机代理连接所属进程名，识别失败显示“未知应用”。

- 集合树、接口历史和接口标签统一使用现有 `--collection-method-*` 方法色。文件夹添加按钮在行悬停、键盘焦点和菜单展开时显示。集合配置仅在右上工具栏提供保存。接口历史按日期折叠，滚动至列表末尾时继续加载。历史详情使用请求调用页的布局和响应查看器，并展示只读快照。

### AI 对话和水平导航

- 我的创作与定时任务共用 `--ai-chat-library-inset`，标题靠左、筛选和搜索靠右，关闭按钮返回会话。窄栏允许筛选换行。日期复用 Ant Design 日期控件，按本地日历日筛选。图片保留正方形卡片，滚动追加。
- 会话标题下方不加分割线。普通控件和拖入目标使用分栏中性悬停、选中和正文令牌，项目指定色和有语义的状态独立保留。输入随内容增长至 `--chat-composer-input-max-height` 后内部滚动。Skill 列表与输入面板同宽，点击消息工具栏的代码差异按钮，在该工具栏下方原位展开与回复正文等宽的面板，再次点击收起。
- 输入框上方的中性附属栏使用 `--ai-chat-dock-height`（默认 36px，原高 45px）。左侧显示工作范围，居中显示文件图标、文件数和增删行数，零值用中性色。右侧待办摘要靠右对齐。工作范围菜单和代码差异弹层遵循同一分栏规范。
- AI 回复的 HTTP(S) 链接、搜索来源和引用使用 [Kibo Glimpse](https://www.kibo-ui.com/components/glimpse)。停留或键盘聚焦 300ms 后显示预览，桌面宿主按需读取网页公开元数据。移出链接和卡片 180ms 后关闭，允许指针跨过间隙。点击和右键操作关闭预览，保留原链接的打开方式。
- 链接卡片受 `--link-preview-width`、`--link-preview-max-height` 和对话可用区域约束，复用 `--popover` 和 `--shadow-popover`。顶部固定显示图标、域名和「打开」，下方独立滚动。站点图标保留原色，使用浅色衬底以兼容深色主题。封面等比缩放，缺图时不留空位。标题和摘要各最多显示两行，加载中或失败时优先展示本轮已有信息，地址兜底隐藏查询串和片段。
- 链接预览以所在主对话或临时侧聊的消息可视区为边界，向内留 8px，与原链接间隔 6px。按完整卡片预留空间，优先下方、上方，再选择可容纳完整宽度的左右侧。空间都不足时选上下余量较大的一侧，限制宽高并在卡片内部滚动。可用高度不足 `--link-preview-compact-height` 时压缩顶栏，标题与摘要排在封面前。输入区伸缩、拖动分隔条和滚动时重新避让，移出可视区时隐藏。只有实际覆盖侧边浏览器时才隐藏其原生视图。
- 回复中的可操作文件和网页保留蓝色下划线，默认在右侧预览。回复文件中的 HTML、HTM 复用沙箱网页预览，渲染静态内容，禁用脚本、联网资源和表单。代码预览和差异编辑器共享文件管理的 TextCodeEditor 文档外观，差异保留增删色。预览只读，外部打开和定位仍由宿主授权。
- 水平导航仅显示切换至另一明暗模式的图标，与设置同用菜单项高度、圆角和交互状态。垂直导航保留跟随系统选项。

## 4. 字体令牌

应用 Chrome 和普通正文使用 Windows-first 的系统无衬线字体；命令、代码和结构化数据继续使用随包自托管的 JetBrains Mono Variable：

```css
:root {
  --font-sans: -apple-system, BlinkMacSystemFont, "Segoe UI", "Microsoft YaHei UI", "Noto Sans", Helvetica, Arial, sans-serif;
  --font-mono: "JetBrains Mono Variable", "Microsoft YaHei UI", ui-monospace, monospace;

  --text-xs: 0.75rem;    /* 12px：说明、Badge */
  --text-sm: 0.8125rem;  /* 13px：紧凑表格、状态栏 */
  --text-model-provider: 0.6875rem; /* 11px：模型选择器供应商分组 */
  --text-base: 0.875rem; /* 14px：应用正文 */
  --text-lg: 1rem;       /* 16px：分区标题 */
  --text-xl: 1.25rem;    /* 20px：页面标题 */
  --text-2xl: 1.5rem;    /* 24px：空状态/关键标题，少量使用 */

  --weight-normal: 400;
  --weight-medium: 500;
  --weight-semibold: 600;
}
```

规则：

- 默认正文为 14px/1.45，数据表格可使用 13px/1.35。
- 模型选择器供应商分组使用超小字号 `--text-model-provider`。终端会话标签与云文档工具栏同用 `--text-sm`，同时保留 Shell SVG、完整 `title` 和可访问名称。
- 页面标题不超过 24px；这不是营销网站，不使用 40px 以上标题。
- 按钮、导航和表头使用 500；主要页面标题使用 600。
- PID、端口、路径、命令、哈希、代码和时间戳使用等宽字体。
- 中文、英文和数字混排不手动增加字间距。
- 普通 UI 优先使用 `Segoe UI` 与 `Microsoft YaHei UI`，不下载或伪装第三方品牌字体。
- JetBrains Mono Variable 只服务于命令、代码、路径和数据，由 `@fontsource-variable/jetbrains-mono` 自托管，不依赖系统预装或外部字体网络。

## 5. 间距、尺寸与圆角

使用 4px 基础网格，保留少量稳定档位：

```css
:root {
  --space-1: 0.25rem; /* 4px */
  --space-2: 0.5rem;  /* 8px */
  --space-3: 0.75rem; /* 12px */
  --space-4: 1rem;    /* 16px */
  --space-5: 1.25rem; /* 20px */
  --space-6: 1.5rem;  /* 24px */
  --space-8: 2rem;    /* 32px */

  --radius-xs: 0.25rem; /* 4px */
  --radius-sm: 0.375rem; /* 6px */
  --radius-md: 0.5rem;   /* 8px */
  --radius-lg: 0.75rem;  /* 12px */
  --radius-full: 9999px;

  --sidebar-width: 15.5rem; /* 248px */
  --sidebar-collapsed-width: 2.8125rem; /* 45px */
  --statusbar-height: 1.75rem; /* 28px */
  --terminal-tab-height: 1.6875rem; /* 27px：工作区分屏标签栏的历史变量 */
  --content-padding: 1rem; /* 16px */
  --control-height: 2.25rem; /* 36px */
  --control-height-sm: 2rem; /* 32px：工具栏与小号控件 */
  --control-disabled-opacity: 0.5;
  --table-row-height: 2.25rem; /* 36px */
  --focus-ring-width: 2px;
  --focus-ring-offset: 2px;
  --focus-ring-inset-offset: -2px;
}

[data-density="compact"] {
  --content-padding: 0.75rem;
  --control-height: 2rem;
  --table-row-height: 2rem;
}
```

规则：

- 默认圆角集中在 6–8px；大面板最多 12px。
- Pill 只用于 Badge、状态和明确的分段筛选，不用于所有按钮。
- 卡片内边距通常 12–16px；复杂 Inspector 可用 20–24px。
- 标准按钮、输入框和 Select 使用 `--control-height`；工具栏与显式小号控件使用 `--control-height-sm`，不得通过组件内固定高度绕过密度切换。
- 普通交互控件的 Disabled 透明度使用 `--control-disabled-opacity`；预览按钮、树展开控制等语义特殊的禁用态可以保留明确例外。
- 禁止随意使用不在令牌中的 5px、10px、18px 等间距。

## 6. 层级与阴影

层级顺序：

```text
background
→ card / sidebar / table-header
→ popover / dropdown
→ dialog + overlay
```

- 普通 Card、Panel、Table 使用表面色 + 1px `--border`，不使用阴影。
- Dropdown、Popover 使用低对比的 1px `--popover-border` 浅灰外框，并可使用一层柔和阴影；禁止边框继承前景色而呈现鲜明黑色或白色。
- Dialog 使用 Overlay、边框和中等阴影。
- 禁止多层彩色阴影、持续发光边框和玻璃拟态。
- Hover 通过表面色变化表达；不要让组件位移或放大。

建议阴影仅保留：

```css
:root {
  --shadow-popover: 0 8px 24px oklch(0.08 0.01 264 / 0.18);
  --shadow-dialog: 0 18px 48px oklch(0.08 0.01 264 / 0.28);
  --z-dialog-overlay: 80;
  --z-dialog: 81;
  --z-popover: 100;
}
```

## 7. 组件规范

- Select、Dropdown Menu、Context Menu、Navigation Menu 统一从 `src/components/ui/` 使用项目内的 shadcn/ui 组件；业务页面不得直接拼装原生 `<select>` 或重复实现 Portal、选中标记、子菜单箭头和通用弹层样式。
- shadcn/ui 组件负责可访问性语义、键盘交互、弹层定位与基础状态；业务样式只补充宽度、密度和具体布局，不覆盖其通用交互状态。
- DropdownMenu 和 ContextMenu 共用菜单项的高亮规则。编辑、重命名、暂停等普通项使用默认样式，图标继承文字颜色。页面上的独立编辑按钮使用 `--edit-action-*`，映射到通用中性高亮与前景。菜单内禁止为单一普通项另设描边、背景或前景色。
- Select、DropdownMenu、ContextMenu、NavigationMenu 和命令菜单使用 `--menu-*` 表面和高亮令牌。普通项悬停及键盘高亮使用 `--menu-item-hover-background` 与 `--menu-item-hover-foreground`。危险项在两种主题下都保留 `--menu-item-destructive-foreground`，高亮时使用 `--menu-item-destructive-hover-background`。警告和成功项默认使用对应前景，高亮时跟随普通项。

### 单选下拉与筛选

- `SelectItem` 和 `DropdownMenuRadioItem` 的文字左对齐，必要的头像或业务图标与文字同侧。左内边距 8px，右侧固定预留 32px。仅当前项在右侧距边 8px 处显示 16px Lucide Check，继承文字色。选中变化不移动正文，禁止左侧圆点。保留选项角色、选中语义、键盘导航和禁用反馈。
- 团队任务记录的任务状态和成员筛选使用中性图标按钮。普通态沿用分栏次级文本色，悬停使用分栏按钮悬停背景，按压、展开及筛选生效时图标采用 `--team-filter-active-foreground`（映射 `--foreground`），背景采用 `--split-pane-item-selected`。保留焦点环，禁用时沿用控件透明度。Light、Dark 和 System 一致，任务进度及执行状态图标保留原语义色。

### 颜色菜单（以云文档为标准）

- 云文档、终端标签、数据库表、接口捕获及接口环境变量的右键及对应更多菜单，颜色／修改颜色／高亮列表统一为：默认、蓝色、青色、绿色、紫色、红色。顺序、文字与色点来自 `src/lib/menu-colors.ts`。AI 对话项目使用第 7.13 节的专用色板，沿用同一菜单组件和交互规则。正文编辑器的字体／背景色工具保留专业色板。
- 菜单复用 shadcn/Radix CheckboxItem 和 ItemIndicator；选中标记与云文档“全部类型”Select 相同，使用 16px Lucide Check、继承菜单文字色，固定右侧 8px，并预留 32px 右内边距。默认、悬停、键盘焦点、按压和选中时不改变布局，禁用态继续使用公共菜单反馈。
- 色点统一为圆形、`--menu-color-swatch-size`（12px），消费 `--decorative-blue/cyan/green/purple/rose`；默认项使用 `--menu-color-default`（映射云文档默认文件夹的 `--decorative-amber`）。Light/Dark/System 跟随全局主题，色点不覆盖菜单文字和选中标记颜色。数据库颜色菜单的勾选按用户要求例外：Light/Dark/System统一使用 `--database-color-check-foreground`（黑色）；数据库表选色后填充菜单项整行背景，移除行尾色点；行表面使用对应描述性颜色与侧栏表面混色，默认/hover比例分别为 `--database-table-color-tint`（18%）和 `--database-table-color-hover-tint`（26%），选中态继续优先使用中性分栏选中表面。
- 捕获及环境变量契约中的 `red` 映射共享色点 `rose`；青色高亮使用 `--capture-highlight-cyan`。历史琥珀、灰、橙、黄色值继续读取和显示，不静默改写；再次选色时使用统一列表。

### 7.0 滚动条（全局规则，云文档先行）

- 禁止使用浏览器或操作系统默认的原生滚动条外观。允许保留滚动容器的原生滚动行为，但必须使用项目自定义样式；也允许复用前端框架的 ScrollArea 或编辑器自带滚动条，不重复实现滚动与拖拽机制。
- 滚动轨道及横纵交汇角必须与所在区域背景一致；优先用 `--ui-scrollbar-track: transparent` 透出实际表面，禁止侧栏、正文、菜单或上传面板出现异色底条。
- 滚动条与列表项保持2px净距，以列表项可见边界（包括悬停、选中背景）到滑块可见边缘为准，统一使用 `--ui-scrollbar-content-gap: 2px`。垂直滚动条在内容侧、水平滚动条在上侧保留透明间隙；8px可见滑块加2px间隙共占10px轨道，通过透明边框与 `background-clip: padding-box` 实现，悬停/拖动时也不得填满间隙，不叠加列表内边距或改变虚拟行坐标。
- 所有方向均不显示滚动条箭头按钮，包括上下箭头、左右箭头及首尾按钮，不得保留空白按钮槽。
- 共享令牌为 `--ui-scrollbar-size`（8px）、`--ui-scrollbar-track`、`--ui-scrollbar-thumb`、`--ui-scrollbar-thumb-hover`、`--ui-scrollbar-thumb-active`；滑块使用 `--radius-full`。滑块从主题的 `--muted-foreground` 混色，默认/悬停或键盘进入/拖动分别为22%/42%/60%，Light/Dark/System共用映射，不增加业务硬编码色。
- WebView2 使用显式 `::-webkit-scrollbar*` 样式，并在此支持分支将 `scrollbar-width` 与 `scrollbar-color` 设为 `auto`，避免标准属性覆盖自定义外观及去箭头规则；其他引擎保留标准细滚动条主题回退。
- 本次先适用于云文档侧栏、置顶列表、主页表格、面包屑、文本/Markdown 编辑区、上传任务和批量结果，以及显式标记的 Portal 菜单。表格/画板继续允许框架自带滚动条。沙箱网页及浏览器内置 PDF/媒体查看器属于独立文档，宿主 CSS 无法跨越该边界，需单独适配，不得将宿主检查视为这些内部区域已验收。
- 保留现有横纵滚动、键盘焦点、虚拟化、稳定槽宽、选中/禁用语义与实例生命周期；样式仅作用于当前接入的组件边界，不直接覆盖全应用。

### 7.0.1 拖拽

- 会话、工作标签、消息队列、模型、PATH、数据库字段、提示词卡片、云文档、终端资产和接口集合共用会话侧栏的拖拽预览。指针移动超过 6px 后显示跟随指针的浮层，浮层仅包含名称和可选图标，源项以 `--drag-source-opacity` 淡化并保留布局占位。浮层使用 `--drag-preview-width`、`--drag-preview-height` 和 Popover 语义令牌，长名称单行省略。排序时相邻项让位，目录落点线或边框使用 `--drag-outline`。
- 共享拖拽容器在开始时保存浮层内容，源项滚出虚拟列表时继续显示，释放或取消时清除。各入口沿用目录、分组、权限和保存规则。可用键盘排序的手柄支持空格起拖、方向键移位和 Escape 取消，工作标签沿用 Radix Tabs 键盘导航。
- 本地文件夹接收文件移动，终端窗格接收路径插入，AI 输入面板接收操作系统文件。本地文件与 Markdown 编辑器选区移动使用同一预览，原生文件拖放显示有效落点。Markdown 编辑器保留原生插入位置。Windows 主 WebView 由前端接收 HTML5 文件事件，未由功能处理的系统文件投放在应用壳拦截。捕获列表的范围选择复用 6px 指针激活距离。
- 可调分栏共用 AI 对话的细线、3 × 32px 胶囊握柄、指针捕获和释放。横向分隔条旋转握柄，鼠标命中区为 16px，`Resizable` 的粗指针命中区为 24px。工作区分屏和本地终端使用隐藏空闲线的样式，悬停或聚焦显示握柄，拖动时强调细线与握柄。各功能保留默认分栏尺寸和键盘操作。预览、落点及分隔条随 Light、Dark 和 System 主题解析。

### 7.1 AppShell

- 空首页直接绘制现有功能区、工作区和状态栏，不显示“正在启动开发者工具箱”等启动文案；Light/Dark/System 继续由全局语义令牌即时生效。Ant Design 的既有主题 Provider 随功能内容加载，并与页面模块并行获取，不阻塞空首页。
- 功能区支持左侧垂直与顶部水平两种布局，用户可在外观设置中持久化切换。垂直 Sidebar 248px、折叠态45px。垂直布局和设置页复用水平布局的自定义标题栏及窗口控制按钮组，按钮组左侧为空白拖动区；水平模式将一级导航与最小化、最大化／还原、关闭按钮放在同一行顶部标题栏，不再叠加系统标题栏。一级入口继续复用 NavigationMenu，悬停或键盘聚焦展开下拉菜单；每个菜单锚定在对应入口下方，子菜单不重复父级名称，底部 StatusBar 28px。
- 顶栏菜单文字使用 `--titlebar-font-size`（13px），单行行高为1；按钮保留上一版的实际宽高：一级入口高度为 `--titlebar-navigation-height`（舒适约25.33px／紧凑约22.67px），左右内边距8px，圆角6px。标签用不可见的15px尺寸占位保留原按钮宽度，实际可见文字13px且居中；占位不进入可访问名称，不使用JS测量或逐项硬编码宽度。
- 顶栏水平菜单按钮之间的可见边界间隙与按钮上沿到顶栏上沿的距离统一为6px，分别使用 `--titlebar-navigation-gap` 与 `--titlebar-navigation-top-gap`；底部同样保留6px。为保持按钮原尺寸，顶栏高度改由“原菜单按钮高度 + 上下各6px”计算，舒适约37.33px／紧凑约34.67px。右侧设置、主题与窗口按钮仍保留原控件高度（舒适约29.33px／紧凑约26.67px），在顶栏垂直居中，原有24px／46px宽度不变。工作标签栏的按钮尺寸不随本次文字和间距调整。
- 顶栏与下方工作标签栏共用 `--workspace-chrome-background`（映射全局内容背景），两行之间不显示分割线，形成连续表面；仅工作标签栏底部保留与正文的分割线。顶栏一级入口仅显示文字，不显示功能图标或下拉箭头，继续复用 NavigationMenu 的展开语义、键盘和下拉菜单能力。下拉菜单内的功能图标保留；导航与主题工具之间继续保留至少32px可拖拽空白。
- 顶部功能菜单不按当前路由显示固定选中背景或蓝色文字，仍由 NavLink 保留 `aria-current`；只在悬停、键盘焦点、按压和菜单展开时显示中性灰反馈。下拉菜单同样不按当前路由增加选中表面。水平和垂直布局的工作标签共用中性灰表面、主文字色和焦点令牌，拖拽及分屏标记沿用该组主题映射。样式限定在 `.workspace-tabs` 内。
- 顶栏设置、主题和窗口按钮的图标统一为 `--titlebar-icon-size`（16px）、`--titlebar-icon-stroke-width`（1.5）与 `--titlebar-foreground`（主文字色）。设置与主题按钮宽度仍为24px；主题选中仅以灰色表面表示，不叠加圆形描边。关闭按钮悬停／按压继续使用既有破坏性语义，其他按钮全部保持中性。
- 顶栏悬停、按压／主题选中分别使用 `--titlebar-control-hover`（映射通用分栏中性悬停表面）与 `--titlebar-control-active`（映射通用分栏中性选中表面）；键盘焦点使用 `--titlebar-focus-ring`（中性强边框）并内收。Light/Dark/System 共用映射，禁用态不应用悬停或按压反馈；不修改全局主色和垂直侧栏主题切换器。
- 窗口边框切换由 AppShell 单一所有者串行更新，仅保留一个在途操作和一个最新目标；关闭保护就绪后才隐藏系统标题栏，切换功能区布局及进出设置页时保持集成，关闭保护失效或 AppShell 卸载时恢复。恢复失败时保留自定义窗口控制，避免窗口失去关闭入口；不轮询、不循环重试。关闭按钮使用现有 CloseRequested 与未保存保护，不直接销毁窗口。
- 主内容滚动与 Sidebar 滚动相互独立。
- Sidebar 使用 `--sidebar-*`，不直接复用 Card 背景硬凑层级。
- 当前导航使用背景 + 前景变化，不依赖左侧彩色粗条。
- 一级功能可折叠；小工具不全部平铺。
- 水平功能区右侧按可用更新（仅有新版本时）、主题切换、设置顺序放置图标按钮；图标按钮必须保留可访问名称与 Tooltip。
- 设置路由替换整个主内容容器，使用独立设置导航，不继承主 Sidebar。
- 设置导航顶部将返回箭头与“设置”标题分离：左侧为 32px 独立 Lucide SVG 返回图标按钮并视觉向左平移 5px，右侧为不可点击的 16px“设置”标题；结合设置导航外层间距后，返回行可见的上下边距均为 8px，并且不显示底部分割线。其下搜索框按分组、菜单名及对应页面的功能点、说明和选项直接过滤，保留分类筛选。正文命中时在菜单名下用 `--settings-search-description` 显示匹配片段，单行溢出省略，悬停可读完整文案。Enter 打开首个结果，清空搜索恢复单行导航。不使用搜索按钮或结果下拉层；搜索框不叠加左右外边距，与菜单项选中背景的左右边界对齐。
- 设置导航浅色表面使用 `--settings-navigation-background: #f4f2f5`，菜单 Hover 使用 #eceaed，Selected 使用 #e9ebf1。分组标题用次要文字色，选中项不加粗。深色模式继续消费对应设置导航语义令牌。
- 主内容区顶部使用单例页面标签；导航到已打开页面时激活原标签，关闭活动标签后选择相邻标签，关闭全部后保留零标签空工作区。标签支持拖动排序与右键菜单，可将一个标签拆分到右侧或下方的单个辅助窗格；分屏比例通过中间分隔条在 25%–75% 范围内调整，替换或关闭分屏时必须同步释放对应页面资源。
- 设置页不占用工作标签；退出设置时恢复进入设置前的工作页面或零标签空工作区。
- 已打开工作标签的页面实例持续挂载，标签切换、分屏位置变化以及进入或退出设置时只切换可见性，不重新初始化页面；仅关闭对应标签或关闭全部时卸载并释放页面资源。
- 全局底部状态栏仅归属当前主工作标签。各功能通过 `useStatusBarTargets` 获取左右插槽，必须在渲染阶段按主路由和内部视图启用状态同步撤下 Portal；隐藏标签、辅助分屏、设置及空工作区不得遗留状态，不依赖关闭标签或卸载页面清理。切回页面恢复原有实时状态，后台任务、编辑草稿与会话继续按各自生命周期保留；不得直接清空插槽DOM或卸载整页来掩盖覆盖。

### 7.2 Button

| Variant | 背景 | 前景 | 用途 |
|---|---|---|---|
| Primary | `--primary`，Hover 使用 `--primary-hover` | `--primary-foreground` | 页面唯一主要动作 |
| Secondary | `--secondary` | `--secondary-foreground` | 普通次要动作 |
| Outline | transparent + `--border` | `--foreground` | 工具栏和并列动作 |
| Ghost | transparent | `--foreground` | 行内、图标和低强调动作 |
| Destructive | `--destructive` | `--destructive-foreground` | 已确认的危险动作 |

- 舒适模式高度 36px，紧凑模式 32px。
- 标准图标按钮为 32px 正方形，必须提供可访问名称和 Tooltip。
- 同一区域只保留一个 Primary。
- Primary 保持蓝色；绿色只用于 Success 和明确的成功结果，不把通用“新建、保存、确认”改成绿色。
- 编辑、删除、测速与已收藏语义按钮必须分别消费 `--edit-action-*`、`--delete-action-*`、`--test-action-*` 与 `--favorite-action-*` 令牌；知识库和设置页已激活的收藏星标统一使用 `--favorite-action-foreground`（亮黄色 `#f6ba2a`），Light/Dark/System 及悬停、按下、焦点状态均不改变图标颜色。Dark/System 深色解析使用深色主题表面与高对比语义前景，禁止沿用浅色主题的淡色背景。
- Disabled 使用 `--control-disabled-opacity` 降低对比度但仍可辨认；不能只移除 Hover。

### 7.3 Input / Select / Search

- 下拉多选项统一在右侧预留勾选位置，文本从左侧对齐。

- 使用 `--card` 或透明背景，边框为 `--input`。
- Input、Textarea、Select、Search 及复用输入框外观的编辑器遵循云文档侧栏搜索框的单层焦点规则。仅将原有 1px `--input` 边框切换为 `--ring`，并清除额外的 `outline` 与 `box-shadow`，禁止叠加成双层蓝色框线。非输入类交互控件继续使用 `--focus-ring-width`。
- 原生搜索与公共代码编辑器的 Placeholder 使用 `--input-placeholder-foreground`（映射 `--muted-foreground`），不叠加浏览器默认透明度；Light/Dark/System 共用同一语义映射。单行代码输入的文字在既有控件高度内垂直居中，不额外撑高 URL 或参数表格行。
- `aria-invalid="true"` 的错误状态统一将同一条 1px 边框切换为 `--destructive`，不得叠加第二层焦点环，并显示具体原因。
- 必填字段在标签后使用 `--destructive` 的 `*` 标记；提交时为每个缺失字段分别在控件下方显示具体错误，不以一条笼统提示替代字段级反馈。
- 命令面板搜索框可以无外边框，但必须与结果区有分隔线。
- 标准高度跟随 `--control-height`。
- 云文档侧栏、AI 会话、定时任务与设置的搜索框统一复用 `.search-field`。输入与占位文字为 13px，放大镜 16px，清空按钮 24px。外框使用 `--radius-sm` 和 `--split-pane-content-background`。AI 会话保留收起开关和键盘行为。

### 数据库与云文档组件对照验收（2026-11-07）

- 两页侧栏搜索复用 `SearchField` 和 `.feature-sidebar-search`：高度 `--feature-sidebar-search-height` 映射 `--control-height`，舒适36px、紧凑32px；输入13px、搜索图标16px、清空按钮24px。保留统一清空按钮，隐藏search类型输入的浏览器原生清空图标，避免重复入口。不得再以数据库专用高度覆盖。
- 数据库“命令行界面”和云文档“主页”复用 `.feature-sidebar-menu`：14px文字、19px图标、8px内边距，按同一文字行高自然撑高；搜索和菜单必须分别在舒适/紧凑及四种主题解析下比较实际尺寸。
- 树层级缩进共用 `--feature-sidebar-tree-indent`（16px），对象图标18px；12px是展开箭头及叶节点箭头占位的尺寸，不能误作层级缩进。文件图标的原始彩色资源保持不变。
- 选中字段、索引、外键即显示对应减号移除图标；点击、键盘聚焦和右键选中保持一致。加号与减号使用相同28px中性图标按钮，default、hover、active、focus-visible、disabled均不出现红色。移除仅改设计草稿，保存仍沿用原有预览/确认流程。
- 检查实际生效的高度、字号、图标、padding、gap、末行边框和状态颜色，覆盖局部高优先级CSS、公共组件默认类以及父容器内边距。不能以几个关键尺寸通过推断整页组件已全部一致；验收报告逐项对应证据和未验证范围。

### 7.4 DataGrid / Table

- 表头使用 `--table-header`，面板外框使用 `--border`，内部行分隔优先使用 `--border-subtle`。公共Table的每一条真实数据行（含末行）保留 `--table-row-divider-width`（1px）底部分割线；页面不得用last-child移除。虚拟占位行不绘制分割线。
- Hover 使用 `--table-row-hover`，Selected 使用 `--table-row-selected`。
- 实际数据行的悬停和选中分别映射到云文档的 `--split-pane-item-hover` 和 `--split-pane-item-selected`。选中优先，虚拟占位行透明。
- 数字右对齐；名称和路径左对齐；状态列保持固定宽度。
- 模型池表格必须使用固定列布局，列宽不得随当前分页数据重新计算；供应商 API 格式保持单行并在列宽不足时省略，禁止长协议名称改变分页间的列宽和行高。
- PID、端口、耗时、大小使用 Tabular Numbers 或等宽字体。
- 行内危险操作默认隐藏在 More 菜单，除非是当前页面核心动作。
- 大量数据使用虚拟列表，不能通过缩小字号塞入更多内容。

### 7.5 Card / Panel / Inspector

- Card 使用 `--card` + `--border`，圆角 8px。
- 工作区优先使用连续 Panel 和分隔线，不把每段内容都包成浮动卡片。
- Inspector 标题、内容、操作区分层，底部危险操作单独分组。
- 端口与进程 Inspector 将服务用途和精简后的识别依据并入进程信息，不再创建重复区块；停止操作最多显示“停止进程”主按钮和一个更多方式菜单，强制结束与结束进程树保留在菜单中并继续执行预检确认。
- 空状态可以放在 Card 内，但不使用大插画占据主要空间。

### 7.6 CommandPalette

- 使用居中浮层，宽度建议 640–720px，最大高度不超过可用窗口的 70%。
- 搜索区、结果区、上下文动作区清晰分隔。
- 选中行使用 `--accent` / `--accent-foreground`。
- 快捷键使用 Keycap：4px 圆角、等宽字体、`--code-background`。
- 命令名优先，说明次级，快捷键靠右。
- 危险命令不能在面板内直接无确认执行。

### 7.7 Dialog / PermissionDialog

- 普通 Dialog 最大宽度 520px；复杂预检/Diff 可扩展到 720px。
- 标题明确动作，正文明确对象和影响。
- Footer 右对齐：取消在前，确认在后。
- 所有页面的 Dialog Footer 操作按钮统一为 32px 高、22px 行高、`4px 11px` 内边距、14px 字号、6px 圆角和至少 80px 宽。确认、保存、替换、粘贴等确认语义使用 `--primary` 蓝底白字与透明边框；取消、关闭等取消语义使用透明背景，浅色模式为黑字和 `#d0d7de` 边框，深色模式为白字和 `#505050` 边框；删除、放弃未保存更改等破坏性语义使用 `#e7594a` 红底白字与透明边框。样式由统一 Dialog 内容与 Footer 结构提供，不得按功能页面建立专用选择器，也不得影响 ContextMenu、DropdownMenu。
- 危险操作使用 Destructive，不把危险按钮伪装成 Primary。
- 关闭后焦点返回触发点。

#### 更新与安装

- 默认隐藏更新图标，不预留空位。发现可用版本时，桌面主题按钮左侧显示 Lucide CircleArrowDown，图标使用 `--release-update-available`，映射 `--success`，提示和可访问名称同步显示版本。垂直布局将入口放在侧栏底部主题菜单内，折叠时保留图标入口。
- 设置 → 通用 → 关于展示当前版本，复用设置分组、设置行与主操作 ElementButton。点击“检查更新”打开同一更新面板。安装版直接读取公开发行记录，不显示登录或凭据配置入口。
- 更新面板复用 Radix Dialog、Tabs 与全局弹窗按钮。使用 `--release-update-dialog-width`（720px）与 `--release-update-notes-height`（352px），更新说明区域共享滚动条令牌。面板内可查看当前版本、候选说明，并分页读取 GitHub 历史更新日志。
- 更新说明与历史日志独立滚动。检查、备份、下载、校验、准备重启和错误反馈位于日志与底部操作之间。下载时切换页签仍显示进度，左侧为阶段，右侧以等宽数字显示已写入大小、总大小和百分比。复用 Radix Progress 和 `--release-update-progress-*` 令牌，未获取总量前不显示百分比，减少动态模式下关闭等待动画。
- Light、Dark 与 System 解析使用现有背景、边框、焦点环和禁用态令牌。当前标签表面使用 `--split-pane-item-selected`，在悬停时保留选中态。

### 7.8 Tabs / Badge / Status

- 固定水平单选切换默认参照系统网络的「实时流量」。面板用 `ResponsiveTabs`，模式及范围用 `ToggleGroup`，两者默认共用 `.ui-segments`。保留原有角色、选中语义与方向键行为。页签按内容宽度测量并保留更多菜单，固定范围等宽。业务层只处理外侧布局、计数和溢出。
- `ResponsiveTabs.List` 可选 `variant="underline"`，适用于接口内容和配置。标签间距使用 `--tabs-underline-gap`，选中项保持透明背景，用 `--tabs-underline-width`（2px）和 `--tabs-underline-color`（主蓝色）标明底边。两种样式共用键盘导航、禁用状态和溢出菜单。
- 常规轨道高 `--control-height-sm`，全局状态栏内的图标组按 `--statusbar-height` 减去 `--space-1` 适配。轨道内缩 `--segment-inset`，使用 `--border`、`--radius-sm` 和 `--segment-track`。文字用 `--text-xs`，选中项用 `--weight-semibold`、`--segment-selected` 和 `--segment-selected-shadow`。悬停不遮盖选中块。支持锚点定位时选中块随当前项滑动，减少动态效果时立即切换。键盘焦点只属于当前按钮，禁用项无交互反馈。
- 可关闭的文档、终端和工作区标签保留自己的标签栏。多选和垂直列表保留原语义。缩略图、独立筛选标签和动态任务列表使用 `variant="plain"`。
- “设置 → 外观 → 布局”中的功能区选项为“垂直”和“水平”。“使用标签页”默认开启，两种布局共用该偏好，修改后立即生效并保存在本机。开启时工作标签栏高度为 `--workspace-tab-bar-height`。关闭后移除整行，用户通过功能区切换页面，保留已打开页面和已有分屏，不影响工具内部的标签页。
- 工作标签位于功能区与内容页之间。标签之间保留 `--workspace-tab-gap`（6px），未选中项透明，短竖线置于间距中央。悬停和按压使用 `--workspace-tab-hover-background`，选中使用 `--workspace-tab-selected-background` 并保持优先。焦点环使用 `--workspace-tab-focus-ring`。图标、名称和关闭按钮保持单行，单个关闭按钮复用所在标签的表面。支持键盘方向键切换、拖动排序、单个关闭及右键上下文操作，并在最右侧固定提供带可访问名称的简约 SVG“关闭全部”图标按钮。拖动标签不得激活目标标签，拖动过程的高频状态只能影响标签栏，不得触发工作页面树重渲染。
- 固定功能页签只在实际宽度不足时显示“更多”。外层测量区占满扣除同排操作后的可用空间，内层分段背景贴合内容。以同一精度比较整组标签、间距、内边距与边框，恰好放下时全部展示。收起后仍测量完整标签，扩宽时立即恢复。系统 → 网络的「流量与配置」「代理检测」在 320px 右栏及宽栏均保持带背景水平排列。由 `pnpm check:tabs` 检查。
- 可关闭的动态工作标签不限制打开数量，仅在可用宽度不足时收起溢出项，扩宽后自动展开。保留当前页签，未显示项进入可用键盘操作的“更多”菜单。共享尺寸使用 `--tab-strip-min-width`、`--tab-strip-more-width` 和 `--tab-strip-gap`。主工作标签的最小宽度使用 `--workspace-tab-min-width`。
- Badge 高度 20–24px，字号 12px，圆角 4px 或 Pill。
- 模型池分类与能力 Badge 使用 `--model-tag-*` 表面和对比令牌；分类按文本、多模态、图像、向量、重排序使用中性、紫、玫红、青、琥珀色语义，能力按视觉理解、结构化输出、工具调用使用紫、绿、蓝色语义，每行最多排列两个能力标签。Light 使用浅色染色表面与深色语义前景；Dark/System 深色使用深色染色表面与明亮语义前景，禁止沿用浅色高亮背景。
- Success、Warning、Destructive、Info 分别使用对应语义令牌。
- 状态不能只靠颜色；必须配合文字或图标。

### 7.9 Terminal / Editor / Code

- 终端页沿用第 3.4 节云文档左右布局。左侧是本地与 SSH 资产树，中间是资产列表或可上下、左右混合拆分的终端，右侧工具栏依次为历史命令、文件、文件传输、上下分屏、左右分屏、广播输入，底部折叠或展开上次面板。广播只向勾选的在线连接发送命令。左栏用 Resizable，默认 18rem、最小 14rem、最大 45%，使用 8px 内边距、4px 间隔和 44px 标题行。常驻搜索与列表搜索都使用共享 `.feature-sidebar-search` 和清空按钮，常规高度 36px，紧凑模式 32px。
- 左栏树复用 `--cloud-list-row-height`（36px）和 `--cloud-list-row-gap`（2px），Ant Tree 虚拟步长 38px。层级缩进 16px，行首展开箭头 12px，图标 18px，图标与名称间隔 5px，行圆角 6px。行内按钮保持透明，选中优先于悬停。目录、终端和 SSH 图标使用 amber、blue 和 cyan 装饰色，保留多级目录、拖拽、定位、全收缩及悬停创建菜单。
- 左侧终端资产树的目录、本地终端和 SSH 行在右侧为“更多”预留 `--terminal-asset-action-size`（28px）。移入整行、键盘聚焦或菜单打开时显示横向三点，移出且失焦后隐藏。按钮背景透明，名称不因显隐跳动。按钮与右键共用当前资产的操作，点击按钮不切换目录、启动会话或触发拖拽。
- 资产列表沿用云文档主页的内容背景、20px 边距与间隔、13px 字号、吸顶表头和水平细分隔线。列菜单支持拖动排序和显隐，默认七列表格以 `--terminal-asset-table-min-width`（57.5rem）为下限，按名称、延迟、Host、User、创建时间、到期时间、备注排列。虚拟列表步长与 `--terminal-asset-row-height`（52px）一致，窄窗工具栏换行，表格独立横向滚动。资产树和表格共用选中项、打开与右键菜单，延迟与连接状态沿用宿主回执。
- 标签栏首项固定为“资产列表”。工具栏高度为 `--feature-header-height`（44px），标签与图标按钮高度为 `--control-height-sm`（32px）。右侧文件区路径栏映射侧栏与内容表面，文件表保留 `--terminal-file-row-height`（32px）紧凑行，表头与行对齐，文件图标保留原色。资产树、表格、文件区、菜单、弹层和文件编辑器遵循第 7.0 节，Ant Tree 与 xterm 自绘滚动条按 `--terminal-scrollbar-width` 预留 8px 滑块加 2px 净距。
- 文件传输占用终端内容区，保留资产栏、会话标签和工具栏。左侧为本机，右侧为当前 SSH 主机。两栏默认等宽，使用 Resizable，支持拖动分隔条、方向键调节和双击复位。两侧的目录树、路径与列表独立导航，沿用第 3.4 节的分栏、悬停与选中令牌。跨栏拖放以落点目录为准。文件列表使用实心文件夹和无分隔线行，分别由 `--terminal-transfer-folder` 与 `--terminal-transfer-row-divider` 控制。目录树保留轮廓图标。
- 设置按钮打开传输中心，宽度使用 `--terminal-transfer-center-width`。状态分组复用 ResponsiveTabs，含“失败”在内的六项在弹窗中并排显示，当前分组使用主色背景和白色文字。上传标签使用 `--terminal-transfer-direction` 和 `--terminal-transfer-highlight`，下载标签使用绿色 `--terminal-transfer-download` 和 `--terminal-transfer-download-foreground`。进度轨道使用 `--terminal-transfer-track`。完成行显示绿色圆勾、用时和结束日期时间，下载完成后在删除按钮左侧提供打开对应文件夹的操作。悬停或键盘聚焦时优先在记录下方显示 Glimpse 详情，宽度使用 `--terminal-transfer-details-width`。关闭弹窗保留传输，清空记录只影响已结束的条目。
- 目录路径栏常驻刷新按钮，初次读取失败时提供刷新操作。SSH 右键文件传输弹窗宽度使用 `--terminal-transfer-width`（40rem），协议和方向各用一行等宽分段选项，复用通用弹窗底部操作区。
- 仅在终端工作区将 `--terminal-background` 和 `--terminal-foreground` 映射到内容背景和正文前景，xterm 从实际宿主读取并跟随 Light/Dark/System 切换。保留终端等宽字体、ANSI 色、选区、光标、输入与会话生命周期。数据库和 AI 对话嵌入窗格继续使用自己的主题边界。终端文件编辑窗口沿用云文档正文画布、当前行和行号令牌，保留单个 CodeMirror 实例与独立文件缓冲区。
- 默认打开资产列表；打开该视图不启动终端进程，已打开终端切换到资产列表时保持会话。关闭最后一个终端标签后回到资产列表，不自动创建替代进程。
- 会话颜色使用 `--session-blue/cyan/green/amber/purple/rose` 与当前表面色混合后填充整个标签背景；`none` 使用分栏的普通、悬停与选中状态。颜色不是 Shell 类型标识，PowerShell、CMD、WSL 使用对应的彩色 SVG 图标。资产编辑可用装饰色令牌调整树、列表、标签和分屏图标，SSH 校验方式采用水平带图标单选组。
- 终端标签只显示 Shell SVG、名称和右侧关闭按钮，内容间距使用 4px、左右内边距使用 4–8px；分屏、关闭当前分屏、重命名、颜色和关闭收纳在右键菜单，禁止额外放置省略号或独立分屏按钮。
- 快速新建和自动标题只使用 `PowerShell`、`CMD`、`WSL`；从资产打开的标签使用资产名称，用户主动重命名的标题不被自动覆盖。
- 终端页在右侧滑出面板显示活动窗格历史，分屏时不遮挡输出。AI 项目终端的历史入口悬浮在输出右上角，使用 `--terminal-history-inset`，不为按钮预留行或缩小终端网格。两处共用历史查询和保存后的更新。嵌入终端使用 Hover Card 展示当前 Shell 历史组的最近 20 条命令，点击只插入当前光标位置，不自动执行。
- PowerShell 7 与 Windows PowerShell 共享一个历史组，CMD 与 WSL 各自隔离；持久化历史仅保存规范化后的命令文本，不持久化或回放终端输出快照。
- 终端正文支持 `Ctrl + 鼠标滚轮` 按 1px 步长在 9–24px 范围内缩放字体；每次变化需重新 Fit 并同步 PTY 行列数。窗格宽度变化时，普通缓冲区按新列数重排软换行，保留硬换行和会话内容，不回放输出。
- 终端分屏常显可拖动分隔线，每个窗格顶部显示连接摘要和关闭按钮，活动窗格标题采用分栏选中背景。非活动窗格仍可读，不降低正文透明度。
- WSL 使用当前交互 Bash 的 Prompt Hook 同步真实目录，不额外启动轮询或常驻探测进程；不支持的命令块和退出码保持关闭，不伪造能力。
- 主终端每个窗格最多保留 5,000 行 normal-buffer scrollback（8 个会话合计上限 40,000 行）；alternate-buffer TUI 可在内存中额外保留最多 5,000 行、1,000,000 字符再加当前一屏的尽力式屏幕捕获。实时模式的普通滚轮始终交给 TUI，用户通过 `Shift + 滚轮` 或显式入口进入只读捕获；滚到底部、按 `Esc` 或点击“返回实时”后恢复 TUI。xterm 明确上报的逐行滚屏直接写入固定容量环，原地重绘的帧推断仅按可见窗格最高 10Hz、隐藏窗格最高 1Hz 执行；不得按 Codex、Claude Code、Gemini CLI 等命令名改写用户输入或配置。
- 多行粘贴预览使用等宽可编辑文本区；会执行内容的 CMD/WSL 继续显示明确警告文案，但确认按钮遵循全局弹窗确认语义使用 Primary。
- 文件浏览区使用可直接输入并提交的受控路径栏，上一条/下一条仅遍历最多 50 条会话内路径历史；路径必须由后端在当前授权 Scope 内解析，不允许前端将任意路径转换为文件句柄。
- 终端文件树中文件夹与上级目录图标固定为 `--terminal-file-icon-size`，调整面板或列宽只让名称省略。目录读取沿用骨架与刷新按钮，刷新期间保留已有统计，不显示缓存、读取方式或刷新文案。
- 文件表格固定使用 32px 紧凑行高和 13px 字号，常规终端工作区至少容纳 18 行；目录始终优先，并提供名称、修改时间、大小排序。
- 本地终端文件树条目右键菜单顶部使用“定位、粘贴、剪切、复制”四列 SVG 快捷操作；正文依次提供打开、编辑、刷新、重命名和删除，复制路径、新建文件夹、新建文件收纳在“更多”子菜单。粘贴只保留一个入口，重名冲突自动保留两份，不提供覆盖或跳过分支。
- 后端在每次目录列表响应中返回实际可进入的父目录；仅当该值存在时，首行显示 `..` 并允许双击返回。前端禁止通过默认启动目录、盘符文本或路径字符串自行猜测父目录。
- 文件夹大小只允许点击大小列图标后按需统计，点击后必须立即显示加载反馈；禁止在列表加载或汇总时递归扫描。
- 文件管理保留 vscode-icons 离线目录映射，普通文件继续按文件名与扩展名显示彩色图标。其他功能的目录统一使用 Lucide 线性 Folder 和 FolderOpen，折叠和展开状态跟随实际树节点或子菜单，拖拽预览保持相同形态。目录默认使用 `--folder-icon-foreground`，保留项目与云文档自选颜色。打开、上传、新建等动作保留对应的线性操作图标。列表默认 18px，预览头部 24px，文件管理网格 32px。
- CodeMirror 主题从通用和 Code tokens 映射，不复制硬编码配色。
- 文件浏览器双击普通文件时打开单例文本编辑器窗口；窗口复用一个 CodeMirror View，按已打开的文件保留独立缓冲区，不为每个文件创建 WebView 或后台任务。
- 编辑器标签在文件名前显示读取中、已保存、未保存、保存中或错误状态；关闭含未保存内容的标签或窗口前必须确认。
- 文本读取和保存继续使用当前目录 Scope 内的 `entryRef`，首版仅支持最大 4MB 的 UTF-8/UTF-8 BOM 文件，并通过 revision 拒绝覆盖外部修改。
- 文本编辑器可通过标题栏拖动，操作按钮不触发拖动。初始宽度根据文件树实际宽度预留右侧空间，缩小窗口后仍能操作标题栏。路径位于编辑器内部底部状态栏左侧，长路径省略、悬停显示全文，右侧保留保存状态、识别的语言和实际 UTF-8／UTF-8 BOM 编码，窄窗口优先收起快捷键提示。
- 终端本地与 SSH 文件复用公共编辑器的 CodeMirror 语言库，按文件名或扩展名加载当前标签的语法支持。未知类型或加载失败时保持纯文本可编辑。高亮复用 `--editor-code-keyword`、`--editor-code-call` 与通用语义色。切换标签保留各自的文档与历史，异步加载完成不得影响其他标签。
- 文本编辑器提供 `Ctrl+F` 搜索、`Ctrl+S` 保存及对应工具栏入口。CodeMirror View、拖动监听和搜索面板随编辑器窗口关闭统一销毁。
- 行号使用 `--code-line-number`，非活动文本使用 `--muted-foreground`。
- 日志级别可使用语义色，但大段正文保持中性前景色。

### 7.10 Toast / Progress / Empty / Error

- Toast 用于短反馈，不承载长错误详情。
- 所有 Toast 全局固定在顶部居中展示，Toast 顶边固定在窗口高度的 15% 位置（`top: 15vh`），不得由业务调用单独覆盖。所有 Toast 统一使用紧凑的图标加文本样式与中性表面：浅色主题使用白色，深色主题映射为对应的深色 `--popover`；标题统一使用主文本色，说明文字使用 `--muted-foreground`。成功图标固定使用绿色 `--success`，信息、警告和错误也分别使用各自的图标语义色，语义色默认不作用于背景和正文；只有会影响数据保存或核心功能可用性的严重警告、错误，才通过统一严重级别样式额外增加 3px 左侧语义色边框。
- 用户主动触发表单保存成功后（包括同一保存动作执行的新建或更新），统一复用全局 Sonner 的保存成功反馈入口；保存成功 Toast 仅保留成功图标与单行简短文本，不显示关闭按钮，约 1.8 秒后自动消失。后台自动保存不得反复弹出 Toast，错误、删除、复制等反馈继续按各自语义处理并使用全局顶部居中位置。
- AI 文本对话的消息已发出或重新生成开始后，除用户主动取消外，所有生成失败都必须保留消息失败状态并显示全局 Toast，不得再在输入面板上方重复显示内嵌失败警告。Toast 标题须按稳定错误码区分超时、网络连接、限流、服务不可用、上下文超限、鉴权失败、请求拒绝、无效响应等原因；`retryable: true` 使用警告语义，不可重试或未知的严重失败使用错误语义及统一的 3px 严重侧边条，后端脱敏消息作为说明文字。
- 长任务在页面或任务中心显示进度、取消和终态。
- Empty State 包含原因和一个最相关动作，不展示营销式插画。
- Error State 显示可操作信息和 request ID；技术详情折叠。
- Loading 优先使用 Skeleton 或局部 Progress，避免全屏 Spinner。

### 通知

- 设置的「通用 → 通知」复用 SettingsGroup、SettingsRow 和 Switch，按 Agent 任务、云文档同步、知识库文档处理分别控制 Windows 完成通知。开关默认开启，切换后立即保存。关闭只阻止对应任务完成时发送系统通知，保留任务执行、应用内反馈与其他通知。

### 7.10.1 开发者模式

- 设置的「开发者模式」使用通用设置行、Switch、按钮和 Table。日志列表显示时间、级别及执行位置，错误栈按行展开，分享用的日志通过系统保存对话框导出。日志查看与导出都使用同一份已脱敏记录。
- 日程模拟开关放在开发者模式页面。日程页面显示只读的模拟状态，并保留模拟数据专用的重置动作。个人与模拟日程分别保存。

### 7.11 AI 设置

- 新增模型供应商按第二版预览采用三行平台、两列账号类型与名称/协议表单。图标入口展开原有图标字段。单栏宽度取 `--provider-form-width`，连接成功后在同一弹窗右侧增加 `--provider-catalog-width`，不受普通小弹窗宽度限制。鉴权方式使用公共水平分段控件，目录选中背景优先于悬停。底部左侧测试，右侧沿用统一取消、保存操作。

- 智能体配置复用设置行、模型选择器和编辑弹窗。执行权限与输入框同步，三级协作模型可分别沿用主模型。选择器复用对话模型搜索框与模型池高级筛选，常驻供应商、模型类型下拉框，显示名称、ID、供应商、类别、协议、上下文及能力。列表沿用设置页分页大小，底部保留“沿用主模型”，选择器高度受视口与 `--settings-agent-model-height` 限制。Agent 运行参数弹窗以固定键、当前值、中文说明、单位、范围和默认值分组展示，支持按键名和说明搜索、逐项或整体恢复默认。命令环境变量单独编辑，按键、值、描述排列，窄窗口分行。保存后随下次执行生效。用户级 AGENT.md 在多行输入框中编辑。

- 设置页的分页和底部操作行固定在内容区下方，正文独立滚动。分页与正文共用 `--settings-content-width` 和 `--settings-content-inset` 对齐。MCP 市场保留内部虚拟列表滚动。
- 设置采用固定侧栏与居中单列（`--settings-content-width`），分组标题下使用细线；偏好行左侧说明、右侧控件，主题用缩略图。侧栏浅色悬停 #eceaed，选中背景优先。
- 简单偏好即时生效。复杂配置以图标、名称、摘要及中性的配置入口排列，名称也可打开编辑。更多菜单只展示额外操作，右键菜单保留配置入口。列表省略“已配置”，保留缺少凭据、默认与测试结果。编辑弹窗的次要说明采用 `--settings-editor-hint`。拖拽手柄仅悬停、键盘聚焦或拖动中可见。弹窗内只保留一处保存，失败保留草稿，反馈复用全局 Toast。

- AI 管理入口只放在独立设置导航中，使用“AI → 模型供应商 / 模型池”二级结构，不在主 Sidebar 重复增加入口。
- 设置侧栏按通用、AI、知识库分组。知识库下排列向量数据库引擎和解析引擎。AI 只保留一个插件入口，插件页用水平页签切换 MCP 和已安装的 Skills，复用模型参数的分段样式。MCP 市场由插件页进入，浏览期间侧栏仍选中插件。
- MCP 安装面板将本地参数、远程访问方式和服务商说明分开。配置页的连接提示和授权区之间使用 `--mcp-setup-gap`。浏览器授权等待期间保留重新打开、复制登录链接及取消操作，禁用冲突的测试和保存操作。
- MCP 市场列表中，服务类型与单行描述对齐，下载量和 Star 数与更新日期同排居中。描述溢出时只在右端按 `--mcp-market-description-fade` 渐隐，保留悬停查看全文。已安装徽章使用 `--mcp-market-installed-background` 和 `--mcp-market-installed-foreground` 绿色成功状态令牌，其他徽章保持中性。
- 连接、解析、搜索及翻译的配置按钮使用对应服务的本地图标。弹窗标题与默认供应商选择器沿用相同图标，深色主题下深色标志可使用 `--settings-brand-light-surface` 衬底。搜索、正文解析和翻译的测试菜单统一写作“测试调用”。
- 向量数据库引擎使用单列列表，各连接表单在弹窗内编辑。配置名称输入框右侧仅保留垂直居中的「默认引擎」复选框（--settings-default-check-size），随保存生效。首个引擎和当前默认引擎保持勾选。模型池保留模型主图标，供应商名称前不加图标。
- 模型池每行图标前显示独立复选框。筛选条件切换后默认勾选匹配的可测试模型，跨页保留手动选择，图像模型禁用。批量测试按启动时的勾选列表执行。测试进度弹窗复用 Dialog 和远端模型虚拟列表，列表高度随内容增长至 `--remote-model-list-max-height`，使用 `--model-test-progress-height` 和 `--model-test-row-height`，显示等待、测试中、可用、不可用和失败原因。隐藏进度后可从模型池重开。
- 远端模型目录只在弹窗内临时展示，超过可视区域必须虚拟化。使用标题栏关闭图标或 Escape 退出，底部只在可跳转时显示“前往模型池”。
- 供应商与模型的 LobeHub 品牌图标优先使用官方 `Color` 版本；没有 `Color` 版本时使用带品牌背景色的 `Avatar`，禁止统一渲染为继承正文颜色的黑白 `Mono` 图标。使用白色字形的 Kimi 彩色图标在两种主题下均采用 `--settings-brand-dark-surface` 衬底。
- 凭据编辑复用 SecretField。密钥默认仅显示前 6 后 4 个真实字符，短于 11 个字符时全遮盖。支持主动查看、隐藏和复制完整密钥。密码与私钥口令全遮盖，只允许主动查看，禁止复制、剪切与拖出。已保存原值按字段读取，只读回显与修改草稿分开，隐藏、失焦离窗与关闭后清除回显。原值不进入 Query 缓存、全局状态、日志或 Toast。
- 主动切换到多模态时勾选全部能力，重新打开沿用已保存选择。标准参数和 extra_body 使用第 7.8 节的水平分段页签。标准参数使用滑杆与精确输入，留空保持默认。轨道使用 `--settings-parameter-track`，输入宽度使用 `--settings-parameter-input-width`。
- 模型高级配置按基础信息、标准生成参数和 `extra_body` 参数分区；不提供思考推理、内置工具或厂商预设入口，图像、向量、重排序模型不显示无关文本生成字段。
- `extra_body` 使用紧凑的参数树。参数、Object 键和 Array 元素的可选中文描述由名称框内靠右的图标按钮打开浮层编辑。按钮与输入框同处一个网格单元，右对齐并为文字预留空间。描述按钮在未填、已填、悬停、按下、聚焦和浮层打开时均保持透明背景，使用图标颜色区分状态，并保留键盘焦点环。移除按钮保持中性。复制和粘贴保留类型、嵌套、描述及选择默认值。粘贴到已有配置时确认替换，保存模型后生效。
- 默认模型必须同时用文字和 Star 图标标识；模型使用专用手柄在同一使用场景内进行可排序拖拽，拖动时使用 7.0.1 节的模型名称浮层，相邻项实时让位，松开后持久化最终顺序。
- JSON 与候选项编辑区使用代码字体和语义表面色；空状态说明参数按需添加，参数达到上限时明确禁用添加动作。
- Select、DropdownMenu、ContextMenu 等 Portal 浮层统一使用 `--z-popover`，必须高于 `--z-dialog` 与 `--z-dialog-overlay`；禁止让弹窗内的供应商、模型分类或参数类型菜单落到遮罩层下方。

- MinerU 配置复用设置弹窗、服务图标、ToggleGroup、SecretField 和 Select。 列表和弹窗标题共用本地品牌图标，使用 `--settings-mineru-brand-size` 固定图标的 24px 显示区域，使用 `--settings-mineru-brand-scale` 缩减原图留白，浅色与深色均保留品牌浅色衬底。服务地址和 API Token 沿用服务配置的上置标签，解析质量与超时并排。顶部调用方式使用公共分段样式，选中优先于悬停。「测试」使用云文档式中性工具栏按钮和单行状态，进度与回执共用位置，详情按需展开。弹窗滚动区、关闭按钮和底部取消、保存沿用共享样式。
- MarkItDown 的「安装并检查」沿用解析引擎编辑区和现有测试回执。使用命令名时优先采用工具箱目录中的安装，完整路径继续指向用户选定的可执行文件。
- DuckDuckGo 复用联网搜索的启用和默认供应商控件，供应商行显示“无需密钥”，配置弹窗说明使用条件。仅需要 API Key 的搜索供应商显示测试入口和测试状态。

#### 概览、使用分析与托盘

概览与设置的使用分析默认显示近 7 天，共用预设时间段和自定义日期范围（宽度 `--usage-date-range-width`）。自定义按本地日期包含起止两天，清空恢复近 7 天。概览保留 12 列可调整布局，隐藏画布列数文字。使用分析保留设置侧栏和筛选工具栏，刷新复用小号 `settings-action`。面板使用 `--usage-panel-background`，标题、行与操作区使用 `--usage-panel-divider` 分隔。无记录、未采集、查询失败分别展示，缺失的耗时和状态码显示为「—」。

两页复用 KpiCard 和按需加载的 EChartBox，在指标右侧用同色面积图展示趋势，尺寸使用 `--usage-sparkline-width`、`--usage-sparkline-height`。单天按小时，多天按日期，悬停显示日期与数值。没有速率或延迟样本时保留缺口。资源总数为当前快照，小图只统计所选日期内新增且仍存在的模型。

概览的组件管理按组件类型判断是否已添加。已添加项只能移除。图表数据和图表模块等待期间保留标题及图表占位尺寸，骨架使用 `--usage-skeleton-background`，减少动态效果时静止。模型使用占比的切换按钮与标题同一行。Token 图例保留缓存写入、读取及命中率，未采集项禁用，零值仍可用。核心工具、MCP 工具与技能分榜，按容器宽度排列，名称过长时省略并保留完整提示。

调用记录沿用设置页的 `AiSettingsPagination` 和原有每页条数。详情分别展示关联消息与脱敏响应 JSON。只有消息记录时标记执行状态来源，不能补造 HTTP 状态码。选择配置模型复用 `AgentModelSelector`。显示图标时，已保存图标优先，其次按模型 ID 匹配 LobeHub，未命中时使用供应商图标或模型首字母。自动匹配不写回配置。

托盘右键菜单宽 320 个逻辑像素，高度受当前显示器工作区约束。使用 `--tray-panel-background` 和云文档列表映射的 `--tray-task-hover`、`--tray-task-active`。顶部提供设置与新建会话，任务列表独立滚动，优先展示待批准和待回答任务。底部保留打开页面、退出，运行中退出需确认。

托盘任务显示本轮模型图标，沿用模型选择器的图标优先级。运行时仅旋转图标外圈（`--tray-task-ring`），无默认执行文案，减少动态效果时外圈静止。可显示当前步骤，子智能体按活动委派 ID 复用对话头像。暂停或等待时停止转圈，手动授权与人工输入分别用盾牌和问答图标、文字及 `--tray-task-approval`、`--tray-task-input` 区分，点任务打开对应会话。操作按钮与会话入口分离，支持暂停的任务可暂停或继续，结束按钮使用 `--tray-task-stop` 反馈，确认后只停止该轮。

### 7.12 提示词库

- 提示词库复用第 3.4 节的分栏和云文档侧栏。左侧默认 18rem、最小 14rem、最大 45%，使用共享 Resizable 分隔条，搜索框和主页、分类管理、标签管理分别复用 `.feature-sidebar-search` 和 `.feature-sidebar-menu`。当前项采用中性选中背景，优先于悬停。搜索仅筛选当前视图，切换后保留各自的关键词，清空后焦点回到输入框。
- 主页右侧保留分类、标签筛选和新建提示词。卡片 Grid 自适应列数，每页最多 24 张，窄栏允许工具栏换行。分类和标签使用中性 `--prompt-badge-background`（映射侧栏表面），卡片悬停使用 `--split-pane-item-hover`，当前页码使用 `--split-pane-item-selected`，避免浅蓝底配深蓝字。主要操作保留统一主色。
- 卡片展示分类、标题、Markdown 渲染预览、标签和更新时间，并固定提供复制、克隆、编辑、删除动作；复制是主复用动作，删除必须二次确认。
- 复制提示词使用可复用的 Copy Button 提供原位反馈：图标按 `Copy → Check → Copy` 动画切换，成功态使用绿色且约 1.5 秒后复位，不再弹出成功 Toast；失败态显示红色 `CircleX` 并继续使用 Sonner Toast 说明剪贴板权限问题。
- 卡片头部使用“分类占剩余空间、更新时间固定宽度”的两列布局；分类与标签徽标禁止参与压缩而塌成圆点，常规文本完整显示，超长文本在可用宽度内省略，多个标签自然换行。
- 卡片使用黑白/中性表面与 1px 边框，Hover/Focus 只切换为中性悬停背景和更清晰的边框，不使用发光、位移或缩放。
- 提示词正文以 Markdown 源文保存；新建或编辑时在提示词功能内切换到独立编辑页，保留明确的直接返回入口，并使用 Radix Tabs 与 Milkdown Crepe 提供所见即所得编辑、顶部与浮动工具栏、左侧块添加/拖拽、斜杠菜单、GFM、代码块、表格、公式、链接和图片能力；`Ctrl/Cmd+S` 必须沿用表单保存，标题、内容、分类和标签必须同批保存。
- Milkdown 仅在进入编辑能力时按需加载，编辑实例必须在卸载时销毁；提示词卡片和只读弹窗复用项目 Markdown 预览组件，不为列表项创建 ProseMirror 实例。
- Milkdown 的背景、正文、浮层、边框、选区、代码区域、焦点和禁用态必须映射语义令牌；浅色文本选区使用 `#cddaf5`，深色模式使用低亮度蓝灰等效色。不展示正文占位提示，编辑区保持黑字白底的简约视觉，并完整适配 Light/Dark/System。选中文本浮动工具栏最左侧提供绿色 `#62d256`、黑色 A 图标的字体与背景颜色入口；A 图标保持与原生加粗 B 按钮相同的 24px 图标画布，字形视觉尺寸缩小约 10%。色板使用紧凑双区布局，标题与色块保持 8px 间距，选中颜色仅使用单层 2px `--primary` 描边，并支持字体色、背景色和恢复默认；所选样式必须随 Markdown 保存并在卡片与预览中一致渲染。
- Milkdown 的焦点框固定覆盖编辑工作区全部可用高度，不得随正文高度伸缩；六点块拖拽控件必须作为显式原生拖拽源，并继续复用 Milkdown 的区块选择、移动与落点逻辑。
- Milkdown 编辑态与提示词 Markdown 预览的代码块统一使用紧凑标题栏、低对比代码底色、等宽正文、弱化行号和语义边框；选中代码块仅使用 `--primary` 边框强调。标题栏不显示折叠箭头或“代码块”文字，语言选择器固定在左上角并为右侧操作区预留空间。语言选择菜单使用 `--popover` 表面和紧凑列表；代码块复制按钮与提示词卡片复制按钮统一使用中性复制操作色、按压反馈和 `Copy → Check → Copy` 成功反馈，禁止使用 `#ddf4ff` 蓝色背景。
- Milkdown 斜杠菜单必须限制在固定顶部工具栏下方；工具栏不参与正文滚动，长文档仅滚动 ProseMirror 内容区。编辑态右侧提供基于实际标题节点生成的可折叠内容大纲，不显示顶部标题文字区域；大纲默认折叠且折叠后不保留右侧占位，折叠入口固定在编辑器顶部工具栏最右侧。标题层级使用清晰递增的缩进，正文滚动或光标移动时使用 `--primary` 蓝色高亮当前章节并让对应大纲项保持可见；点击大纲后滚动到对应标题，并遵循减少动态效果偏好。无标题时保持空白，不显示占位文案，大纲滚动条使用细且低对比的中性样式。
- 编辑 Tab 下不重复显示“Markdown 内容”字段标题，编辑器直接占据页面剩余内容区；斜杠菜单不显示顶部分类筛选栏，宽度为 11.9375rem（相对前值增加约 15%）、最大高度为默认值的 70%，命令项固定为 35px 高并使用 20px 图标；编辑器和只读预览必须映射项目语义令牌并支持 Light/Dark/System。提示词范围内的 Markdown 表格不显示下载和全屏按钮，但保留复制能力。
- 提示词卡片双击打开只读 Markdown 预览；左上角拖动柄默认隐藏，移入卡片、键盘焦点进入卡片或拖动期间显示，不改变卡片布局。拖动柄用于 Grid 排序，排序按提示词 ID 全量持久化且只移动卡片容器，正文渲染组件不得跟随指针重复渲染。分页每页最多 24 条，翻页后继续使用同一全局顺序。
- 分类管理与标签管理直接在右栏显示公共 Table，沿用云文档的固定列、吸顶表头、横向分隔线、虚拟列表及第 7.0 节滚动条。名称占剩余空间，提示词数量右对齐，数量、更新时间和操作列使用 `--prompt-metadata-{count,date,actions}-width`，窄栏优先隐藏时间。操作列与云文档同宽（3rem），每行仅显示横向三点“更多操作”按钮。点击展开下拉菜单，右键点击数据行任意位置打开同一组重命名和删除操作，删除项使用菜单的破坏性语义。菜单打开时整行保持中性选中背景，按钮背景透明。新建、重命名、删除确认和失败反馈均在表格内完成，操作期间禁用其他行菜单，取消后焦点回到该行的更多按钮，行不可见时回到新建按钮。删除前显示引用数，只解除关联，保留提示词。

### 7.13 AI 对话

- 主对话与临时侧聊的草稿、已发送附件统一使用 `--ai-attachment-size`（72px）方格和 8px 间距。草稿左对齐，上传完成后右上角显示移除按钮；用户消息附件在正文上方右对齐。图片展示裁切缩略图，视频展示静音提取的静态帧，左下角圆形视频标识不触发播放；解码失败时显示视频图标。PDF、表格、文档和演示文稿使用带扩展名的文件图标，其他文件复用项目文件图标。
- 悬停或键盘聚焦时，附件上方的 Tooltip 显示中间省略的长文件名与文件大小，靠边时自动避让。完整名称保留在无障碍标签中。浅色使用深底浅字，深色使用提亮的深色浮层，System 跟随解析后的主题，统一使用 `--ai-attachment-*` 令牌。

- 主聊天与临时侧聊的附件菜单向上展开。知识库二级菜单支持多选、全选与清空。选库后在输入区显示配置按钮和可移除的库标签。菜单、按钮与配置弹窗分别使用 `--chat-knowledge-menu-width`、`--chat-knowledge-action-size` 和 `--chat-knowledge-config-width`。检索参数按本轮发送时的选择生成快照。
- 知识库证据与网页来源分别编号。悬停或键盘聚焦可预览知识库原文，点击后在辅助侧栏定位并通过 `--chat-knowledge-highlight` 标记命中位置。消息工具栏的 Info 图标展示检索明细，面板宽度使用 `--chat-knowledge-info-width`。预览和明细使用弹出面板语义令牌，跟随浅色、深色与系统主题。

- 会话行的右键及更多菜单共用「复制会话ID」，将 `Aier://threads/<会话ID>` 写入剪贴板。粘贴到其他会话时沿用已有的会话引用识别和宿主权限校验。

- 「智能体团队」工具栏与定时任务共用控件高度和添加按钮样式。分类管理复用提示词的表格和操作菜单，分类筛选和选择均不显示下拉三角。编辑智能体时，头像、名称、岗位、分类、职责提示词、表达风格、模型、Skill 和 MCP按 `--team-field-label-width` 对齐。Skill 和 MCP 分别显示启用范围，默认全选，允许单独开关或清空。
- 群聊文字和附件右键菜单在记录区内定位，长消息以 `--team-message-preview-height` 控制可见预览，原文保留供展开和复制。标题、编辑栏和右侧面板图标按钮使用 `--team-chat-icon-size`。展开与收起沿用尖括号图标。
- 群组列表的行高使用 `--team-room-row-height`。纵向分屏先给群名和徽章预留 `--team-nav-min-height`，不超过侧栏高度的一半。空间不足时顶部快捷操作独立滚动，沿用共享滚动条。普通会话的侧栏不受此规则影响。
- 群聊打开后紧邻「我的群组」。聊天与右栏默认等宽，右栏使用群信息、任务记录、文件、记忆四个页签。头像底色复用原来的四种语义浅色，按头像标识选择稳定的 `--team-avatar-*` 令牌。按容器实宽切换并列列表与两级折叠，任务与步骤均用 Lucide 右尖括号。头像使用 `--team-avatar-size`，表单宽度使用 `--team-editor-width`，风格选择背景使用 `--team-style-selected`。
- 群消息发出时保留发送状态，宿主接单后在左侧复用收到消息的头像、岗位和气泡，按当前分派人、执行成员或汇总人显示进度。未确认身份时仅用中性状态，不能代替已读凭证。当前步骤用 `--team-reply-progress`，工作入口随进度移动。实际回复到达或取消后撤下对应提示，未送达的失败原因留在对话中。姓名遵循当前群开关。送达后尚无阅读回执时用中性单勾，部分已读显示人数，全部已读显示绿色圆勾。零回执且回复异常时仅保留错误图标。旧消息缺少阅读凭证时用问号圈显示未知。全局状态栏右侧仅统计当前群正在执行和汇总的最新工作计划，点击打开对应任务记录。回复、排队、等待确认及暂停均不计入。
- 发出和收到的消息使用 `--team-message-sent` 与 `--team-message-received`，同组消息五分钟内省略重复时间。右键菜单优先对齐气泡右边缘。消息左下的已读人数为中性灰，全读使用 `--team-read-complete`，群列表仅用 `--team-unread-background` 标注未读数量。未生成工作记录的分工或回复失败时，保留真实阅读图标，在其旁用 `--team-reply-failure` 标记异常，原因收入同一个阅读浮层。群消息同步中断时，顶部用 `--team-sync-warning` 图标标记旧快照，重连入口不遮盖输入区。
- 「定时任务」紧接「搜索会话」，选中态使用分栏选中令牌。右侧标题、后台值守、筛选、搜索和添加在同一工具栏，窄窗允许换行。按用户参考图，添加使用圆形端点与中性反色令牌 `--ai-schedule-add-background`、`--ai-schedule-add-foreground`。表格按任务、下次运行、已安排排列，行高采用 `--ai-schedule-row-height`。运行时在菜单与行内显示旋转图标，减少动效时保留文字状态。任务行悬停、键盘聚焦或菜单展开时显示居中的更多按钮，触屏常显。配置弹窗复用协作模型的搜索与筛选，必须选择具体模型。执行模型、时间与 extra_body 映射控件统一使用 `--ai-schedule-control-height`，不显示标准生成参数，沿用全局底部操作区。
- 当前会话 Agent 正在运行且用户离开消息底部时，向下按钮使用主色与 `--ai-chat-scroll-halo` 光晕，按 `--ai-chat-scroll-pulse-duration` 循环闪烁。悬停、键盘聚焦、按下或偏好减少动态效果时保持静态，任务暂停或结束后恢复常规样式。

- 回复中的可打开文件使用蓝色下划线，使用 `--ai-chat-reply-file` 和 `--ai-chat-reply-file-hover`，深色模式混入正文前景色以提升可读性，键盘焦点保留全局焦点环。默认应用与资源管理器操作只在用户点击后触发。预测消息沿用输入框占位文字色，Tab 仅填入，Esc 忽略。主聊天与临时侧聊共享文件打开方式、发送键、预测及上下文用量开关。

- 主聊天、侧边聊天和生图提示词都使用现有 Markdown 渲染。用户消息气泡默认以 `--ai-chat-user-message-preview-height` 限制正文高度，实际溢出时在正文下方显示「展开更多」。展开可完整阅读和收起，短消息沿用内容高度。气泡、代码和焦点沿用主题令牌。

- Agent 图表属于回复正文，按生成顺序与文字相邻，执行过程折叠后仍可查看。同一消息的图表使用卡片表面、语义边框及 `--ai-chat-chart-*` 令牌，Light、Dark 和 System 随应用主题切换。标题和单位换行，坐标轴标签可缩略，悬停和键盘数据提示显示完整标签与数值。键盘焦点使用全局焦点令牌，图表按消息宽度自适应。
- Agent 生成的 A2UI 基础组件也随回复正文显示和恢复。回复区域把官方组件的前景、表面、主操作、输入、边框和间距映射到项目语义令牌。表单值在当前组件内联动，事件按钮将选择填入当前会话的输入草稿，用户可编辑后发送。图片、视频和音频按组件支持的类型展示，外部链接按钮沿用桌面打开链接入口。

- Agent 运行时仍可输入 `/` 打开快捷命令列表。列表锚定当前完整输入面板，左右对齐并跟随面板宽度变化。需要独立请求的命令等待当前任务结束，保留所选命令和参数。
- MCP 只在主动打开选择器时展示，不随服务启用常驻。快捷生图发送后保留模式，空输入退格退出。已发送的命令标签与正文首段同行。快捷命令失败时，在消息工具栏上一行显示摘要、Info 图标和可用的脱敏原因，使用 `--ai-chat-failure-background` 中性浅灰底色（深色跟随主题）和正文色。日期时间在工具栏内。
- 助手生成的图片统一在执行过程与回复正文之后、消息工具栏之前展示。快捷生图和模型生图共用画廊，多图可切换。主图右下角的「保存原图」复用消息工具栏的下载图标按钮，保留可访问名称和悬停提示。按钮通过 `--ai-chat-generated-save-*` 令牌适配主题与交互状态，保存当前显示的图片；「我的创作」的下载菜单保存右键选中的图片。
- 设备授权沿用确认面板，在发起操作的助手回复内显示原始二维码、剩余时间和操作按钮。确认面板使用现有主题令牌，二维码保持原有颜色和等比尺寸。网页截图显示在所属回复内，沿用 Ant Design 图片预览和可视区域懒加载。

- 会话列表从上到下依次为「置顶」「项目」「最近」。置顶折叠项同时收纳置顶项目和置顶会话，标题省略数量。无所属项目的置顶会话在标题左侧显示聊天图标。项目行与终端资产目录一致，使用打开和关闭的文件夹图标表达展开状态。默认色的文件夹使用 `--decorative-amber`，选色后跟随项目文字色。置顶和取消置顶通过操作菜单提供，取消置顶后回到所属分组，最近会话继续按日期归档。分区标题的折叠箭头在指针移入时保持原样，键盘聚焦使用全局焦点环。
- 项目行的「新建会话」与「更多」和会话行的「更多」靠右对齐，行内操作尺寸使用 `--ai-chat-row-action-size`。指针移入行、键盘聚焦或菜单打开时显示，操作按钮使用透明背景并保留禁用与焦点反馈。项目新建入口与菜单项共用创建逻辑。
- 项目「修改颜色」和新建表单共用十组配色及「默认」选项。默认项目行使用透明背景和原侧栏文本色。选色后，项目行、收起栏项目图标及新建表单色点消费 `--ai-chat-project-background`、`--ai-chat-project-foreground`。悬停、键盘聚焦、按压及选中保留配对色值。行操作通过显隐反馈，焦点和拖放使用焦点环，收起栏当前项目使用描边。右键及更多菜单中的项目色点在浅色模式使用项目背景色，叠加 `--ai-chat-project-menu-swatch-outline-strength` 控制的同色细边，深色模式使用项目文字色。「默认」项沿用公共默认色点。菜单文字、选中标记及高亮继续使用公共语义令牌。System 通过根节点的 `color-scheme` 解析深浅配色。

| 项目颜色 | 浅色背景 | 浅色文字 | 深色背景 | 深色文字 |
|---|---|---|---|---|
| 蓝色 | `#E8EEFC` | `#334F91` | `#222D45` | `#B8CCF8` |
| 青色 | `#E6F3FA` | `#2C607F` | `#1D3341` | `#A7D7EE` |
| 青绿色 | `#E3F2EF` | `#26675D` | `#1D3632` | `#A0D8CD` |
| 绿色 | `#E9F2E5` | `#3B6332` | `#283726` | `#B6D6A8` |
| 橄榄绿 | `#F0F3DF` | `#59652B` | `#32371F` | `#CFD995` |
| 黄色 | `#F8F3D9` | `#766326` | `#3A3320` | `#E5D18F` |
| 琥珀色 | `#F8EBDD` | `#85592C` | `#3B2D22` | `#E6BE91` |
| 红色 | `#F7E7E5` | `#8A4542` | `#3B2728` | `#EBB1AE` |
| 粉色 | `#F5E6EE` | `#88496C` | `#382735` | `#DFB0CA` |
| 紫色 | `#EEE8F8` | `#65488D` | `#30273F` | `#CCB9EC` |

- 主聊天标题栏只显示会话标题及展开侧边栏入口。展开后，侧边栏标签栏最右侧固定全屏和收起按钮，间距使用 `--ai-chat-companion-action-gap`。溢出标签进入更多菜单时，两按钮保持可见。全屏仅将侧边栏扩展至左侧会话列表边缘，再次点击恢复分栏。分栏宽度不足时，仅聊天与辅助内容区域横向滚动，会话列表保留当前宽度。收起侧边栏保留标签和草稿。
- 展开尚无标签的侧边栏或关闭最后一项时，显示「打开」面板。四个等宽入口按「终端」「侧边聊天」「浏览器」「文件」排列，图标在文字上方，右侧更多菜单提供同一组操作。点击或按键确认后才打开相应标签。浏览器复用侧边浏览器，文件复用项目目录。入口使用 `--ai-chat-companion-tile-*` 中性表面和尺寸令牌，Light、Dark、System 使用各自的主题色，键盘焦点沿用全局焦点环。选中的标签沿用标签栏样式。
- 侧边栏「项目目录」使用 Kibo Tree 和虚拟列表，展开箭头、文件夹图标及名称合并为整行触发区。单击或按 Enter 打开文件。目录标题左侧不放图标，右侧更多菜单提供刷新、搜索文件、搜索文件内容。选定搜索后显示单个可清空搜索框，首个命中行、文件名和路径使用 `--ai-chat-project-search-match` 高亮。编辑操作随选中标签展示，不重复文件名行。树和结果分别使用 `--ai-chat-project-tree-row-height` 和 `--ai-chat-project-search-row-height`，初始目录宽度参考 `--ai-chat-project-tree-width`，可拖动调整。沿用第 3.4 节布局和第 7.0 节滚动条令牌。
- 项目文件与终端文本编辑器共用标签栏、保存状态图标及左右、上下拆分控件。SQL 多标签编辑器使用相同拆分控件。重复点击当前方向合并，分隔条使用 `--editor-pane-divider`，焦点使用 `--editor-pane-focus`。Markdown、HTML 默认预览，允许切换到源代码，预览使用当前草稿。表格保持只读。终端继承第 7.9 节终端样式。「设置 → AI → 通用」使用设置行和选择器配置新终端的 Shell。
- 新建项目沿用现有 Dialog、表单字段和颜色标签，项目默认只收纳会话。“选择已有目录”直接使用选中的文件夹，路径预览显示目录本身。勾选“新建与项目同名的文件夹”后可沿用应用管理的位置，也可选父目录并预览子目录路径。已有项目的“设置项目目录”复用同一表单。输入面板的额外操作目录属于当前会话，选择或移除目录时保留对话。
- 新建项目的颜色标签复用 ToggleGroup 与公共菜单色点，默认及十种项目颜色排成一行，命中区用 --ai-project-color-hit-size，选中项增加描边，名称通过悬停与无障碍标签提供。使用 SSH 时，选择已保存的连接资产后点击“测试连接”自动读取远端登录目录。“浏览”可从已选路径重新进入。目录弹窗复用 Dialog 和项目文件树的虚拟行，宽度 --ai-project-folder-width，列表高度 --ai-project-folder-list-height。上方提供上一级、绝对路径和刷新，下方仅列文件夹，点击进入，确认“使用此文件夹”后回填路径。取消不改变已选目录，切换资产清空目录。

- 对话中的选区、图片、代码块语言标题、产物和项目文件支持拖入输入面板，复用第 7 节拖拽预览和放置反馈。选区追加至草稿，文件按原件或快照加入附件，不触发发送。
- 联网搜索命令在模型右侧依次展示本次搜索引擎和保留来源条数，复用 --ai-chat-composer-selector-height 和 --ai-chat-source-count-width。项目目录中的 PDF 复用文件预览器，隐藏文本编辑操作。
- 对话输入区的命令和技能固定在文本滚动区外，发送后复用图标、名称和 `--accent` 配对的中性高亮，提示词仅插入正文。附件超过三项显示清空图标。Agent 运行时滚到底部按钮使用 --ai-chat-scroll-surface 白底和浮动三点，减少动态效果时静止。
- 有明确来源的数字引用使用可点击的高亮上角标。回复时间左侧以最多四个重叠站点图标和来源总数打开本条回复的侧栏来源标签。来源列表复用会话摘要列表，点击来源打开独立浏览器标签。浏览器标签与地址栏按实际导航显示站点图标，图标缺失时显示地球。空侧栏默认显示「新标签页」，选择内容时填充该页，后续打开的内容以独立标签保留。
- 回复正文与引用链接复用统一 ContextMenu：HTTP/HTTPS 链接提供“在浏览器打开”“在侧边浏览器打开”；右键选区提供“添加到对话框”“复制”“在侧边聊天框中提问”。菜单打开前保存选区快照，仅处理当前回复内且覆盖右键位置的选区；链接被选中时优先显示选区操作。添加文本保留已有草稿；侧边提问追加到侧边输入框并聚焦，由用户编辑后发送。菜单沿用全局深浅主题与焦点语义，定位在触发它的聊天栏内，侧边浏览器在菜单未遮挡其视口时保持可见。

- 主聊天区与侧栏聊天共用输入区操作。运行中空输入显示方形停止按钮。手动停止或异常中断后，在最新一轮空输入时原位显示实心三角形 `Play`，标题与无障碍名称均为「继续任务」。沿用 `.ai-chat-send` 的大小、颜色、悬停、按压、焦点和禁用样式。已有草稿、附件或命令时优先发送当前内容，清空后恢复继续入口。

- 会话 Sidebar 使用有界虚拟列表；工作区标签页隐藏时同步停用测量，重新显示后按实际容器尺寸恢复并校正最大滚动偏移，禁止复用隐藏状态下的旧偏移造成列表顶部留白。
- 每个项目内和「最近」下的每个日期分组独立显示前 5 条会话，有剩余时在末尾显示与会话标题对齐的灰色文本按钮「展开更多」（`--ai-chat-show-more-foreground`）。每次追加 5 条，全部显示后隐藏按钮。恢复当前会话时显示到它所在的批次。搜索结果和单独置顶的会话不分批。
- 会话列表项的 Hover 与键盘焦点表面统一使用 `--conversation-list-item-hover`；浅色模式为 `#eeeeee`，深色模式为 `#2c2c2c`，通过第 3.4 节通用布局令牌映射，选中态继续使用独立的 `--conversation-list-selected`。各级会话标题与所在行背景左边缘之间留出 `--ai-chat-conversation-title-inset`，项目内会话另保留层级缩进。
- 会话列表行右侧在等待回答或确认时复用 `.badge.badge--warning` 显示「询问用户问题」，执行时显示转圈的 `LoaderCircle`。Agent 停止后移除转圈，不显示失败图标、错误摘要或失败 Toast。最新一轮回复保留已输出的内容和「已暂停，可继续」提示。
- 「我的创作」预览及加载占位固定使用 `--ai-chat-creation-thumbnail-size` 方形尺寸。从会话栏右边缘裁切超出部分，拖动分隔线时保持缩略图尺寸与左侧位置，宽度恢复时重新露出被裁切的内容。
- 模型参数选择菜单的标题与所有选项文字使用同一左边界；Radio/Checkbox 选中标记固定在右侧独立列，不得通过左侧缩进破坏文本对齐。
- 聊天输入面板的默认空白高度为原面板的 85%，保留工具栏点击面积和文本区手动拉伸。面板、问题卡与目录凸起共用 `--chat-composer-radius`，附属控件共用 `--chat-composer-control-radius`。统一聊天中的问题卡位于目录凸起上方，右上角可逐题切换。编号选项显示释义与推荐标记，底部支持自行填写或跳过。倒计时到期后仅未确认的题目采用推荐项。
- Agent 执行期间，输入文字显示发送按钮，空输入保留停止按钮。普通提问及从队列启动的新一轮消息显示在对应回复上方。已接受的运行中引导消息显示在插入时已有的回复内容下方，随后生成的正文和新工具显示在该引导消息下方。默认排队时，待发送消息在主输入面板上方按发送顺序显示，复用表格与键盘可操作的拖拽手柄，点击消息即可就地编辑。队列与目录凸起共用横向内收和圆角。单行项目高 40px，编辑时按内容增高，最多 6rem，超出后在编辑区滚动。正文和行内编辑器均采用透明无框样式，编辑焦点由中性行底色和光标标识。引导、编辑、移除按钮在普通、悬停、按下与键盘焦点状态均使用队列灰色前景，交互反馈使用中性底色。以上样式通过 `--ai-chat-queue-*` 令牌随主题切换。
- Agent 主输入面板顶边内收一个圆角凸起，左侧选择项目、目录或本机，居中显示本轮文件净差异，右侧单行显示本轮待办及完成数。左右栏等宽，以保持差异摘要居中。右端按钮向上展开右对齐的只读清单和进度条。完成项使用绿色对勾和删除线，当前项使用暖色转圈，待处理项使用空心圆。状态图标在固定宽度的首行行高内居中，动画不改变滚动范围。清单预留稳定滚动槽，复用第 7.0 节样式。暂停、终止和减少动态效果时图标静止。表面、边框、进度轨道和状态色使用主题令牌 `--ai-chat-todo-*`。
- Agent 工作范围选择器优先向上展开，顶部「搜索项目」默认聚焦，按名称筛选现有选项。项目项左侧显示文件夹图标，当前范围用右侧勾选标记。键盘支持上下选择、Enter 确认和 Escape 关闭。复用菜单表面与共享滚动条，面板和列表以 `--ai-chat-scope-picker-width`、`--ai-chat-scope-picker-list-height` 为上限，并受可用空间约束。
- 两个聊天输入面板的上下文用量按钮默认只显示环形图标，百分比与 Token 明细在 Hover/Focus 面板中显示。
- 主聊天的手动压缩状态放在发起压缩时最新一条 AI 回复的尾部，位于回复内容和操作栏之间。正在压缩、已压缩和未完成使用已有的中性状态行。压缩期间保留「重新生成」并暂时禁用，任务结束后恢复可用。
- 在「设置 → AI → 通用 → 上下文窗口用量」保存弹窗样式，同时应用于主聊天和侧边聊天。默认沿用紧凑进度条。「多彩」采用 Bencho Context meter 的堆叠条，可切换为 20 × 10 点阵。新用量回执按 System（系统提示）、Tools（工具定义）、Files（文件内容）、Chat（对话）和 Memory（记忆）显示实际请求内容的本地 Token 估算。Chat 含本轮输出；手动压缩完成后展示保留内容。五类和剩余空间分别使用 `--context-meter-system/tools/files/chat/memory/room`，跟随浅色、深色与系统主题。旧回执显示已保存的汇总用量。用量标签支持指针与键盘聚焦，显示对应数值和占比；未知上限时只显示已知数量。主聊天沿用实际压缩操作，减少动态效果时禁用数字滚动、区段过渡和点阵波纹。
- 会话列表与主聊天、主聊天与侧边浏览器或侧聊之间复用 Resizable，使用 7.0.1 节的共享分隔条。键盘聚焦时握柄显示焦点环。会话栏展开默认 18rem，折叠后保留 2.75rem 操作栏，恢复展开时沿用本次布局的宽度；空间不足时工作区可横向滚动。
- 主聊天与侧边聊天输入面板按各自输入面板的实际可用宽度响应；主对话区域与侧边辅助区域均保留 `28.25rem` 最小宽度，即附件、最大宽度模型入口、折叠参数入口、上下文与发送按钮维持单行的下限；输入面板不超过 `32rem` 且存在多个模型参数时，复用参数选项组件合并为单一参数弹出面板，宽度恢复后自动还原独立选择器。模型选择器入口按名称内容自适应，使用 `flex-basis: auto`，宽度范围为 `4rem` 到 `12rem`；拖拽分割线压缩面板时名称单行省略并保留完整名称提示。工具栏保持单行，发送、上下文、附件和 Agent 权限入口不参与压缩；不超过 `32rem` 时合并参数入口只显示图标，单项参数最多 `6rem`，内置工具标识仅显示图标并保留完整悬停和无障碍说明。
- Windows 侧边浏览器在 Tauri 主窗口内使用独立的 Wry/WebView2 子视图。网站作为顶层页面加载，远程内容与主界面的 Tauri IPC 隔离。侧边浏览器按需创建子视图，最多保留一个。切换标签、收起面板或关闭当前标签时释放原实例，重新选中标签时加载已记录的网址。菜单或弹窗临时遮挡时仅隐藏当前子视图，重新显示时按可见容器调整尺寸。普通网页环境提供在新标签打开原网址的入口。

### 云文档侧栏与主页

- 新建菜单顺序固定为“本地上传 → 上传文件 / 上传文件夹、新建文件夹、表格、画板、Markdown、其他”。文件选择器不筛选扩展名，支持多选文件；文件夹上传保留所选根目录、子目录和空目录。可编辑内容仍使用现有编辑器，其他文件保留原始字节并提供原文件导出，不要求格式转换。
- 上传任务面板固定在右下角、全局状态栏上方，复用 Radix Collapsible、现有图标按钮、文件图标与虚拟列表。标题显示正在上传、全部上传成功或未全部完成，提供收起和关闭；关闭仅隐藏面板，正在执行的上传继续。汇总与逐项大小由实际落盘结果驱动，失败项保留具体原因和禁用打开按钮，不模拟字节速率。上传与远端同步仍是独立操作。
- 上传不按文件类型拦截，资源预算为单文件 10 MiB、单批 64 MiB / 1,000 个文件和目录、目录深度 32 层、120 秒；串行处理文件，状态转发队列最多 16 项，单批最多 1,001 条进度消息。超限、重名、链接或读取失败明确反馈，已完成项目保留；不合并已有同名目录、不覆盖原文件。远端同步沿用已有请求、流量和修订预算。
- 面板使用 `--upload-panel-width: 32rem`、`--upload-panel-background`、`--upload-panel-summary-background`、`--upload-panel-foreground` 与 `--upload-panel-muted-foreground`。Light 映射现有 Popover/Muted 表面和文字令牌；Dark 的主体为 `#262626`、汇总条为 `#353535`，System 跟随解析后的主题。成功图标使用 `--success`，操作按钮保留 hover、active、focus-visible 和 disabled；面板层级为 `--z-upload-panel: 70`，低于弹窗。长结果列表虚拟化，减少动态效果时禁用加载图标旋转。

- 云文档与 AI 对话侧栏共用 `--feature-list-width: 18rem` 作为默认宽度；侧栏使用 7.0.1 节的共享分隔条调整宽度，并支持键盘调整。云文档侧栏取消折叠入口与折叠态，保留14rem最小宽度；顶部左侧为“云文档”，右侧依次放仅图标的同步、同步设置按钮，保留title、可访问名称、禁用和同步中动效。主页工具栏不再重复放置这两个入口。侧栏搜索有内容时显示清空图标，尺寸用 `--feature-sidebar-search-clear-size`（24px），清空后恢复输入焦点，继续保留13px文字与16px搜索图标。
- 侧栏依次为搜索、主页、可折叠的置顶文档、可折叠的我的文档库；文档库标题右侧仅放新建和批量管理。文件行保留虚拟化；更多按钮仅在整行 Hover、键盘 Focus 或菜单展开时显示。整行背景覆盖文件夹右侧操作区，选中优先于悬停。
- 文件夹、表格和画板使用 Lucide 简约图标及 `--decorative-*` 色；文件夹可在右键菜单中选择主题语义色并随文档元数据保存。Markdown 和其他文件类型按文件管理的 `VscodeFileIcon` 扩展名映射显示原色图标。仅显示时隐藏 `.md`、`.univer.json`、`.drawnix`（兼容 `.drwanix`）后缀，文件夹及其他扩展名保持原样，实际文件名不变；拖拽时预览跟随指针，沿用原图标与显示名称，不显示画板和表格的后缀。
- 侧栏按钮和按钮组之间统一使用 `--space-1`（4px），列表项内部图标、文字之间使用 `--cloud-list-inner-gap`（2px）；无可见子项的文件夹不显示展开箭头，图标和文字仍按有箭头行对齐。目录整行和文档树空白区支持拖放，目录行优先于根目录命中，当前目录与自身/子目录不作为目标，命中反馈覆盖整行。
- 文件图标与文件名使用 `--cloud-file-name-gap`（5px），同时适用于侧栏、主页表格与拖拽预览；展开箭头与图标仍保持列表项内部 2px 间距。虚拟目录行的拖放目标按指针下实际显示的文件夹判定，支持同级和更深层目录。
- 重命名与新建共用全局 `TextEntryDialog`，自动聚焦并选中当前名称，提供保存/取消及完整键盘操作；内容区左上标题也可点击重命名。
- 主页顶部放置新建、选择文档库与回收站；下方左侧为返回上一级按钮及“我的文档库”根面包屑，右侧类型筛选保持同一水平线。面包屑复用从文件管理提取的公共 PathBreadcrumbs，长路径在自身范围横滚，不挤压筛选器；控件高度使用 `--cloud-breadcrumb-control-height`（32px）。点击文件夹进入直属子项，点击祖先或返回按钮回到对应层级；从当前目录新建/上传落在该目录，文件预览提供返回文档列表并恢复目录上下文。普通主页不再递归列出全部后代；搜索和文件类型筛选作用于当前目录，回收站保持跨目录的已删除项目列表。下方为滚动加载虚拟表格，仅保留横向分隔线。列为文件名、文件类型、文件大小、同步状态、创建时间、最近访问及无可见表头的更多操作列。表格使用固定布局与 colgroup：`--cloud-home-table-min-width`（56rem）、`--cloud-home-meta-column-width`（6rem）、`--cloud-home-date-column-width`（10rem）、`--cloud-home-actions-column-width`（3rem），文件名列使用剩余宽度并省略长文本，虚拟行变化不得重新分配表头列宽。
- 主页表格的数据行点击或聚焦后按 Enter/空格可打开对应文档或目录；更多菜单独立操作，不触发行打开。可丢弃的本机元数据索引不可用时，从同步文档目录直接读取列表；若仍出现索引错误，提供“从同步获取”入口。
- 侧栏文档树、置顶列表与主页表格取消翻页按钮，滚动接近底部后续读下一批，初次仅请求必要的一批；筛选、搜索、切换回收站或文档数据版本变化时重建虚拟窗口，首条数据行紧贴表头。沿用原生每批100项与每库10,000项上限，各视图最多缓存100批元数据，不缓存正文，不引入无界累计或轮询；仍复用最多8项等待/执行的串行目录读取。定位到中间批次后，向上滚动可续读之前的批次并保持可见行位置；后续批次不重复传递 revealId，避免定位覆盖滚动游标。追加加载失败保留现有数据，并提供重试。
- 置顶与文档树的文件/文件夹行高使用 `--cloud-list-row-height`（36px），虚拟布局的行间隙与 `--cloud-list-row-gap` 保持2px，不通过行内图标/文字间距代替垂直行间距。文档树、置顶列表和主页表格遵循7.0节自定义滚动条规范，保留透明轨道与稳定槽宽，无箭头；`--cloud-scrollbar-thumb` 和 `--cloud-scrollbar-thumb-hover` 仅作共享令牌的兼容别名。
- 表格与侧栏复用同一文档菜单，重命名带 Pencil 图标。最近访问记录保存在本机，并与文档同步修订分离；未访问显示“—”，已同步仅在当前修订与成功同步修订一致时显示。
- “移动到”使用按需加载的级联菜单：文件夹名称与 `>` 属于同一个菜单项，鼠标移入整行即展开下一级，点击整行立即移动到该文件夹；没有子文件夹时不显示空目录提示。任何层级都不显示“移入此文件夹”之类的二次确认项。每级按页加载，根目录保留独立入口；被移动的文件夹及其子目录不得作为目标。目录读取时使用已有 Lucide LoaderCircle 转圈，保留无障碍加载名称并在减少动态效果时停止旋转，不再显示“正在读取目录”正文。
- 文档“移入回收站”的下拉菜单复用公共 DropdownMenu 的 destructive 语义，与 ContextMenu 一致：默认、悬停、键盘焦点和按下均保留删除前景，悬停/焦点使用菜单删除背景令牌，普通菜单项不受影响。
- 列表类型和类型筛选按真实格式识别，不改写存储kind：原生表格与当前转换器支持的CSV/TSV/XLS/XLSX/XLSM/XLSB/ODS统一显示“表格”；只有TXT显示“文本文件”，HTML/HTM/XHTML显示“HTML 网页”，图片扩展名单独显示“图片”，PDF、音频、视频与其他格式分别归类。图片、网页及媒体预览复用从文件管理提取的公共 FileContentPreview；HTML使用无权限sandbox与既有CSP，禁止脚本、表单和远端资源，预览不获得Tauri IPC。使用单个活动文档的现有内容预算，不额外常驻预览缓存；媒体组件卸载时暂停并释放源。损坏或浏览器不支持的图像/媒体显示可恢复的预览失败提示，仍可导出原件。
- 同步期间左下角复用环形进度图形，中心显示数字，旁边显示实际阶段；以已处理修订数和完成阶段推进，非字节上传速率，不得模拟定时增长。发布目录完成后才可达到 100%，失败与断开停止更新；减少动态效果时关闭插值动画。
- 同步设置提供自动同步开关与 5、15、30、60、120、240 分钟间隔，默认关闭并保留 30 分钟预设。应用运行期间由唯一后台任务按间隔同步；保存设置后重置计时，后台同步不显示 Toast，成功后刷新云文档列表。已置顶文件行的置顶图标是独立按钮，点击直接取消置顶，保留键盘焦点和图标悬停反馈。

- 专用表格格式导入路径支持 XLS/XLSX/CSV，经本机转换为独立 `.univer.json` 副本后进入现有 Univer 编辑器，原文件不覆盖；新建菜单的通用上传保留表格原件，CSV 继续原位编辑，其余格式复用同一 Worker 与 Univer 进行可滚动、可选择的只读预览；查看页提供“转为表格副本”以复用既有 Worker 和 Univer 编辑器，原件仍可导出。CSV 原文件打开时复用同一 Worker 解析为 Univer 工作簿并使用现有表格编辑器，兼容已有文本及二进制存储记录；编辑后序列化回当前 CSV 的同一身份、名称与编码，不额外生成工作簿副本。只打开、不编辑时不得改写原内容；CSV 仅支持一张工作表，新增工作表后保存必须报错并保留修改，不可静默丢弃其他工作表。CSV 导出失败时仍保留编辑快照，允许重试。表格右上角及文件菜单的导出复用 DropdownMenu/ContextMenu，原生表格提供 XLSX、XLS、CSV 与原始快照，原文件 CSV 沿用原文件导出；转换前复用全局 ConfirmDialog 说明格式限制，不新增页面配色或组件令牌。原生表格导出 CSV 时使用当前工作表（未打开时第一张），XLS 公式转计算值，XLSX 保留普通公式；字体、颜色、图表等高级格式不承诺往返保真。
- 转换在按需创建的 Worker 内执行，单窗口最多 1 个，超时 30 秒；完成、失败、取消和页面卸载均终止。沿用快照 10 MiB、10 张表、每表 10,000 行/100 列、全簿 100,000 已用单元格预算；XLSX/XLSM/XLSB/ODS 解析前检查 ZIP 压缩目录，解压总量上限 32 MiB、内部条目上限 2,048。导出继续使用原生对话框、修订校验与原子替换。

- XLS/XLSX/CSV、Word 与 PowerPoint 文件图标统一使用随应用打包的透明 PNG；表格原生快照映射 Excel 图标，历史 Word/PowerPoint 快照仅保留对应图标以便识别和备份。复用 `VscodeFileIcon`，覆盖云文档侧栏、主页、拖拽预览和文件管理；不得再为 Office 文件回退到 Lucide 或内联 SVG。标准尺寸使用 `--office-file-icon-size`，图标本身不参与 hover/selected 背景与主题反色，保留文件名 5px 间距。
- 当前注册同版本的 `UniverSheetsCorePreset`、排序、筛选和条件格式官方预设，合并简体中文语言包与预设 CSS，沿用编辑器主题切换、只读限制、撤销重做和生命周期清理。排序后的单元格、筛选条件与条件格式规则随原生快照保存、同步和重新打开；XLS/XLSX/CSV 本地转换不保证筛选规则及条件格式往返保真，完整保留请使用原始快照。数据验证及 Pro 功能未接入，不得描述为 Univer 全功能集成。
- Univer 仅接入表格，移除 Word/DOCX、演示文稿的新建、编辑和导入入口及专用插件、本地解析器。历史 `document` / `slides` 类型仅作数据兼容，保留原始快照的读取、导出和目录操作；禁止新建和保存，不挂载编辑器，不从磁盘删除既有文档。其他已有文本、Markdown 和画板功能保留。

### 7.14 知识库

- 首次加载完成时立即移除骨架屏并显示内容，不串行等待骨架淡出与内容淡入；沿用原有配色与卡片令牌。

- 全部与收藏作为知识库共享网格布局的左侧筛选入口，按内容自然占宽，不设独立固定列宽、背景或分隔线；工具栏横跨整体布局，首页卡片按可视行懒加载，不显示分页，筛选与卡片区域共用页面背景；搜索工具栏与卡片区域之间不显示分割线或阴影。每项图标在上、文字在下，使用 BookOpen / Star 图标；卡片铺满封面，无封面时整体使用 `--knowledge-card-background`（Light `#eff3f6`，Dark `--card`），不显示更新日期。
- 卡片标题使用 `--knowledge-card-title-size`（17px）和 `--knowledge-card-title-weight`（700），位于右上按钮组下方，间隔 `--knowledge-card-title-gap`（3px）。按钮组复用现有毛玻璃视觉处理，背景为 `--knowledge-card-actions-background`，使用主题卡片表面的 55% 半透明色，配合 12px 背景模糊；悬停、按下和键盘焦点保留反馈。
- 卡片名称和简介根据封面文字区域亮度在 `--knowledge-cover-black`（`#000000`）与 `--knowledge-cover-white`（`#ffffff`）之间选择；封面图片不叠加遮罩或渐变衬底，悬停和按下也不改变图片亮度。无法采样的网络图片默认使用白字；右上角按钮组继续保留独立的毛玻璃背景。
- 卡片右上按钮组必须高于文字层，卡片隔离内部层级；按钮提供悬停、按下、焦点和菜单展开状态反馈；已收藏星标使用统一的 `--favorite-action-foreground` 亮黄色（`#f6ba2a`），悬停、按下和聚焦均保持该颜色，仅背景反馈交互状态。收藏使用独立请求状态，只禁用当前卡片的收藏按钮，成功后仅合并该条收藏字段，保留列表顺序、封面缓存版本和其他编辑。
- 卡片菜单提供置顶/取消置顶、创建副本、编辑与删除。置顶是最多 256 条、版本化的本机 UI 偏好；副本原子复制基本信息、封面与配置，不继承收藏或置顶。

- 新建知识库右侧使用 ChartNoAxesColumn 图标打开全库 Trace。弹窗复用公共表格与 Ant Design Pagination，表头和底部分页固定，只有数据区域滚动。弹窗高度使用 `--knowledge-trace-height`。
- 配置侧栏的返回按钮与库名同排居中。必填标签后使用 `--knowledge-required` 红色星号，模型与存储维度只读。解析规则按 Office、图片、其他、PDF 分组。分隔符使用公共 DragHandle 拖拽和键盘排序。
- 知识库配置侧栏沿用云文档分栏规范。表面、悬停与选中分别复用 `--split-pane-sidebar-background`、`--split-pane-item-hover` 和 `--split-pane-item-selected`，文字使用 `--foreground`。已有 `--conversation-list-*` 仅作对应令牌的兼容别名。
- 列表的全部/收藏过滤也使用中性表面；新建、保存等主要按钮继续使用全局主操作令牌，焦点反馈保留可见焦点环。
- 点击知识库卡片进入独立的全宽文档管理页面，不显示配置侧栏；文档页提供返回知识库与进入配置的入口。编辑菜单进入单独的配置页面和基本信息；基本信息、模型配置、向量存储、解析引擎和分块设置采用可切换的左侧菜单与独立保存表单，切换时保护未保存修改。管理页的删除知识库按钮只出现在基本信息中。
- 文档列表的 Trace 与知识库首页使用相同的 ChartNoAxesColumn 图标。
- AI 回复的知识库证据编号显示在对应语句右上角，Glimpse 预览右上角显示同号标记。检索明细用 ResponsiveTabs 分为概览、候选片段和参数。概览按查询、统计、耗时、引用分隔，召回使用链接蓝，入模使用 `--chat-knowledge-model`，引用使用成功色，警告使用 `--chat-knowledge-warning`。预览引用区和编号分别使用 `--chat-knowledge-surface`、`--chat-knowledge-badge`。
- 文档页标题只显示库名。顶层无路径栏，子目录左侧使用 PathBreadcrumbs 和返回顶层图标。工具栏右端依次放搜索图标、视图 ToggleGroup 和上传菜单。搜索按钮下的 Popover 组合 SearchField、标签、类型、状态与更新日期 RangePicker，宽度使用 `--knowledge-filter-width`。全局状态栏不再展示处理环形进度、失败数与视图切换。
- 文件按上传顺序固定排列，目录在前。表格常驻处理、Trace 和更多操作，下载收进菜单。卡片最小宽度使用 `--knowledge-file-card-min-width`，状态在左下，大小和日期在右下，文件操作集中到右上菜单。两种视图共用 Ant Design Pagination 和每页数量 Select。
- 上传文件与文件夹使用当前目录前缀，保留选中的文件夹名和子目录。确认框右上角只有关闭图标，底部区分“确认全部上传”和“确认上传并处理”。仅上传的文件可稍后开始处理。版本更新保留原路径。
- 文档抽屉与遮罩限定在知识库页面内，复用非模态 Radix Dialog。PDF 原件复用 AI 侧栏 FileContentPreview，预览宽度及纸张颜色使用 `--knowledge-preview-width`、`--knowledge-preview-paper` 和 `--knowledge-preview-ink`。批量标签与删除复用全局 Dialog。
- 本地封面不设应用层文件大小限制，支持 PNG/JPEG/WebP；网络封面沿用 HTTPS 与凭据校验。列表不携带本地封面正文，按可见行与相邻缓冲行读取并回收封面缓存。

### 数据库连接与对象树

- 左栏使用同一棵树呈现“我的连接 → 连接 → 数据库 → 表分组 → 表 → 字段 / 索引 / 外键”；PostgreSQL 在数据库与表之间保留 Schema 层。“我的连接”是固定总览入口，不显示折叠箭头，点击返回连接表格并保留所有工作标签和会话。左栏默认宽度18rem、最小14rem、最大45%，与云文档一致。依次排列数据库标题、搜索框、命令行界面菜单、收藏夹菜单、我的连接入口与连接树；收藏夹可展开/收起已收藏数据库，与我的连接分别使用独立的虚拟树滚动视口，复用对象缓存及右键操作，不显示数据库行尾收藏图标。我的连接的图标和文字与命令行界面对齐，右侧依次放新建连接、刷新按钮，不显示连接数量，整行（含这些操作）提供统一hover及selected表面；新建数据库通过连接或数据库的右键菜单进入。
- 复用已有 Ant Design Tree 与 Radix 菜单，收藏夹与我的连接的标题固定在各自列表上方，两个列表分别滚动并保持虚拟化；收藏夹高度按展开行数自然增长，最多占侧栏 `--database-favorites-max-height`（35%），我的连接使用剩余高度；数据库、表和字段分支不设置独立高度上限或嵌套滚动条。搜索覆盖连接、数据库和已加载对象，不自动扫描服务器。
- 树行紧凑排列，悬停与选中背景直接覆盖实际行，不复用 Tree 的间隔伪元素。树使用与云文档实际目录行一致的36px行高、2px行距、16px层级缩进、13px字号和18px对象图标，展开箭头12px；12px箭头占位宽度不作为层级缩进；选中态使用 `--split-pane-item-selected` 中性表面，优先于悬停，不增加选中描边；数据库和已连接图标使用成功色，表及结构图标使用主色，文字保持主文本色。Light/Dark/System 由现有主题令牌映射。
- 左右区域复用全局 Resizable 分隔条，支持鼠标拖动与键盘调整宽度；切换工具或设置页保留分隔比例、树的展开/选中/搜索/滚动状态、SQL 编辑器、查询结果和未保存编辑。隐藏只暂停列表及状态轮询，关闭工作区、连接或退出应用才执行对应会话清理和未保存确认。
- 树、表格、编辑器、终端及弹窗滚动区域统一接入7.0节共享滚动条，框架滚动条保留自身拖拽。数据库两棵树的行背景宽度扣除 `--database-tree-scrollbar-width`（8px滑块加2px透明净距），滚动条轨道在行边界之外；不得让整行hover/selected背景延伸到滑块下方。事务模式、开始事务、提交、回滚与重建会话统一置于查询工具栏的“事务”菜单，实时事务状态继续进入全局状态栏。

- 右侧“我的连接”表格对照云文档主页：20px页面间距、52px数据行、13px字体、仅水平分隔线、内容表面表头、固定列宽与末尾更多操作；更多与右键菜单共用动作，选中优先于悬停，保留虚拟化及键盘选择。连接列宽使用 `--database-connections-name-width`（10rem，按最新要求由5rem加宽一倍），备注列宽使用 `--database-connections-note-width`（18rem，原6rem的三倍），表格最小63rem，窄窗横向滚动。工具栏左侧新建连接，右侧依次为可展开的名称/Host/用户名/备注搜索、刷新图标及带数据库图标和名称的连接类型Select；搜索与类型取交集，刷新保留条件，空结果明确显示无匹配。表/数据库删除项位于对应右键菜单最底部。
- 设计表的水平页签使用公共分段样式；基本设置纵排；字段高级区压缩为紧凑布局，默认值标签与选择器同行。选中字段、索引或外键后在对应工具栏显示中性减号移除按钮；索引/外键表头不追加输入格式说明，格式说明仍保留在控件标签。设计表输入/Select统一32px。SQL预览复用CopyButton复制完整SQL。
- 新建查询复用TextCodeEditor的document外观，不重复显示SQL标题。顶部工具栏左侧为连接、数据库、运行、停止、新建查询，右侧为撤销、重做、SQL美化、搜索、复制；两组按钮统一32px并垂直居中，复制保持中性图标按钮及成功/失败反馈。工作区小于36rem时按组换行，保留选择器可读宽度，编辑操作组继续右对齐。移除关闭会话按钮，会话仍随标签关闭释放。工具栏下方的SQL编辑区与结果区初始各占50%，允许拖动调整。
- 编辑器仅在存在选区时显示“运行此命令”右键项，执行选中SQL，沿用原有查询通道、事务确认、取消及限额；隐式提交确认重试保留原始选区快照，SQL正文变更后拒绝旧确认。SQL美化使用sql-formatter对应MySQL/PostgreSQL/SQLite方言，按需创建最多1个Worker、输入输出最多1MiB、5秒超时，完成/失败/切换标签/卸载时终止Worker。美化结果仅在当前标签、连接及原文未变时应用，作为一次可撤销的编辑，不覆盖异步等待期间的新输入。
- 查询、表、设计和命令行标签共享可读宽度 `--database-tab-min-width`（144px）与 `--database-tab-max-width`（224px）。宽度不足时保留可见标签，把其余标签放入右侧“更多”DropdownMenu（`--database-tabs-more-width`，80px），选中溢出项后将其换入可见区域，不关闭或重建会话。
- 数据库、Schema、表及对象的右键菜单保留独立“新建查询”；新建表、索引、视图、函数归入向右展开的公共ContextMenu子菜单“新建”，根据实际数据库能力显示选项（SQLite不提供函数，PostgreSQL须先选择Schema）。
- 命令行在右侧工作区新建Tab并铺满下方区域；切换Tab保持终端实例，关闭时沿用TerminalPane释放屏障。数据库命令行最多8个Tab，仍受后端全局终端会话预算约束。右上浮动搜索/历史入口保持在输出上层；搜索直接读取xterm有界缓冲，不新增输出缓存或轮询；历史调用数据库客户端自身的上下条历史，不在应用中记录原始终端输入。

## 8. 交互与动效

```css
:root {
  --duration-fast: 100ms;
  --duration-normal: 180ms;
  --ease-standard: cubic-bezier(0.2, 0, 0, 1);
}
```

- Hover、颜色和边框使用 100ms。
- Popover、Dialog、折叠使用 180ms。
- 工作页面切换使用 180ms 透明度淡出/淡入，不移动内容。
- 禁止弹性回弹、持续漂浮、页面级大位移动画。
- 进度动画不得影响读取数据。
- `prefers-reduced-motion: reduce` 下关闭非必要位移、缩放和页面淡入淡出。

## 9. 窗口与布局适配

本项目是桌面应用，不设计手机页面。

- 推荐默认窗口：1280×640。
- 最小支持窗口：960×640。
- 1100px 以下，Inspector 可以变为抽屉或覆盖面板。
- Sidebar 默认折叠为图标栏，保留用户手动展开的设置；折叠时移入分组图标在右侧弹出子菜单，支持键盘打开与 Escape 关闭，不撑开侧栏，也不使用移动端 Hamburger 导航。
- 水平功能区在最小支持窗口下保持单行，工具项通过有界下拉菜单展示；菜单图标与名称使用固定图标列保持水平对齐，条目之间保留清晰间隔并提供整行 Hover/Focus 高亮。
- 表格列不足时优先隐藏低优先级列或提供横向滚动。
- Terminal、日志和 Diff 面板必须支持可调整分栏。
- 默认按桌面视口截图，不要求移动端多断点或触摸验收。

## 10. 可访问性

- Tab / Shift + Tab 跳过独立操作按钮。表单输入、链接、菜单触发器和组合控件保留键盘入口，组合控件内部继续使用方向键。
- 保留键盘焦点环。鼠标点击控件时使用原有的 hover、active、selected 和 disabled 样式。
- 控件标签及其内嵌文本不参与鼠标文本选区。正文、代码、表格值、文档预览与编辑区支持选择复制，沿用主题的 `--selection`。终端由 xterm 处理划选。新增独立正文可使用 `data-selectable-text`。
- 图标按钮提供 `aria-label`，纯装饰图标隐藏于辅助技术。
- Dialog、Popover 使用 Radix 的焦点和键盘语义；Select 与各类 Menu 使用项目内 shadcn/ui 公共组件提供相同能力。
- 文本、图标和状态保持足够对比度。
- 状态不只依靠颜色。
- 快捷键展示与实际命令注册保持一致。

按第 12 节核验实际界面。键盘操作和焦点顺序须通过交互检查。

## 11. Do / Don't

### Do

- 使用语义令牌实现所有颜色和主题。
- 用表面层级、边框和间距建立结构。
- 保持 13–14px 高密度应用正文。
- 为命令、路径、端口和快捷键使用等宽字体。
- 同时实现 Default、Hover、Focus、Selected、Disabled 和 Error 状态。
- 让主要操作稀缺且明确。

### Don't

- 不复制 Linear、Raycast 或其他品牌的标志性资产。
- 不在业务组件硬编码 `text-slate-*`、`bg-zinc-*`、HEX 或 RGB。
- 不混用多套圆角、阴影和间距系统。
- 不使用大面积渐变、玻璃拟态、持续霓虹发光和营销式 Hero。
- 不把每一块内容都做成悬浮 Card。
- 不在一个视图放置多个同等权重的 Primary Button。
- 不用颜色替代文字状态。
- 不为了“更酷”牺牲表格密度、可读性和键盘效率。

## 12. 前端实现验收

前端实现必须完成下列检查及截图核验。

```bash
pnpm install --frozen-lockfile
pnpm lint
pnpm typecheck
pnpm build
```

`pnpm build` 必须包含 Lint、TypeScript 检查与 Vite 生产构建，执行结果零错误。按 [AGENTS.md 的组件复用与前端验收要求](AGENTS.md#组件复用与前端验收强制)，逐张对照当前实现、同类页面和本规范，记录主题、状态、截图路径及合格性。缺图或未查看不得通过。

代码审查仍需确认：

- 只使用语义令牌。
- Light/Dark 均由同一组件规则映射。
- 组件状态齐全。
- 没有引入新的任意颜色、间距或圆角。
- 没有混入其他品牌身份。

## 13. 参考来源

本规范由项目自身需求制定，视觉方法参考 `awesome-design-md` 中的 Linear、Raycast 与 GitHub/Primer 资料，并已去除品牌专属元素、仓库业务语义和专用图标要求。参考文件只作为灵感来源，不是项目运行依赖。

### Agent 调用链文本

- 「设置 → AI → 通用 → 对话过程展示方式」提供「详细」（默认）和「简洁」。简洁模式以 Agent 正文为界，每段连续工具调用默认收起为一行，原位显示最近的执行操作。工具行左侧从本操作的图标和名称开始。思考、暂停、重连等任务状态单独显示在已有过程下方，展开或收起工具组时均可见。行内间距使用 `--ai-chat-compact-progress-gap`，长摘要保持单行。展开后按调用顺序查看工具、参数和结果，新事件保留当前展开状态。

- 工具调用行、过程文本和思考状态与“已处理”共用左边线，外层横向内边距为 0。执行中显示“已处理”，结束后显示“用时”；不足一分钟只显示秒数。成功完成后，全部过程归入默认收起的“用时”入口，最终回复直接显示。没有过程步骤的成功回复直接显示正文。停止后原位保留进度和已完成的操作。
- `--agent-thought-foreground` 用于过程正文及执行中的工具名称：Light 为 `#000000`，Dark 映射 `--foreground`，System 跟随实际主题。“正在思考”和 GPT 规划草稿共用 `--agent-thinking-foreground`（映射 `--muted-foreground`）及 Shimmer。草稿隐藏双星号，跨正文与工具事件保留至下一份草稿或本轮结束，且不做跑马灯滚动。其他模型提供的可见推理按正文与工具边界拆分为多段逐个展示（不再合并为单一折叠块），生成中及终态均直接以多行文本显示，保留换行并使用推理文本令牌。切换会话后从对应会话的缓存恢复；执行中的工具、MCP 服务名称保留 Shimmer 闪光，以 `--agent-thought-foreground` 作为渐变基色；执行结束后恢复静态中性色，失败状态保留错误语义色。减少动态效果偏好下显示静态文本。

- 活动图标使用已有 16px 图标包。快捷生图和 Agent 生图使用 `image-generation.cd27d84510.webp` 的四行精灵图，按 `--ai-chat-image-generation-cycle` 每约 8.46 秒循环一次。实际动作以每秒约 28 帧播放，开场约 0.21 秒后开始移动，静止片段使用单帧停顿。读图和分析图片使用 `image-scanning.a22d32ccff.webp`。进行中的工具与命令播放精灵图，实时收到的操作至少保持 1 秒的动画显示。回执、实际耗时和后续操作立即更新。历史回放及减少动态效果偏好使用静态呈现。
- 委派调用在执行过程显示独立的子智能体行。使用 Boring Avatars 的 `marble`，由持久化任务调用 ID 生成图案和五个随机 RGB 色值，重放保留同一组图案和色值。头像以 `--ai-chat-subagent-avatar-color-1` 至 `--ai-chat-subagent-avatar-color-5` 接收色板，旧记录缺少可用种子时使用主题装饰色。角色、任务摘要和状态沿用调用行的深浅主题、焦点和折叠交互，展开可查看该子智能体的工具记录及报告。并行委派各占一行。
- 仅连续使用同一工具执行同类操作时共用折叠入口。合并的 MCP 调用外层显示服务名，内层显示工具名；搜索文件内容使用放大镜图标。其他标题显示一次动作名称，文件操作按顺序列出文件名，如“编辑 1.py、2.html”。保留正文边界及逐项详情。参数和结果使用高亮 JSON 或纯文本，标题仅显示“参数”“结果”；结果块右上角显示 approved／denied、状态和真实耗时，等待结果时在参数块显示进度。悬停和键盘聚焦显示折叠箭头。
- 所有 Shell 的工具行动作统一为「运行命令」，运行态显示「正在运行命令」。简洁模式把技能调用与同一正文区间内的其他工具合并成一行。当前摘要或展开明细展示技能名称和操作，运行脚本时同时展示解释器、脚本路径和参数。独立的一条命令或技能调用可直接展开自己的参数和结果。
- 命令入口在动作名右侧使用 `--font-mono` 显示当前完整命令的单行预览，多行命令的换行转为空格，结束后保留最近一次调用的预览。命令组的每条子行也只显示一行，超出宽度时直接裁切。详细展开区显示参数和结果，完整命令从参数读取，产物下载链接归入结果。失败状态显示于对应调用的详情。
- AI 侧栏「网页来源」首行并排展示 16px 站点图标和域名。标题单行显示，使用 `--ai-chat-source-title-size`（14px）。域名和摘要使用 `--ai-chat-source-meta-size`（12px）与次要文本色。摘要最多两行，无摘要时省略该行。整项悬停或键盘聚焦复用回复链接预览，点击在侧栏打开。会话摘要中的来源采用 14px 图标和 12px 文字。回复内展开的检索结果按序号、12px 图标和文字三列对齐。各列表仅在相邻来源之间显示 1px 的 `--ai-chat-source-divider` 分割线。
- 会话标题栏右侧的「会话摘要」在展开侧栏按钮左侧。下拉面板使用 `--ai-chat-artifacts-width`，受聊天分屏和可用高度约束。进入会话即异步读取摘要。打开时优先显示产物，加载期间保留产物标签，确认没有产物后再选择有内容的分类。点击产物、子智能体或网页来源，在侧栏以独立标签打开对应预览、子任务详情或网页，保留其他已打开标签。分类标签使用纯文本。子智能体列表项复用 Boring Avatars 的 `marble` 渐变色头像，网页来源列表项通过异步并发预取并自动缓存站点图标（无需悬停，失败时回退 `Globe2`）。产物页搜索框下的单选类型组按实际产物展示，窄屏横向滚动。列表中图片、视频缩略图和文件图标共用 `--ai-chat-artifact-thumbnail`，选中态优先于悬停态。
- 文件组子行与代码差异列表共用 `@icons-pack/react-simple-icons@13.16.0` 的彩色类型图标，未知类型使用同包的 Files 图标。使用图标包原始色相，原始图标为黑色的类型使用对应的 `--decorative-*` 配色。亮度采用 `--ai-chat-agent-file-icon-min-lightness` 和 `--ai-chat-agent-file-icon-max-lightness`，随 Light、Dark 和 System 适配。
- Agent 输入面板附件右侧使用现有 Select 展示「帮我批准」和「完全访问」。复用主题悬停、按下、展开、选中、禁用及焦点令牌。MCP 服务从 /mcp 打开。输入 $ 后沿用命令面板的列表、键盘焦点和选中样式，显示已安装的 Skill。
- 输入面板的权限、模型和参数选择器（含合并入口）共用 `--ai-chat-composer-selector-height`。顶部附属栏右侧待办摘要最大宽度为 `--ai-chat-todo-summary-max-width`（14rem），同时受所在栏宽限制；过长的当前事项单行省略，保留进度和完整文字提示。
- 顶部附属栏仅统计选定项目目录内的净差异，有变更时居中显示「N 个文件已变更」。摘要和文件行仅展示大于零的绿色 +新增数和红色 -删除数，撤销至零时隐藏整个入口。文件数使用 `--ai-chat-diff-summary`，行数复用 `--ai-chat-diff-added` 和 `--ai-chat-diff-removed`。统计随沙盒回执更新，有变更时悬停向上展开列表，点击或键盘操作可固定查看。二进制及未加载内容仅计入文件数。
- AI 回复代码块在语言左侧展示本地 The SVG 图标，尺寸使用 `--ai-reply-language-icon-size`，未知语言使用 Lucide FileCode2。文件名或本地链接仅在宿主确认当前会话内可读普通文件后展示蓝色下划线。
- 回复表格单元格最小宽高分别使用 `--ai-reply-table-cell-width`（8rem）、`--ai-reply-table-cell-height`（2.5rem）。长文本按 `--ai-reply-table-text-width`（28rem）换行，超出宽度的表格独立横向滚动，支持键盘焦点及共享滚动条。
- 仅在「查看图片」工具下按调用顺序横排图片，回复工具栏上方不再展示图片切换器。复用 Ant Design Image.PreviewGroup 查看和切换。缩略图按原比例自适应，以 `--ai-chat-agent-picture-size` 限高，单图沿用 `--ai-chat-reply-screenshot-size`，保持比例，溢出可横向滚动。成功的图片查看操作用图片代替参数和结果，失败详情保留。
- 会话产物收录完成回复的生成附件与最终正文引用的本轮新建文件，排除执行中间文件与浏览截图。下载使用系统保存窗口。图片产物单独预览，图片文件不计入代码差异的文件数、增删行或列表。其他新建二进制文件展开时按该次调用的历史快照预览，沿用 `--ai-chat-diff-editor-height`。
- 有净差异的 AI 回复在完成、失败或取消后显示代码差异图标。回复工具栏使用 Radix Collapsible 在消息流内展开差异，随正文宽度变化，不遮挡对话。顶部统计保留 Radix Popover，宽度由 `--ai-chat-diff-popover-width` 和当前可用空间约束。两处复用同一文件列表，打开后读取首批 5 个文件，每行展示文件图标、路径和增减行数，变更类型仅供读屏，底部使用透明、无边框的向下箭头加载下一批，长列表虚拟化。文件行底下按需打开一处只读 CodeMirror 比对，再次点击收起。选中、悬停、焦点、滚动条和对比背景复用对应主题令牌。

### 聊天 MCP 选择面板

- 只呈现已启用服务；服务启停操作位于设置页。搜索框复用模型池的 `search-field model-pool-search` 外观与聚焦样式，与右侧分类下拉框统一使用 `--control-height`；不显示已启用范围与自动保存说明。
- 列表项使用语义圆角与分割线；服务名称同行右侧显示能力胶囊及本地/远程图标与文字。能力按非零数量显示工具/Skill（Hammer）、提示词（MessageSquareQuote）、上下文资源（Files）、资源模板（LayoutTemplate），胶囊使用 `--secondary` 表面与 `--radius-full`；本地/远程沿用 MCP 市场的 Laptop/Cloud 图标与配色。
- MCP 弹出面板锚定整个输入表单，与其等宽、上边缘间隔 1px；附件不得改变该间距，切换命令菜单时不得重挂载输入框。
- 选中行不增加背景，复选框选中时使用 `--primary` 蓝色填充与 `--primary-foreground` 白色对勾；列表悬停与聚焦保持中性灰色反馈，禁用态仍清晰。
- 分类弹层使用独立 `.mcp-picker-category` 边界覆盖中性悬停令牌；弹层外部内边距为 0，表面统一映射 `--popover`，通过同一圆角边界裁切。列表只允许垂直滚动，滚动条使用细淡的中性色且无箭头与底部横条。
- 不显示已选服务统计、清空、切换模式和完成按钮组成的底部操作区；选择即时生效，通过点击外部或 Esc 关闭。模型选择器左侧使用固定 3rem 宽的 MCP 入口，仅显示图标与已选服务数，零个时也可打开面板，完整说明通过无障碍标签和悬停提示提供。

### 数据库表内容交互

- 表内容左上为Play图标加“新建查询”文字按钮；右侧操作按搜索、新增、删除、保存、取消修改、列筛选、刷新顺序排列，其后保留自动刷新等既有控件；新增与删除使用相同28px中性图标按钮，删除图标为减号（该表数据草稿操作按用户要求例外于一般删除按钮配色）。搜索从右侧向左展开，明确标注仅搜索当前已加载页，包含草稿值；筛选不清除勾选或草稿，表头全选只作用于筛选后可见行。表内容顶部留白、工具栏到表格、表格到分页、分页到底部留白四处统一使用 `--database-data-section-gap`（8px，按用户反馈由4px加倍）；不能只改内部gap而保留外层Tab上下内边距。左下显示已选N行，右下显示“每页行数”与原有分页。
- 单击可编辑单元格进入行内输入，Enter 或失焦写入草稿，Escape 取消；双击使用现有 Popover 浮动编辑，自动避让窗口边缘。保存后才写入数据库。
- 数据行选中背景使用 `--database-row-selected`：浅色为 `#cbe5f8`，深色为对应的低亮度蓝灰色；表图标使用 `--primary`，连接显示数据库类型对应的原生 SVG 标识。
- 异步打开表显示转圈状态；连接测试按钮复用模型测试的 `--test-action-*` 语义令牌，测试结果使用全局 Toast。

- 表内容新增行追加到当前表格末尾并滚动至可见位置；未填写字段显示空白，保留数据库默认值/生成值语义。设计表工具栏与表内容工具栏共用 28px 图标按钮样式，保留悬停提示和无障碍名称。数据库类型图标统一使用随应用分发的本地 SVG。

- 表内容分页根据后端实际总行数显示首页、末页和总页数，首尾翻页禁用并置灰。SQL 查询、设计表和数据库命令行标签页数量不设固定上限，空闲自动提交会话按需回收，继续使用现有并发与缓存预算；表设计无需关闭空闲查询标签。
- 查询工具栏仅保留连接、数据库、运行、停止和新建查询；运行 SQL 文件入口位于数据库树的数据库右键菜单。
- 连接配置使用“常规 / 高级 / 自定义数据库”顶部标签；独立 SSH 隧道和连接超时归入高级，不显示 TLS 配置项。自定义数据库自动加载账号可访问的全部数据库，使用带表头全选复选框的表格，支持部分选中和全部取消；长列表虚拟化，不提供加载或全选/取消全选按钮及额外说明。底部左侧依次为“测试连接”和“启动时自动连接”，测试与右侧取消/保存按钮共用全局32px弹窗操作样式，结果使用全局 Toast。密码用带显示/隐藏按钮的输入框，保存的密码仅在用户主动显示时读取。弹窗高度固定为不超过视口的 680px，标签内容内部滚动，切换标签不改变窗口高度。用户名与密码在同一行；SQLite文件选择右侧提供带提示的新建文件图标；MongoDB、Redis及其他类型的输入/Select统一使用 `--database-control-height`（32px）。SSH验证采用水平Radix RadioGroup，提供密码/私钥两项。SSH 采用主机、端口、用户名、密码/私钥验证和保存密码字段，不从终端档案列表选择；首次连接仍需核对主机指纹。

接口集合请求体复用公共代码编辑器、Select 和参数表格：JSON/text/raw/XML 草稿独立保留，文件用原生选择窗口；选择器宽度和编辑区高度使用 `--collection-body-selector-width`、`--collection-body-editor-height`。八项默认头初始折叠，显隐按钮保留无障碍名称；自动字段用锁图标与说明区分，禁用控件沿用全局状态令牌。

接口请求设置复用现有复选框兼容样式与 Select，说明使用次级文字。URL 提示复用 Radix Popover，仅在启用并聚焦时读取；历史复用 Dialog、分页 Table 与只读代码编辑器，列表选中优先于悬停。尺寸使用 `--collection-history-width`、`--collection-url-hints-width`，弹层与历史窗口使用全局语义令牌。

接口配置的“环境变量”页签复用参数表格，采用 `--split-pane-*` 左列表／右内容布局。列表与编辑区复用 Resizable：列表初始 14rem、最小 10rem、最大 45%，右侧编辑区最小 15rem，支持键盘调宽和收起为 36px，收起后保留展开按钮与未保存草稿；不再固定占用 18rem。变量表格最小宽度使用 `--collection-environment-table-min-width`（24rem），狭窄编辑区通过横向滚动保持值输入可用，不强压字段。全局集合固定存在且禁止删除与重命名；列表右键菜单提供激活、复制、重命名、颜色高亮、删除，允许同时激活多个集合。高亮以现有描述性颜色的左侧色条呈现，选中背景优先于悬停与按压。新建与保存使用设置页主要操作令牌，菜单与弹窗沿用公共组件。

接口编辑页右上角放“环境变量集合”Select，只列已激活集合并提供“不设环境”。选中环境使用全局变量与所选集合变量，同名以所选集合为准；不设环境只提供预设变量。文本控件复用公共代码编辑器，输入 `[` 或 Ctrl+Space 触发联想，环境变量排在预设变量之前，补全完整的 `[变量名]`／`[$预设名]` 引用；选项右侧与引用悬停详情显示示例值、说明和来源，敏感值只显示掩码。引用使用 `--collection-variable-background`（描述性紫色的 18% 主题表面混色）与 `--collection-variable-foreground`（主文本色）高亮。联想菜单宽度使用 `--collection-variable-menu-width`，颜色与高亮消费全局菜单令牌；Light/Dark/System 共用规则。敏感输入保留受保护弹窗与本地临时输入，不将敏感明文写入标签状态。

### 云文档同步分批与文本编辑器补充（2026-11-04）

- WebDAV 请求按账号跨文档库、手动/自动同步及重启持续节流：按免费版 600 次/30 分钟的 75% 保守预算，每个请求间隔至少 4 秒，所有 PROPFIND/MKCOL/GET/PUT/MOVE/DELETE 及校验都计入。远端 429/503 保存 Retry-After 冷却，月度流量/空间不足停止；不循环重试写请求。非敏感调度时间写入本机版本化原子配置，未读取实际套餐或账号剩余额度。
- 同步自动连续分批，每批最多 24 请求、48 MiB（原 64 MiB 的 75%），预留响应预算；每批活动时间最多120秒，单次所有批次总计最多2小时/1800请求/256批。等待可取消，沿用唯一同步门和 TaskRegistry；同步期间内容页仍可操作，禁止重复启动同步或切换库，结束刷新不覆盖正在编辑的新输入；临时发布的 PUT→校验→MOVE 连续执行，保留条件保护和失败恢复。既有200修订/目录完整性/单文件及文档库硬上限保留。
- 本地多文件上传按48 MiB或100项分批顺序处理，每批120秒；不再因选择总量超过64 MiB要求用户手拆。仍保留单文件10 MiB、每次1000项、32层和文档库1 GiB上限。
- 批量复选框到首个可见图标的间距，与其后两个相邻元素一致：有展开箭头时使用 `--cloud-batch-control-gap`（列表内部间距），无箭头时去除占位缩进并使用文件名5px间距；保留复选框状态和选中优先规则。
- 云文档、文件管理、快速草稿、数据库 SQL、接口捕获代码内容与终端文件编辑窗口共用 CodeMirror 原生搜索面板。面板浮于编辑区右上角，无外部工具栏的多行编辑器在面板关闭时显示内置搜索入口。单行变量输入不增加入口。
- 每次打开默认只显示搜索行。左侧向右箭头展开替换，展开后箭头向下、跨两行居中，再次点击收起。第一行依次为搜索框（内嵌区分大小写、全字匹配、正则表达式）、当前位置与总数、上一个／下一个箭头、选区查找和关闭图标。第二行替换框与搜索框对齐，提供保留大小写、替换和全部替换。只读内容隐藏展开按钮和替换行。保留搜索与替换输入，关闭后解除选区限制。
- `Ctrl+F` 聚焦搜索，Enter／Shift+Enter 向后／向前导航，替换框按 Enter 替换当前项，Escape 优先关闭面板。无匹配时禁用导航与替换，无选区时禁用选区查找，非法正则显示错误。计数最多记录 10,000 项，超过时标注加号，导航和替换仍按完整范围执行。
- 搜索面板使用 `--editor-search-panel-width`（32rem，限制在编辑区内）、`--editor-search-control-height`（30px）、`--editor-search-option-size`（24px）、`--editor-search-gap`（2px）。不足 27rem 时操作区在输入框下方排列。使用 `--editor-search-surface`、`--editor-search-field`、`--editor-search-icon`，圆角使用 `--radius-sm`，阴影使用 `--shadow-popover`。限定在 `.cm-editor-search.cm-editor`，清除 CodeMirror 按钮渐变。悬停、按下和选中复用 `--editor-search-button-*` 与 `--editor-search-option-*`，输入聚焦仅切换 1px 边框，图标保留键盘焦点环与禁用反馈，适配 Light/Dark/System。

### 日程与日历工作区

- 横向和纵向功能区在「文件」与「终端」之间展示一级入口「日程」。首次进入周视图，日、周、月、日程和看板共用当前日期与分组筛选。侧栏使用第 3.4 节分栏令牌，滚动区域使用第 7.0 节滚动条令牌。面板宽度不超过 800px 时侧栏以抽屉打开，周视图横向滚动到选中日期。
- 日程页面和通过 Portal 挂载的编辑弹窗共用 `.planner-scope`。外观跟随工具箱的浅色、深色或系统设置。状态栏左侧显示当前日期与当日待办、日程数量，分屏副页不占用主页面状态栏。
- 分组使用六种装饰色或 DayFlow 花瓣选色器选择的自定义颜色。待办和日程默认继承分组颜色，允许单独覆盖，也可恢复跟随。右键分组或事项选择「更改颜色」立即生效，编辑器中的选色在保存时应用。
- 仅有日期的全天待办使用 `--all-day-pattern`。浅色条纹以 135° 交替绘制 9px 底色和 8px 色带，深色条纹从分栏背景与前景混合得到。勾选完成保留条纹并加删除线。定时日程、全天日程及无日期待办不套用条纹。拖动重复事项时按该次实际类型和时段渲染。

- 「我的日历」标题右侧为折叠按钮。复用云文档的 Resizable 分栏，展开默认 18rem，可拖动分隔线调整。收起保留宽度为 `--schedule-icon-rail-width` 的快捷图标栏，窄面板使用同一入口展开抽屉。置顶、分组集合标题与唯一的状态页签固定在滚动列表上方。待完成、已完成、已逾期使用 Radix Tabs 与公共分段样式，始终等宽显示三列。只允许计数省略，不对已拉伸的按钮做溢出测量。拖拽低于展开最小宽度时隐藏侧栏正文，避免挤压换行。置顶内容过多时独立滚动。单击分组名称筛选，双击展开或折叠。回收站旁不重复放外观切换。
- 小月历只在日视图右栏顶部展示，窄内容区通过月历图标切换。年月与星期固定，六周可见，按周双向连续滚动。周高使用 --schedule-week-height，上下各留 3px，日期圆标使用 --schedule-date-size。日、周视图的每个日期列将新建按钮放在最后一条全天事项下方，高度为 `--schedule-quick-height`。任务优先级沿用编辑器的低、中、高三色实心旗帜，无优先级省略标记。
- 分组和待办行复用第 3.4 节云文档行状态，行尾操作右对齐，悬停、键盘聚焦或菜单展开期间分组显示新建与更多，待办保留事项色边框且只显示更多，添加子任务收进菜单，恢复跟随分组色保留在选色器中，移出后恢复日期或计数。操作按钮用 `--schedule-row-action-size`、`--schedule-row-action` 和 `--schedule-row-action-hover`，背景透明，选中行优先于悬停。右键与更多共用操作集合。
- 下拉选项复用全局 Select，日期、时间和数字使用 Ant Design。重复规则与定时任务保持相同的常用选项、自定义频率及多选星期交互。按小时重复需指定时间，分钟与开始时间同步。每月可选日期，每年可选月份与日期，不存在的日期跳过。间隔、次数和包含当日的截止日沿用日程规则。表单以透明或内容表面为底，使用 `--schedule-control-border` 分隔控件。说明只保留入口按钮，弹窗内部按需切换到云文档的 Markdown 编辑器。
- 看板按列色与内容背景混合，普通列和拖放目标分别使用 `--schedule-column-tint`、`--schedule-column-over-tint`，默认列仅支持改名和改色。模拟数据模式在右上角显示可返回个人数据的标记。
