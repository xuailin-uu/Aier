import { randomUUID } from "node:crypto";
import { z } from "zod";
import { AgentFailure, errorCode } from "./protocol.js";

const message = z.object({
  role: z.enum(["user","assistant","developer","system","tool"]),
  content: z.union([z.string(), z.array(z.object({ text: z.string().optional(), image_url: z.object({ url:z.string() }).optional() }))]).nullish(),
  tool_calls: z.array(z.object({ id:z.string(), function:z.object({name:z.string(),arguments:z.string()}) })).optional(),
  tool_call_id:z.string().optional(),
});
const completion = z.object({
  model:z.string(), messages:z.array(message),
  tools:z.array(z.object({function:z.object({ name:z.string(), description:z.string().optional(), parameters:z.unknown() })})).optional(),
  tool_choice:z.enum(["auto","required","none"]).optional(),
}).passthrough();

export function googleBody(input: unknown, project:string | null, signatures:Map<string,string>) {
  const parsed=completion.safeParse(input);
  if (!parsed.success || project === "") throw new AgentFailure("ai.unsupported_parameter");
  const body=parsed.data;
  const system:unknown[]=[], contents:unknown[]=[];
  const calls=new Map<string,string>();
  for(const item of body.messages){
    const parts:unknown[]=[];
    if(item.role==="tool"){
      const name=calls.get(item.tool_call_id ?? "");
      if(!name) throw new AgentFailure("ai.agent_tool_result_invalid");
      parts.push({functionResponse:{name,response:{result:item.content}}});
    }else if(typeof item.content==="string"){
      if(item.content || !item.tool_calls?.length) parts.push({text:item.content});
    }else for(const block of item.content ?? []){
      if(block.text!==undefined) parts.push({text:block.text});
      else {
        const match=block.image_url?.url.match(/^data:([^;]+);base64,(.+)$/s);
        if(!match)throw new AgentFailure("ai.unsupported_media");
        parts.push({inlineData:{mimeType:match[1],data:match[2]}});
      }
    }
    for(const call of item.tool_calls ?? []){
      calls.set(call.id,call.function.name);
      parts.push({functionCall:{name:call.function.name,args:JSON.parse(call.function.arguments)},thoughtSignature:signatures.get(call.id)});
    }
    if(item.role==="system"||item.role==="developer") system.push(...parts);
    else contents.push({role:item.role==="assistant"?"model":"user",parts});
  }
  for(const id of signatures.keys()) if(!calls.has(id))signatures.delete(id);
  const generationConfig: Record<string,unknown>={};
  const native = project === null;
  const extras: Record<string,unknown>={};
  const fields:Record<string,string>={temperature:"temperature",top_p:"topP",top_k:"topK",max_tokens:"maxOutputTokens",max_completion_tokens:"maxOutputTokens",frequency_penalty:"frequencyPenalty",presence_penalty:"presencePenalty",seed:"seed",stop:"stopSequences"};
  for(const [key,value] of Object.entries(body)){
    if(["messages","model","stream","stream_options","tools","tool_choice"].includes(key))continue;
    if(native && ["safetySettings","cachedContent"].includes(key)){extras[key]=value;continue;}
    if(native && key==="generationConfig")continue;
    if(!Object.hasOwn(fields,key))throw new AgentFailure("ai.unsupported_parameter");
    generationConfig[fields[key]]=value;
  }
  if(native && body.generationConfig!==undefined){
    const config=z.record(z.string(),z.unknown()).safeParse(body.generationConfig);
    if(!config.success)throw new AgentFailure("ai.unsupported_parameter");
    Object.assign(generationConfig,config.data);
  }
  const functions=body.tools?.map(({function:fn})=> native
    ? {name:fn.name,description:fn.description,parametersJsonSchema:fn.parameters} : fn);
  const mode=body.tool_choice && ({auto:"AUTO",required:"ANY",none:"NONE"} as const)[body.tool_choice];
  return {requestId:randomUUID(),model:body.model,project,userAgent:native?undefined:"antigravity",request:{...extras,contents,generationConfig,
    systemInstruction:system.length?{parts:system}:undefined,
    tools:functions?.length?[{functionDeclarations:functions}]:undefined,
    toolConfig:mode?{functionCallingConfig:{mode}}:undefined}};
}

