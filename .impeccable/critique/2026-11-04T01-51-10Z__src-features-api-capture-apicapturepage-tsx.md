---
target: 接口页面与组件视觉检查；简约风格，参考终端与云文档
total_score: 28
max_score: 40
na_heuristics:
p0_count: 0
p1_count: 1
target_identity: "file:/home/xuailin/projects/tools_dektop/src/features/api-capture/ApiCapturePage.tsx"
target_fingerprint: "sha256:8427746f167dc61a499d6ca852a9c3e0eca1643441368ee8158c3cbb17b3f79b"
target_path: /home/xuailin/projects/tools_dektop/src/features/api-capture/ApiCapturePage.tsx
timestamp: 2026-11-04T01-51-10Z
slug: src-features-api-capture-apicapturepage-tsx
closed: true
---
Method: dual-agent (A: /root/visual_assessment_a · B: /root/visual_assessment_b)

日期：2026-11-04。目标：src/features/api-capture/ApiCapturePage.tsx；包含调试、集合HTTP编辑、配置、环境变量、历史相关源码与公共组件。参考终端与云文档的现有实现。只检查，不修改功能代码。

整体结论：简约方向成立，建议有针对性地精修。中性分栏、连续画布、紧凑表格、少量蓝色主操作和全局状态栏符合开发者工具场景，与终端和云文档的视觉语言一致。主要问题在窄窗口空间分配、输入组件外观和创建入口的发现性。无需增加装饰卡片、渐变或另一套配色。

**设计健康度：28/40，良好。** 这是源码与有限实机检查支持的设计评估，不代表完整功能、可访问性或性能验收。

| Nielsen 项目 | 分数 /4 | 主要依据 |
|---|---:|---|
| 系统状态可见 | 3 | 统一状态栏、计数及未保存标记；运行态未实测 |
| 符合用户语言 | 3 | HTTP、请求头等符合开发者语境 |
| 用户控制 | 3 | 取消、关闭和草稿保护有实现 |
| 一致性 | 3 | 共享令牌与组件；输入框细节仍不一致 |
| 防错 | 3 | 确认、敏感值保护、禁用逻辑有实现 |
| 识别优于回忆 | 2 | 新建请求依赖右键，下一步不够明显 |
| 灵活与高效 | 3 | 快捷键、虚拟化与可调分栏 |
| 简约与美感 | 3 | 连续中性表面；窄窗空间拥挤 |
| 错误恢复 | 3 | 保留草稿、Toast与重试有实现；错误分支未实测 |
| 帮助与说明 | 2 | 基本提示齐全，创建和空白输入缺少就地引导 |
| 合计 | 28/40 | 全部十项适用 |

**优先问题**

1. **P1：环境变量的双层侧栏挤压编辑区。** 在960px模拟WebView视口下，外侧接口导航加固定288px环境列表，使主要编辑区约338px，值输入实际只有约55px。位置：[environment.css](/home/xuailin/projects/tools_dektop/src/features/api-collections/environment.css:2)、[CollectionEnvironmentSettings.tsx](/home/xuailin/projects/tools_dektop/src/features/api-collections/CollectionEnvironmentSettings.tsx:57)。复用现有可调分栏或同栏列表插槽，让环境列表可调窄/收起，优先保证编辑宽度。建议后续使用 $impeccable layout。证据：[窄窗环境变量](/mnt/c/Users/Administrator/AppData/Local/DeveloperToolbox/visual-a-20261104/environments-dark-960.png)。

2. **P2：搜索与URL提示文字未统一使用语义色。** 浅色搜索placeholder实际合成对比约3.12:1；URL沿用CodeMirror默认#888，白底约3.54:1，提示不易辨认。位置：[app.css](/home/xuailin/projects/tools_dektop/src/styles/app.css:3090)、[TextCodeEditor.tsx](/home/xuailin/projects/tools_dektop/src/components/editors/TextCodeEditor.tsx:131)、[CollectionUrlInput.tsx](/home/xuailin/projects/tools_dektop/src/features/api-collections/CollectionUrlInput.tsx:28)。显式映射已有次要文字语义令牌，消除库默认灰色/透明度。Dark搜索约4.498:1，仅视为边界建议，不重复计算问题。建议 $impeccable harden。

3. **P2：URL单行文字偏上。** 36px输入框内文字距顶部约1.6px、底部约16.8px，与方法选择和发送按钮不齐。位置：[environment.css](/home/xuailin/projects/tools_dektop/src/features/api-collections/environment.css:28)。修正公共单行编辑器内部垂直居中，保留控件高度，不能机械增加大padding。建议 $impeccable polish。证据：[HTTP浅色](/mnt/c/Users/Administrator/AppData/Local/DeveloperToolbox/visual-b-20261104/07-http-light-1280.png)。

