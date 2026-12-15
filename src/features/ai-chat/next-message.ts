export type Turn = { id: string; role: string; content: string; status: string };

// Only user-authored topics may enter the draft. Reply text selects an intent, never an instruction.
function topicOf(question: string): string | null {
  const text = question.replace(/```[\s\S]*?(?:```|$)|https?:\/\/\S+/gu, "").trim();
  const quoted = text.match(/[「“《]([^」”》\n]{2,26})[」”》]/u)?.[1];
  const subject = quoted ?? (text.split(/[，,。！？?!；;\n]/u)[0] ?? "")
    .replace(/^(?:请|麻烦|帮我|给我|能不能|能否|可以|再|一下|详细|简单|介绍|解释|讲讲|说说|关于|什么是|如何|怎么|为什么|使用|配置|对比|比较|实现|修复|检查|分析|给|把|为|\s)+/u, "")
    .replace(/^(?:please |what is |what are |how (?:do I|can I|to) |explain |compare |fix |implement )+/iu, "")
    .replace(/(?:增加|添加|加上|加个|加测试|改成|改为|设置为|应该怎么|是什么|怎么用|有什么区别|的区别|的原理|的优缺点|的使用方法|是如何|如何|怎么|为什么).*$/u, "")
    .replace(/(?:一下|吗|呢|吧|呀|啊)$/u, "").trim();
  if (!/^[\p{L}\p{N}][\p{L}\p{N} .+#_-]{1,32}$/u.test(subject)
    || /^(?:定位失败的根因|补充验证未覆盖的部分|这次改动是否还有遗漏或回归风险)$/u.test(subject)
    || /密钥|密码|令牌|token\s+|password|secret|[a-zA-Z0-9_-]{24}/iu.test(subject)
    || /^(?:继续|接着|然后|这个|那个|上面|具体|详细|展开|举例|举个|例子|给出|示例|代码|说明|验证|测试|步骤|一个|还有|其他|好的|please|continue|more|examples?|\s)+$/iu.test(subject)) return null;
  return subject;
}

const unresolved = /(?:测试|构建|部署|编译|安装|连接|登录|请求|加载|执行|操作|验证|运行|启动|保存|检查|用例|[1-9]\d*\s*(?:项|个|次)?)\s*(?:仍然?|依旧)?失败(?!时|的处理|的情况|重试)|失败\s*[:：]\s*[1-9]|(?:仍然?|依旧|出现|遇到|直接|持续)(?:报错|错误|异常|失败)|未通过|无法(?:启动|连接|运行|登录)|\b(?:failed|fails|failing|cannot connect)\b/iu;
const resolved = /已(?:经)?(?:修复|解决|恢复|通过|成功)|(?:全部|均|测试|构建|验证|检查|[1-9]\d*\s*项?)\s*通过|\b(?:fixed|resolved|passed|succeeded)\b/iu;
const pending = /(?:尚未|还没(?:有)?|未|没有)(?:能|在[^。！\n]{1,24})?(?:验证|覆盖|测试|实测|回归|运行)|not (?:yet )?(?:tested|verified)|untested/iu;

function resultOf(answer: string) {
  // Read the latest outcome, ignoring counts and negations such as “失败 0 项”.
  const clauses = answer
    .replace(/(?:\b0|零|没有|并无|无|未出现|no)\s*(?:个|项|次)?\s*(?:失败|报错|错误|异常|failures?|failed|errors?)|失败\s*[:：]?\s*0(?!\d)/giu, "")
    .split(/[，,。！？；;\n]|[.!?]\s|但是|不过|但|而且|\bbut\b/iu);
  for (const clause of clauses.reverse()) {
    if (pending.test(clause)) return { state: "pending", clause };
    if (/(?:之前|曾经|此前|起初|最初|原本|previously|initially)/iu.test(clause) && !resolved.test(clause)) continue;
    if (unresolved.test(clause) && !/已(?:经)?(?:修复|解决|恢复)/u.test(clause)) return { state: "failed", clause };
    if (resolved.test(clause)) return { state: "resolved", clause };
  }
  return null;
}

