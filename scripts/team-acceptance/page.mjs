import { readFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { resolve, sep } from "node:path";
import { pathToFileURL } from "node:url";
import { replies, team } from "./fixture.mjs";

const require = createRequire(import.meta.url);
export const { chromium } = require(process.env.P || "playwright");
const mocks = await readFile(require.resolve("@tauri-apps/api/mocks"), "utf8");
const origin = "https://team.test";

function install({ mockIPC, mockWindows }, sample) {
  window.isTauri = true;
  mockWindows("main");
  localStorage.setItem("toolbox:workspace-resume-v1", JSON.stringify({
    path: "/ai/chat", tabPaths: ["/ai/chat"], split: null,
  }));
  const uploads = new Map();
  const channels = new Map();
  const changed = () => {
    sample.team.revision++;
    for (const subscriber of channels.values()) subscriber.onmessage(sample.team.revision);
  };
  window.teamFixtureReply = (roomName, patch) => {
    const room = sample.team.rooms.find(r=>r.name===roomName);
    const turn = sample.team.turns.find(t=>t.id===patch.id);
    if(!turn) {
      const history=sample.team.messages.filter(m=>m.roomId===room.id);
      const user=history.find(m=>!m.author);
      const base=sample.team.turns.find(t=>t.id===user.turnId);
      sample.team.messages.push({...user,seq:history.length+1,id:patch.id,turnId:patch.id,body:patch.text,
        createdAt:new Date().toISOString(),targetIds:[],receipts:[],taskIds:[],fileIds:[],mentions:[],unread:false});
      sample.team.turns.push({...base,...patch,mode:"",summary:"",sourceId:patch.id,taskId:null,jobs:[]});
    } else Object.assign(turn,patch);
    changed();
  };
  let failedPage = false, lostSubscription = false;
  window.teamFixtureInterrupt = () => {
    failedPage = true;
    lostSubscription = true;
    changed();
  };
  const trace = window.teamTrace = { historyRequests: [], activeChat: {}, chatHistory: [], counts: {}, subscriptions: [], actions: [], unknown: [], performance: [] };
  mockIPC((cmd, args) => {
    trace.counts[cmd] = (trace.counts[cmd] ?? 0) + 1;
    if (cmd === "list_ai_chat_messages" && sample.history) {
      const cursor = args.request.beforeSequence ?? 0;
      trace.historyRequests.push(cursor);
      const record = sample.history[cursor];
      if (!record || record.items.some(item=>item.conversationId !== args.request.conversationId)) {
        trace.unknown.push("bad history request");
        throw Error("Unexpected history cursor");
      }
      return structuredClone(record);
    }
    if (cmd === "subscribe_ai_chat_task" && sample.replies[cmd]) {
      const task = sample.replies[cmd];
      if (task.conversationId !== args.request.conversationId) throw Error("wrong chat scope");
      const channel = args.onEvent.id;
      trace.activeChat[channel] = task.taskId;
      trace.chatHistory.push({op:"subscribe",channel,taskId:task.taskId});
    } else if (cmd === "detach_ai_chat_task" && sample.replies.subscribe_ai_chat_task) {
      const {channelId:channel,taskId} = args.request;
      if (trace.activeChat[channel] !== taskId) trace.unknown.push("invalid detach");
      delete trace.activeChat[channel];
      trace.chatHistory.push({op:"detach",channel,taskId});
      return null;
    }
    if (Object.hasOwn(sample.replies, cmd)) return structuredClone(sample.replies[cmd]);
    switch (cmd) {
      case "subscribe_ai_chat_task":
        throw { code: "ai.chat_task_not_found", message: "当前会话没有运行中任务", requestId: "idle" };
      case "record_frontend_performance":
        trace.performance.push(...args.samples);
        return null;
      case "subscribe_ai_team":
        if (lostSubscription) {
          lostSubscription=false;
          throw {code:"ai.team_storage",message:"隔离订阅已断开",requestId:"test-offline"};
        }
        trace.subscriptions.push(args.channel.id);
        channels.set(args.channel.id, args.channel);
        return structuredClone(sample.team);
      case "unsubscribe_ai_team":
        channels.delete(args.id);
        trace.subscriptions = trace.subscriptions.filter(id => id !== args.id);
        return null;
      case "get_ai_team":
        if (failedPage) {
          const partial=structuredClone(sample.team);
          partial.messageWatermarks={};
          for (const m of partial.messages) partial.messageWatermarks[m.roomId]=m.seq;
          partial.messages.pop();
          return partial;
        }
        return structuredClone(sample.team);
      case "read_ai_team_messages":
        if (failedPage) {
          failedPage=false;
          throw {code:"ai.team_page",message:"隔离消息页暂时不可读",requestId:"test-page"};
        }
        throw Error("unexpected page read");
      case "ai_team_file": {
        const {action,roomId} = args.request;
        if (action.kind === "read") {
          const bytes = atob(sample.images[action.fileId]);
          return { kind:"bytes", dataBase64:btoa(bytes.slice(action.offset)), nextOffset:bytes.length, done:true };
        }
        if (action.kind === "begin") {
          const uploadId = crypto.randomUUID();
          uploads.set(uploadId, {roomId,name:action.relativePath,data:""});
          return {kind:"upload",uploadId,offset:0};
        }
        const upload = uploads.get(action.uploadId);
        if (action.kind === "append") {
          upload.data += atob(action.dataBase64);
          return {kind:"upload",uploadId:action.uploadId,offset:upload.data.length};
        }
        if (action.kind === "finish") {
          const file = {...sample.team.files[0],id:action.uploadId,roomId,size:upload.data.length,name:upload.name,relativePath:upload.name};
          sample.team.files.push(file);
          sample.images[file.id] = btoa(upload.data);
          uploads.delete(action.uploadId);
          changed();
          return {kind:"file",file};
        }
        if (action.kind === "cancel") { uploads.delete(action.uploadId); return { kind:"done" }; }
        throw Error(action.kind);
      }
      case "change_ai_team":
        const {action} = args;
        trace.actions.push(structuredClone(action));
        if (action.kind === "read") {
          sample.team.messages.filter(m => action.messageIds.includes(m.id)).forEach(m => { m.unread=false; });
          changed();
        }
        if (action.kind === "saveRoom") {
          const room=sample.team.rooms.find(r=>r.id===action.room.id);
          Object.assign(room,action.room,{version:room.version+1});
          changed();
        }
        return structuredClone(sample.team);
      default:
        trace.unknown.push(cmd);
        throw { code: "fixture.unhandled", message: "未配置隔离命令 " + cmd, requestId: "test" };
    }
  }, { shouldMockEvents: true });
}

export async function openPage(browser, files, side, errors) {
  const page = await browser.newPage({
    viewport: { width: 1440, height: 900 }, locale: "zh-CN", timezoneId: "Asia/Shanghai",
    colorScheme: "light", serviceWorkers: "block", deviceScaleFactor: 1,
  });
  page.setDefaultTimeout(5000);
  page.on("pageerror", error => errors.push(error.stack || error.message));
  page.on("console", message => {
    if (message.type() === "error") errors.push(message.text());
  });
  page.on("response", response => {
    if (response.status() >= 400) errors.push(response.status() + " " + new URL(response.url()).pathname);
  });
  const desktop = side === "app";
  const url = desktop ? origin + "/" : pathToFileURL(files.prototype).href;
  await page.route("**/*", async route => {
    const request = new URL(route.request().url());
    if (!desktop && request.href === url) return route.continue();
    if (desktop && request.origin === origin) {
      const path = resolve(files.dist, "." + (request.pathname === "/" ? "/index.html" : request.pathname));
      if (path.startsWith(files.dist + sep)) {
        try { return await route.fulfill({ path }); }
        catch (error) { errors.push(error.message); }
      }
    }
    errors.push("Blocked unexpected request to " + request.origin);
    return route.abort();
  });
  if (desktop) {
    const bytes = await readFile(process.env.TEAM_HERO);
    team.files[0].size = bytes.length;
    const sample = JSON.stringify({ team, replies, history: files.history, images: { [team.files[0].id]: bytes.toString("base64") } });
    await page.addInitScript({ content: '(() => {const exports = {};\n' + mocks + '\n(' + install + ')(exports,' + sample + ');})();' });
  }
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("Performance.enable");
  await page.goto(url, { waitUntil: "domcontentloaded" });
  return { page, cdp };
}