const envelope=z.object({response:z.object({
  promptFeedback: z.object({ blockReason: z.string().optional() }).nullish(),
  candidates:z.array(z.object({finishReason:z.string().optional(),content:z.object({parts:z.array(z.object({
    text:z.string().optional(),thought:z.boolean().optional(),thoughtSignature:z.string().optional(),
    functionCall:z.object({name:z.string(),args:z.unknown()}).optional(),
  }))}).optional()})).optional(),
  usageMetadata:z.object({cachedContentTokenCount:z.number().optional(),promptTokenCount:z.number().optional(),candidatesTokenCount:z.number().optional(),totalTokenCount:z.number().optional()}).optional(),
})});

const filteredFinishes = new Set(["SAFETY", "RECITATION", "BLOCKLIST", "PROHIBITED_CONTENT", "SPII",
  "IMAGE_SAFETY", "IMAGE_PROHIBITED_CONTENT", "IMAGE_RECITATION", "MODEL_ARMOR"]);

// Keep the SDK's event stream contract, including tool IDs and a real provider finish event.
export function googleStream(response:Response,model:string,signatures:Map<string,string>,native=false,
  onUsage?: (usage: NonNullable<z.infer<typeof envelope>["response"]["usageMetadata"]>) => void){
  if(!response.body || !response.headers.get("content-type")?.includes("text/event-stream"))throw new AgentFailure("ai.invalid_response");
  const id=randomUUID(), encoder=new TextEncoder();
  let pending="", index=0, finished=false;
  function event(raw:string,controller:TransformStreamDefaultController<Uint8Array>){
    const data=raw.split(/\r?\n/).filter(line=>line.startsWith("data:")).map(line=>line.slice(5).trimStart()).join("\n");
    if(!data || data==="[DONE]")return;
    const value=JSON.parse(data);
    if (value.error) {
      const code = errorCode({ status: value.error.code, error: value.error });
      throw new AgentFailure(code === "ai.agent_runtime_interrupted" ? "ai.provider_stream_failed" : code);
    }
    const parsed=envelope.safeParse(native?{response:value}:value);
    if(!parsed.success)throw new AgentFailure("ai.provider_stream_failed");
    const {candidates,usageMetadata:usage,promptFeedback}=parsed.data.response;
    if (usage) onUsage?.(usage);
    const candidate=candidates?.[0];
    const reason = candidate?.finishReason;
    if ((promptFeedback?.blockReason && promptFeedback.blockReason !== "BLOCK_REASON_UNSPECIFIED")
      || (reason && filteredFinishes.has(reason))) throw new AgentFailure("ai.content_filtered");
    const emit=(delta:Record<string,unknown>,finish_reason:string|null=null,counts?:unknown)=>controller.enqueue(encoder.encode("data: "+JSON.stringify({
      id,model,object:"chat.completion.chunk",created:Math.floor(Date.now()/1000),choices:[{index:0,delta:{role:"assistant",...delta},finish_reason}],usage:counts})+"\n\n"));
    for(const part of candidate?.content?.parts ?? []){
      if(part.text)emit(part.thought?{reasoning_content:part.text}:{content:part.text});
      if(part.functionCall){
        const callId=randomUUID();
        if(part.thoughtSignature)signatures.set(callId,part.thoughtSignature);
        emit({tool_calls:[{index:index++,id:callId,type:"function",function:{name:part.functionCall.name,arguments:JSON.stringify(part.functionCall.args??{})}}]});
      }
    }
    if(reason && !["STOP","MAX_TOKENS"].includes(reason))throw new AgentFailure("ai.provider_stream_failed");
    if(reason || usage) emit({}, reason ? reason==="MAX_TOKENS"?"length":index?"tool_calls":"stop" : null,
      usage ? {prompt_tokens:usage.promptTokenCount,completion_tokens:usage.candidatesTokenCount,total_tokens:usage.totalTokenCount,
        prompt_tokens_details:{cached_tokens:usage.cachedContentTokenCount}}:undefined);
    if(reason)finished=true;
  }
  const stream=response.body.pipeThrough(new TextDecoderStream()).pipeThrough(new TransformStream<string,Uint8Array>({
    transform(chunk,controller){
      const records=(pending+chunk).split(/\r?\n\r?\n/);
      pending=records.pop()??"";
      for(const record of records)event(record,controller);
    },
    flush(controller){
      if(pending)event(pending,controller);
      if(!finished)throw new AgentFailure("ai.agent_model_interrupted");
      controller.enqueue(encoder.encode("data: [DONE]\n\n"));
    },
  }));
  return new Response(stream,{headers:{"content-type":"text/event-stream"}});
}
