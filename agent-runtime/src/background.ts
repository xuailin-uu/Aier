import { ReceiptReview } from "./receipt-review.js";
import { z } from "zod";
import { tool } from "langchain";
import { ToolMessage } from "@langchain/core/messages";
import { currentToolId, wslRuntimeUnavailable } from "./sandbox.js";
import { toolSlots } from "./context-reader.js";
import { COMMAND_TIMEOUT_MAX_MS, AgentFailure, errorCode, type Configuration, type RunControl } from "./protocol.js";

const goal = z.discriminatedUnion("kind", [
  z.strictObject({ kind:z.literal("search"), query:z.string().trim().min(1).max(400) }),
  z.strictObject({ kind:z.literal("download"), url:z.url(), sha256:z.string().regex(/^[0-9a-f]{64}$/i).optional(), mime:z.string().optional() }),
  z.strictObject({ kind:z.literal("command"), command:z.string().trim().min(1), timeoutMs:z.int().min(1).max(COMMAND_TIMEOUT_MAX_MS).optional(), verify:z.string().trim().min(1).optional() }),
  z.strictObject({ kind:z.literal("evidence"), source:z.uuid(), call:z.string().min(1), offset:z.uint32(), target:z.discriminatedUnion("kind",[
    z.strictObject({kind:z.literal("end")}),z.strictObject({kind:z.literal("range"),end:z.uint32()}),
    z.strictObject({kind:z.literal("until"),literal:z.string().min(1)})]) }),
]);
const handle = z.string().regex(/^[0-9a-f]{64}$/);
const hostCommand = z.strictObject({ kind: z.literal("hostCommand"), call: z.string().min(1),
  timeoutMs: z.int().positive().max(COMMAND_TIMEOUT_MAX_MS) });
const record = z.object({ handle, spec:z.union([goal, hostCommand]), state:z.enum(["accepted","received","completed","failed","cancelled","consumed"]),
  payload:z.unknown(),report:z.unknown(),candidate:z.uint32().nullish() });
type Job = z.infer<typeof record>;
type Review = (job:Job,signal:AbortSignal)=>Promise<string>;
const start = z.strictObject({
  action:z.literal("start"), job:goal, completeTodo:z.string().min(1).optional(), independent:z.literal(true).optional(),
}).refine(args => !args.independent || args.job.kind === "evidence" && args.completeTodo !== undefined);
const follow = z.strictObject({ action:z.enum(["collect","cancel"]), handle,
  waitMs:z.int().min(0).max(360_000).optional(),
}).refine(args => args.action === "collect" || args.waitMs === undefined);

export class BackgroundTasks {
  readonly plans=new ReceiptReview();
  private readonly work=new Map<string,{ abort:AbortController; done:Promise<void> }>();
  private readonly open=new Set<string>();
  private readonly slots;
  review?: Review;

