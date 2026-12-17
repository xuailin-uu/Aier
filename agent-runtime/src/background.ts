import { ReceiptReview } from "./receipt-review.js";
import { z } from "zod";
import { tool } from "langchain";
import { ToolMessage } from "@langchain/core/messages";
import { currentToolId } from "./sandbox.js";
import { toolSlots } from "./context-reader.js";
import { AgentFailure, errorCode, type Configuration, type RunControl } from "./protocol.js";

const goal = z.discriminatedUnion("kind", [
  z.strictObject({ kind:z.literal("search"), query:z.string().trim().min(1).max(400) }),
  z.strictObject({ kind:z.literal("download"), url:z.url(), sha256:z.string().regex(/^[0-9a-f]{64}$/i).optional(), mime:z.string().optional() }),
  z.strictObject({ kind:z.literal("evidence"), source:z.uuid(), call:z.string().min(1), offset:z.uint32(), target:z.discriminatedUnion("kind",[
    z.strictObject({kind:z.literal("end")}),z.strictObject({kind:z.literal("range"),end:z.uint32()}),
    z.strictObject({kind:z.literal("until"),literal:z.string().min(1)})]) }),
]);
const handle = z.string().regex(/^[0-9a-f]{64}$/);
const record = z.object({ handle, spec:goal, state:z.enum(["accepted","received","completed","failed","cancelled","consumed"]),
  payload:z.unknown(),report:z.unknown(),candidate:z.uint32().nullish() });
type Job = z.infer<typeof record>;
type Review = (job:Job,signal:AbortSignal)=>Promise<string>;
const start = z.strictObject({ action:z.literal("start"), job:goal, completeTodo:z.string().min(1).optional() });
const follow = z.strictObject({ action:z.enum(["collect","cancel"]), handle });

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
  private async host(action:string, key?:string, data?:unknown, active?:string){
    return record.parse(await this.control.storage({op:"background",action,handle:key,data,active},
      action==="execute" ? Math.max(this.config.runtimeParameters.DEPENDENCY_TIMEOUT_S,this.config.runtimeParameters.SEARCH_TIMEOUT_S)*1000+15_000 : undefined));
  }
  private launch(job:Job,call?:string){
    const key=job.handle;
    if (job.state==="consumed" || job.state==="cancelled") return;
    this.open.add(key);
    if(this.work.has(key) || !["accepted","received"].includes(job.state))return;
    const abort=new AbortController();
    const signal=AbortSignal.any([abort.signal,this.control.abort.signal]);
    const done=this.delegate(async()=>{
      try {
        signal.throwIfAborted();
        const source=job.state==="accepted"?await this.host("execute",key,call ? this.plans.request(call):undefined):job;
        if(source.state!=="received")return;
        await this.control.boundary();
        signal.throwIfAborted();
        if(call)this.plans.check(call,key,source.candidate);
        const report=source.spec.kind==="evidence"?"Evidence received":await this.review?.(source,signal);
        if(!report) throw new AgentFailure("ai.agent_empty_response");
        signal.throwIfAborted();
        await this.host("report",key,report);
      } catch(error){
        if(!signal.aborted) await this.host("fail",key,{error:errorCode(error)});
      }
    }).catch(error=>{ if(!signal.aborted)this.control.stop(error); });
    this.work.set(key,{abort,done});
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
    const result=z.discriminatedUnion("action",[start,follow]).safeParse(args);
    if(!result.success)return false;
    if(result.data.action!=="start" || result.data.job.kind==="evidence")return true;
    if(!this.config.delegationWebSearch)return false;
    if(result.data.job.kind==="download"){
      const url=new URL(result.data.job.url);
      if(url.protocol!=="https:"||url.search||url.hash||url.username||url.password||url.port)return false;
    }
    return true;
  }
  tool(){
    return tool(async (raw,runtime)=>{
      const args=z.discriminatedUnion("action",[start,follow]).parse(raw);
      const id=runtime.toolCall?.id??"";
      const respond=(data:unknown,failed=false)=>new ToolMessage({name:"background_task",tool_call_id:id,
        content:JSON.stringify(data),status:failed?"error":"success"});
      if(args.action==="start"){
        if(args.job.kind!=="evidence"&&!this.config.delegationWebSearch)return respond({error:"ai.agent_tool_not_allowed"},true);
        const job=await this.host("start",undefined,args.job,currentToolId());
        this.launch(job,currentToolId());
        return respond({handle:job.handle,state:job.state,notice:"Collect by handle to obtain the verified result."});
      }
      const work=this.work.get(args.handle);
      if(args.action==="cancel") work?.abort.abort();
      else await work?.done;
      const result=await this.host(args.action,args.handle,undefined,currentToolId());
      await work?.done;
      this.open.delete(args.handle);
      return respond(result,args.action==="collect" && (result.state==="cancelled" || !!(result.report && typeof result.report==="object" && "error" in result.report)));
    },{
      name:"background_task",
      description:"start job {kind:evidence,source,call,offset,target}"+
        (this.config.delegationWebSearch?", {kind:search,query} or {kind:download,url,sha256?,mime?} for explicit public HTTPS downloads":"")+
        ". Work meanwhile. collect/cancel handles before ending. completeTodo: exact todo + literal hit or SHA256.",
      schema:z.strictObject({action:z.enum(["start","collect","cancel"]),job:z.record(z.string(),z.unknown()).optional(),
        completeTodo:z.string().optional(),handle:z.string().optional()}),
    });
  }
}