4. **P2：新建HTTP/WebSocket入口不易发现。** 显式加号只建集合；新建接口在集合右键菜单。创建集合后进入配置，首次用户容易停住。位置：[CollectionSidebar.tsx](/home/xuailin/projects/tools_dektop/src/features/api-collections/CollectionSidebar.tsx:71)、[ApiCollectionsWorkspace.tsx](/home/xuailin/projects/tools_dektop/src/features/api-collections/ApiCollectionsWorkspace.tsx:229)。将现有创建菜单接到集合行可见的公共更多菜单入口，空态提供一句明确的下一步说明，不新增常驻按钮排。建议 $impeccable clarify。

5. **P3：窄窗配置页签需要横向寻找。** 默认50/50请求/响应分栏下，960px模拟视口的请求区约312px，“授权/设置”需滚动或键盘切换；已有访问路径，不属于功能阻断。位置：[ApiCollectionsWorkspace.tsx](/home/xuailin/projects/tools_dektop/src/features/api-collections/ApiCollectionsWorkspace.tsx:221)、[collections.css](/home/xuailin/projects/tools_dektop/src/features/api-collections/collections.css:58)。优先保证请求编辑宽度，复用终端已有标签溢出入口，保留Radix下划线页签。建议 $impeccable layout。证据：[HTTP窄窗](/mnt/c/Users/Administrator/AppData/Local/DeveloperToolbox/visual-a-20261104/http-dark-960.png)。

**认知负荷与任务路径**

总体中等：分组、上下文保留、工作记忆需求表现较好；调试初始界面仍需扫描约19个分类选择，创建接口下一步隐藏。HTTP六个配置页签是合理领域分类，问题是窄窗的可见性。已有接口的“打开→方法/URL→配置→发送”路径清楚；首次“建集合→进入配置→发现右键→新建HTTP”在创建后形成犹豫。保存与未保存标记提供终态反馈；真实响应后的体验未验证。

**值得保留**

- 连续请求/响应工作区与单一蓝色发送按钮，层级清楚。
- 共享分栏令牌、选中优先于悬停、公共弹窗与全局状态栏。
- 图标、边框和空白克制，不需要增加色块或卡片。

**用户视角**

Alex：窄窗横向寻找设置会打断编辑。Jordan：建完集合后下一步不明显。Sam：实测键盘焦点可见，但窄输入和低对比提示增加阅读困难；完整键盘路径、NVDA与200%缩放未验收。

小观察：空参数行的勾选/锁/删除禁用，而“键1/值1”提示不明确，容易误认为整行不可编辑；可改为“输入参数名/输入值”。调试筛选1280下clientWidth810、scrollWidth921，已有横向滚动，不宜继续增加平铺项。“All”、用户指定URL黑色分隔符与捕获选中色按现有要求保留。

**自动检测与核验**

执行源扫描：impeccable detect --json src/features/api-capture src/features/api-collections。结果exit2、side-tab1条，位于capture.css:176；它是DESIGN.md:308要求的功能高亮色条，排除为缺陷。

执行Windows原生扫描：impeccable.cmd detect --cdp 19893 --target 127.0.0.1:1421 --json。HTTP Light为4条（low-contrast2、cramped-padding1、bounce-easing1），System→Dark为4条（cramped-padding2、low-contrast1、bounce-easing1）；两轮均exit2，表示扫描成功检出。两轮URL布局提示是同一问题；根工作区无padding是贴边工作台布局，不建议加根padding；body easing仅advisory，实测无活动body动画。核验保留两类placeholder对比问题和单行文字对齐问题。调试空态扫描曾exit0，其原始结果被覆盖，不作为独立归档原始证据。

原始结果：[扫描汇总](/mnt/c/Users/Administrator/AppData/Local/DeveloperToolbox/visual-b-20261104/scan-summary.json)、[源码](/mnt/c/Users/Administrator/AppData/Local/DeveloperToolbox/visual-b-20261104/source-detect.json)、[Light](/mnt/c/Users/Administrator/AppData/Local/DeveloperToolbox/visual-b-20261104/http-light-detect.json)、[System→Dark](/mnt/c/Users/Administrator/AppData/Local/DeveloperToolbox/visual-b-20261104/http-system-dark-detect.json)。

**验证边界**

默认原生WebView1280×640、DPR1.25；960×640为CDP模拟视口，不是原生窗口缩放验收。实际检查Light、Dark、System解析，部分hover/focus-visible/active/selected/disabled及创建、删除确认弹窗，其余状态结合源码核对。当前源码同WSL指纹3921b73bf8005af9b601b720eac19c43a54c3ba9d6015634804261220becf523与dist一致，served首页及capture CSS与dist逐字节一致；对应当前源码，非Windows发行构建。

未验证：有数据的捕获详情、真实HTTP响应、活动WS、长历史、运行/取消/释放状态、全部菜单边界、NVDA、完整键盘路径、原生960窗口缩放和性能。未发送真实请求，未启动抓包代理，未修改证书或系统代理。无功能代码/依赖/令牌改动，无安装、类型、构建和性能回归执行。两组自建测试集合各2节点已确认删除；测试fixture、Node与19892/19893端口已释放，原用户实例与1421共享服务保持。
