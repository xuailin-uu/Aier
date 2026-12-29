export const clock = "2026-12-28T06:24:00.000Z";
const timestamps = { createdAt: clock, updatedAt: clock };
const id = n => n.toString(16).padStart(8, "0") + "-0000-4000-8000-000000000001";
const provider = {
  ...timestamps, id: id(60), name: "隔离测试", icon: null, baseUrl: "https://example.invalid",
  apiFormat: "responses", oauthService: null, modelPrefix: null,
  hasApiKey: false, apiKeys: [], modelCount: 1, hasTestableModel: false,
};
const model = {
  ...timestamps, id: id(61), providerId: provider.id, providerName: provider.name, providerIcon: null,
  apiKeyId: null, apiKeyLabel: null, displayName: "团队默认", modelId: "fixture", icon: null,
  category: "multimodal", purpose: "chat", sortOrder: 0, isDefault: true,
  config: {
    schemaVersion: 1, contextWindow: 1000000, staticExtraBody: {}, extraBodyRules: [], extraBodyParameters: [],
    capabilities: { supportsVision: true, supportsStructuredOutput: true, supportsFunctionCalling: true },
    generation: { maxTokens: null, temperature: null, topP: null, frequencyPenalty: null, presencePenalty: null },
    thinking: { enabled: null, budgetTokens: null, effort: null },
    supportedReasoningEfforts: [], builtInTools: [], embeddingDimensions: [],
  },
};
const projects = ["山海旅行", "开发者工具箱"].map((name, sortOrder) => ({
  ...timestamps, id: id(10 + sortOrder), name, sortOrder, projectDirectory: null,
}));
const conversation = {
  ...timestamps, id: id(21), title: "首页搜索需求", modelConfigId: model.id, agentMode: true,
  isPinned: false, messageCount: 0, groupId: projects[0].id,
};

const members = [
  ["林见微", "产品经理"], ["苏晚晴", "UI 设计师"], ["陈子墨", "前端工程师"],
  ["陆一宁", "测试工程师"], ["周宇", "前端工程师"], ["苏晚晴", "数据分析师"],
].map(([name, role], i) => ({
  id: id(i), name, position: role, role: "负责" + role + "的相关日常工作。", category: "研发团队", modelId: model.id,
  avatar: ["Luna", "Emma", "Chen", "Grace", "Jude", "Chloe"][i], style: "自然均衡", customStyle: "",
  skillIds: i === 3 ? [] : null, mcpPluginIds: i === 3 ? [] : null,
}));
const rooms = [
  ["设计研发组", 0, [0, 1, 2, 3, 4]], ["数据分析组", 0, [5, 4, 0]], ["接口联调组", 1, [4, 2, 3]],
].map(([name, project, roster], index) => ({
  id: id(30 + index), projectId: projects[project].id, name, leaderId: members[roster[0]].id,
  memberIds: roster.map(i => members[i].id), roles: {}, avatar: "", version: 1, generation: 0, about: "让出行计划更轻松。",
  notice: "仅重要消息", showNames: true,
}));
const attempt = {
  ...timestamps, id: id(41), conversationId: id(42), role: "assistant", sequence: 2,
  status: "completed", generationKind: "chat", contextCompression: false,
  content: "已读取首页需求清单。", attachments: [], webSearch: null,
  usage: { inputTokens: 210, outputTokens: 116, contextLimit: null, trimmedTurns: 0 },
  toolCalls: [{
    id: "fixture-read-1", name: "read_file", arguments: '{"path":"首页需求清单.csv"}',
    status: "completed", output: "搜索,城市和日期放在一起,已确认",
    startedAtMs: Date.parse(clock) - 120000, durationMs: 17, textOffsetUtf16: 0,
  }],
};
function job(index, member, goal, status = "done", report = "") {
  return {
    id: id(100 + index), memberId: members[member].id, goal, status, report,
    dependsOn: [], proof: "text", acceptance: "给出可核验的结果", reply: report, runIds: index ? [] : [id(42)],
    attempts: index ? [] : [attempt], question: null,
  };
}
function turn(index, room, time, text, summary, jobs, fields = {}) {
  const { id: roomId, leaderId, memberIds, projectId } = rooms[room];
  return {
    id: id(200 + index), roomId, text, summary, jobs, projectId, leaderId, history: [],
    createdAt: "2026-12-28T" + time + ":00+08:00", unread: false, status: "done",
    mode: "dispatch", roster: members.filter(member => memberIds.includes(member.id)),
    mentions: [], materials: [], reason: "按岗位协作", generation: 0, sourceId: id(200 + index),
    taskId: index === 0 || index === 5 ? id(200 + index) : null, planRevision: index === 0 || index === 5 ? 1 : 0,
    title: index === 0 ? "旅行首页改版" : text, fileIds: [], quoteId: null, quoteFileId: null, legacy: false,
    requestIds: [], contextIds: [], contextRefs: [], noteError: null, usage: [], previousId: null,
    paused: false, synthesize: false, ...fields,
  };
}
export const team = {
  members, rooms, categories: ["研发团队"], revision: 9, notes: [], messages: [], files: [],
  turns: [
    turn(0, 0, "13:45", "首页先把目的地和日期放在一起，选完就能搜。", "好，先把搜索这一步理顺，推荐内容往下放。", [
      job(0, 0, "梳理首页需求", "done", "已读取首页需求清单。"), job(1, 1, "完成两版视觉稿"),
      job(2, 0, "确定搜索交互"), job(3, 2, "接入日期选择器", "failed", "测试工具离线"),
      job(4, 3, "回归搜索流程", "blocked"),
    ], { status: "partial", materials: ["首页需求清单.csv\n模块,要求,状态\n搜索,城市和日期放在一起,已确认"] }),
    turn(1, 0, "14:18", "首页的设计稿怎么样了？", "", [
      job(5, 1, "介绍设计稿", "done", "试了两版，我更喜欢这版。城市和日期放在一起，选起来顺手多了。"),
      job(6, 2, "说明进度", "done", "我来接日期选择器，下午就能试。"),
    ], { mode: "discuss" }),
    turn(2, 0, "14:23", "干得不错！", "谢谢你的肯定，我很高兴能帮上忙！",
      [job(7, 1, "回复肯定")], { unread: true, mode: "reply", mentions: [members[1].id] }),
    turn(3, 1, "13:20", "看一下首页的转化率。", "首页搜索的转化率比上周高了两个点。", []),
    turn(4, 1, "13:22", "请整理一份分析报告。", "想采用哪种报告格式？", [], { status: "clarify" }),
    turn(5, 2, "13:40", "订单流程联调", "", [job(8, 4, "核对字段", "waiting")], { status: "waiting" }),
  ],
};