  constructor(private readonly control:RunControl, private readonly config:Configuration) {
    this.slots=toolSlots(config.runtimeParameters);
  }
  async delegate<T>(fn:()=>Promise<T>|T) {
    const slot=this.slots("task");
    await slot.previous;
    try { await this.control.boundary(); return await fn(); }
    finally { slot.release(); }
  }
  private async host(action:string, key?:string, data?:unknown, active?:string, deadlineMs?:number){
    return record.parse(await this.control.storage({op:"background",action,handle:key,data,active}, deadlineMs));
  }
  private launch(job:Job,call?:string, command?: { command: string; verify?: string }){
    const key=job.handle;
    if (job.state==="consumed" || job.state==="cancelled") return;
    this.open.add(key);
    if(this.work.has(key) || !["accepted","received"].includes(job.state))return;
    if (job.spec.kind === "hostCommand") {
      this.trackCommand(key, job.spec.timeoutMs);
      return;
    }
    const abort=new AbortController();
    const signal=AbortSignal.any([abort.signal,this.control.abort.signal]);
    const done=this.delegate(async()=>{
      try {
        signal.throwIfAborted();
        const params = this.config.runtimeParameters;
        const deadline = job.spec.kind === "command"
          ? (job.spec.timeoutMs ?? (this.config.project ? params.PROJECT_COMMAND_TIMEOUT_S : params.SANDBOX_COMMAND_TIMEOUT_S) * 1000)
          : Math.max(params.DEPENDENCY_TIMEOUT_S, params.SEARCH_TIMEOUT_S) * 1000;
        const plan = call ? this.plans.request(call) : undefined;
        const input = job.spec.kind === "command" ? { ...command, plan } : plan;
        const source=job.state==="accepted"
          ? await this.host("execute",key,input,undefined,deadline + 15_000)
          : job;
        if(source.state!=="received")return;
        await this.control.boundary();
        signal.throwIfAborted();
        if(call)this.plans.check(call,key,source.candidate);
        const report=source.spec.kind==="command"?"Command receipt received"
          : source.spec.kind==="evidence"?"Evidence received":await this.review?.(source,signal);
        if(!report) throw new AgentFailure("ai.agent_empty_response");
        signal.throwIfAborted();
        await this.host("report",key,report);
      } catch(error){
        if(!signal.aborted) await this.host("fail",key,{error:errorCode(error)});
      }
    }).catch(error=>{ if(!signal.aborted)this.control.stop(error); });
    this.work.set(key,{abort,done});
  }
  trackCommand(key: string, timeoutMs: number) {
    this.open.add(key);
    if (this.work.has(key)) return;
    const abort = new AbortController();
    // Await the original host operation. This RPC never starts a shell process.
    const receipt = this.host("awaitCommand", key, undefined, undefined, timeoutMs + 35_000)
      .then(() => undefined)
      .catch(error => { if (!abort.signal.aborted && !this.control.abort.signal.aborted) this.control.stop(error); });
    const closed = new Promise<void>(resolve => abort.signal.addEventListener("abort", () => resolve(), { once: true }));
    this.work.set(key, { abort, done: Promise.race([receipt, closed]) });
  }
  async restore(){
    const keys=z.array(handle).parse(await this.control.storage({op:"background",action:"restore"}));
    for(const key of keys) this.launch(await this.host("get",key));
  }
  pending(){return [...this.open];}
  async close(){
    for(const {abort} of this.work.values())abort.abort();
    await Promise.all([...this.work.values()].map(job=>job.done));
  }
  valid(args:unknown){
    const result=z.union([start,follow]).safeParse(args);
    if(!result.success)return false;
    if(result.data.action!=="start" || ["evidence","command"].includes(result.data.job.kind))return true;
    if(!this.config.delegationWebSearch)return false;
    if(result.data.job.kind==="download"){
      const url=new URL(result.data.job.url);
      if(url.protocol!=="https:"||url.search||url.hash||url.username||url.password||url.port)return false;
    }
    return true;
  }
  tool(){
    return tool(async (raw,runtime)=>{
      const args=z.union([start,follow]).parse(raw);
      const id=runtime.toolCall?.id??"";
      const respond=(data:unknown,failed=false, kwargs?: Record<string, unknown>)=>new ToolMessage({
        name:"background_task",tool_call_id:id, content:JSON.stringify(data),status:failed?"error":"success",
        additional_kwargs: kwargs,
      });
      if(args.action==="start"){
        if(!["evidence","command"].includes(args.job.kind)&&!this.config.delegationWebSearch)return respond({error:"ai.agent_tool_not_allowed"},true);
        const job=await this.host("start",undefined,args.job,currentToolId());
        this.launch(job,currentToolId(), args.job.kind === "command" ? {
          command: args.job.command, verify: args.job.verify,
        } : undefined);
        return respond({handle:job.handle,state:job.state,notice:"Collect by handle to obtain the verified result."});
      }
      const work=this.work.get(args.handle);
      if(args.action==="cancel") work?.abort.abort();
      else if(work && args.waitMs !== undefined){
        let timer: ReturnType<typeof setTimeout> | undefined;
        try {
          if(args.waitMs > 0) await Promise.race([work.done, new Promise<void>(resolve => {
            timer = setTimeout(resolve, args.waitMs);
          })]);
        } finally {
          if(timer !== undefined) clearTimeout(timer);
        }
        const status = await this.host("get", args.handle);
        if(status.state === "accepted" || status.state === "received") {
          return respond({ handle: status.handle, state: status.state, notice: "Collect again when ready." });
        }
      } else await work?.done;
      const result=await this.host(args.action,args.handle,undefined,currentToolId());
      await work?.done;
      this.open.delete(args.handle);
      const payload = result.spec.kind === "hostCommand" ? z.object({
        exitCode: z.number().nullable(), error: z.string().nullable().optional(), notStarted: z.boolean().optional(),
      }).safeParse(result.payload).data : undefined;
      const failure = z.object({ error: z.string() }).safeParse(result.report).data?.error;
      const outcome = result.spec.kind === "hostCommand" ? {
        desktopBashCall: result.spec.call,
        ...((wslRuntimeUnavailable(failure) || (payload && ((payload.notStarted && wslRuntimeUnavailable(payload.error))
          || (!payload.error && [126, 127].includes(payload.exitCode ?? -1)))))
          && { desktopBashUnavailable: true }),
        ...(failure === "ai.agent_operation_uncertain" && { desktopUncertainCommand: result.spec.call }),
      } : undefined;
      return respond(result,args.action==="collect" && (result.state==="cancelled" ||
        !!failure || !!(payload && (payload.error || payload.exitCode !== 0))), outcome);
    },{
      name:"background_task",
      description:"start job {kind:evidence,source,call,offset,target} or {kind:command,command,timeoutMs?,verify?} for offline WSL. A verify command requests staged project edits and requires existing write authorization"+
        (this.config.delegationWebSearch?", {kind:search,query} or {kind:download,url,sha256?,mime?} for explicit public HTTPS downloads":"")+
        ". Work meanwhile; collect with waitMs:0 to poll without stopping the job. Collect or cancel pending handles before ending. completeTodo: exact todo + literal hit or SHA256. Set independent:true only for evidence with no prerequisite.",
      schema:z.strictObject({action:z.enum(["start","collect","cancel"]),job:z.record(z.string(),z.unknown()).optional(),
        completeTodo:z.string().optional(),independent:z.literal(true).optional(),
        handle:z.string().optional(),waitMs:z.int().min(0).max(360_000).optional()}),
    });
  }
}