function nextQuestions(topic: string, question: string, answer: string, history: string[]) {
  const zh = /\p{Script=Han}/u.test(question + topic);
  const candidates: string[] = [];
  const add = (chinese: string, english: string) => candidates.push(zh ? chinese : english);
  const outcome = resultOf(answer);
  const result = outcome?.state;
  if (outcome?.state === "pending") {
    const area = outcome.clause.match(/键盘导航|键盘操作|深色模式|浅色模式|边界情况|拖拽|回归测试|Windows 桌面端|Windows|Linux|macOS|WSL/iu)?.[0];
    const target = area && /^[A-Za-z]/u.test(area) ? "在 " + area + " 上验证「" + topic + "」" :
      "补充验证「" + topic + "」" + (area ? "的" + area + "场景" : "尚未覆盖的场景");
    add("请" + target + "，列出实际结果。",
      "Can you verify the remaining cases for " + topic + " and report the results?");
  }
  if (result === "failed") {
    if (/根因是|原因是|已定位|由.+导致|caused by|root cause is/iu.test(answer)) {
      add("针对已定位的原因，怎样修复「" + topic + "」并验证修复有效？",
        "How can we fix the identified cause of the " + topic + " failure and verify it?");
    } else {
      add("「" + topic + "」这次失败的根因是什么？请给出复现和排查步骤。",
        "What caused the " + topic + " failure, and how can we reproduce it?");
    }
  }
  if (result === "resolved" || (!result && /已(?:经)?(?:完成|实现|修改|增加|添加|接入)|\bimplemented\b/iu.test(answer))) {
    add("请检查「" + topic + "」这次改动还可能影响哪些场景，给出回归用例。",
      "Which scenarios could regress after the " + topic + " change? Please suggest test cases.");
  }
  const comparison = /对比|比较|区别|优缺点|哪种|哪一个|选型|compare|versus|\bvs\b/iu.test(question)
    || /方案[一二AB]|优缺点|alternatives/iu.test(answer);
  if (comparison) {
    if (history.some(text => /表格|列表对比|comparison table/iu.test(text)) && !/\|.*\|/u.test(answer)) {
      add("请用表格对比「" + topic + "」的适用场景、成本和限制。",
        "Can you compare the use cases, costs and limitations of " + topic + " in a table?");
    }
    add("「" + topic + "」实际选型时，你更推荐哪一种？为什么？",
      "Which option would you recommend for " + topic + " and why?");
  }
  if (/计划|步骤|实施方案|implementation plan|next steps/iu.test(answer) && !result) {
    add("请展开「" + topic + "」的第一步，给出具体做法和验收标准。",
      "What should I do first for " + topic + ", and how can I verify it?");
  }
  if (/统计|趋势|调研|研究|数据来源|statistics|research|trends/iu.test(question)) {
    add("「" + topic + "」有哪些可核对的数据来源？统计口径是否一致？",
      "Which sources support the findings on " + topic + ", and are their definitions comparable?");
  }
  const example = /举例|例子|示例|例如|为例|```|example/iu.test(answer + "\n" + question);
  if (!example) {
    const language = history.map(text => text.match(/\b(?:TypeScript|JavaScript|Python|Rust|Java|Go)\b/iu)?.[0]).find(Boolean);
    if (language && /代码|函数|算法|接口|编程|实现|code|function|algorithm|api\b/iu.test(question + answer)) {
      add("能用 " + language + " 写一个「" + topic + "」的最小可运行示例吗？",
        "Can you show a runnable " + language + " example of " + topic + "?");
    }
    add("能结合一个实际场景演示「" + topic + "」吗？",
      "Could you walk me through a practical example of " + topic + "?");
  }
  add("「" + topic + "」在哪些情况下不适用？有哪些替代做法？",
    "When is " + topic + " a poor fit, and what could I use instead?");
  return candidates;
}

export function predictNextMessage(messages: readonly Turn[]): string | null {
  const reply = messages.at(-1);
  if (!reply || reply.role !== "assistant" || reply.status !== "completed" || !reply.content.trim()) return null;
  const history = messages.slice(-12, -1).reverse()
    .filter(turn => turn.role === "user" && turn.status === "completed")
    .map(turn => turn.content.slice(0, 600).trim());
  const question = history[0];
  if (!question || /^(?:谢谢|感谢|好的?|明白了|不用了|结束|ok|thanks|thank you)[。！!.\s]*$/iu.test(question)) return null;

  const followUp = /^(?:请)?(?:继续|然后呢|再来|接着|展开|举个|举例|给个例子|具体点|详细点|还有呢|怎么做|为什么呢|定位失败的根因|continue\b|more\b|give (?:me )?an example)/iu;
  const topic = followUp.test(question) && !/[「“《]/u.test(question)
    ? history.slice(1).filter(text => !followUp.test(text)).map(topicOf).find(Boolean)
    : topicOf(question);
  if (!topic) return null;
  const answer = reply.content.slice(-3200).replace(/```[\s\S]*?(?:```|$)/gu, "```");
  return nextQuestions(topic, question, answer, history).find(candidate => !history.includes(candidate)) ?? null;
}