const heroId = id(88);
team.files.push({
  id: heroId, roomId: rooms[0].id, generation: 0, name: "山海之间 · 首页 V2.png", relativePath: "首页 V2.png",
  size: 0, mimeType: "image/png", preview: "image", modelInput: "image", version: 1, source: "upload",
  createdAt: clock, projectId: rooms[0].projectId, reason: null, artifact: null, sha256: "", sourceRevision: null,
});
function message(turn, memberIndex, body, minute = 0, fileIds = [], taskIds = []) {
  const { id: turnId, roomId, createdAt } = team.turns[turn];
  const author = members[memberIndex];
  const seq = team.messages.filter(m => m.roomId === roomId).length + 1;
  const targetIds = author ? [] : [members[turn ? 1 : 0].id];
  team.messages.push({
    id: author ? id(600 + team.messages.length) : turnId, turnId, roomId, generation: 0, seq, body,
    createdAt: new Date(Date.parse(createdAt) + minute * 60000).toISOString(), legacy: false,
    author: author && { id: author.id, position: author.position, name: author.name, avatar: author.avatar } || null,
    unread: !!author && turn >= 2, fileIds, taskIds, runId: null, quoteId: null, quoteFileId: null,
    targetIds, mentions: [], receipts: targetIds.map(memberId => ({ memberId, at: clock, requestId: id(72) })),
  });
}
for (const [i,t] of team.turns.entries()) {
  message(i, null, t.text);
  if (i === 1) {
    message(i, 1, t.jobs[0].report, 1, [heroId]);
    message(i, 2, t.jobs[1].report, 2, [], [team.turns[0].taskId]);
  } else if (t.summary) message(i, [0,1,1,5,5][i], t.summary, 1);
}
export const replies = {
  register_window_close_guard: id(20), get_release_update_status: {
    currentVersion: "0.1.2", enabled: false, privateRepository: false, available: null,
  },
  "plugin:window|is_maximized": false, "plugin:window|set_decorations": null,
  sync_tray_theme: null, take_tray_activation: null, read_ai_chat_view: null,
  list_ai_generated_images: { items: [], page: 1, pageSize: 3, pageCount: 0, total: 0 },
  list_ai_models: [model], list_ai_providers: [provider], list_ai_schedules: { tasks: [], background: false },
  list_ai_chat_groups: projects, list_ai_chat_messages: { items: [], hasMore: false, nextBeforeSequence: null },
  list_ai_chat_conversations: { items: [conversation], hasMore: false, included: null, nextCursor: null, activeTasks: [] },
  prepare_ai_chat_project: { resume: conversation }, release_ai_chat_project: {}, prepare_ai_chat_memory: null,
  set_ai_chat_mcp_plugins: null, list_ai_installed_skills: [], list_ai_settings_skills: [],
  get_translation_settings: {
    providers: [], defaultProvider: null, defaultTargetLanguage: "zh-CN", updatedAt: clock,
    autoDetectSource: false, fallbackEnabled: false, requestTimeoutMs: 10000,
  },
  get_web_search_settings: {
    providers: [], defaultProvider: null, resultLimit: 10, searchTimeoutMs: 10000, maxSourcesForLlm: 5,
    firecrawl: { hasApiKey: false, enabled: false, testStatus: "untested", lastTestedAt: null, concurrency: 1, scrapeTimeoutMs: 10000 },
    updatedAt: clock,
  },
};
