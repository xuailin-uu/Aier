import { isDeepStrictEqual } from "node:util";

type Todo = { content:string; status:"pending"|"in_progress"|"completed" };
type Binding = { revision:number; user?:string; items:Todo[]; content:string; independent:boolean };

// Rust checks the proof on the bounded blocking pool. The main graph alone
// can commit it, after rechecking the exact plan and last user message.
export class ReceiptReview {
  private revision=0;
  private readonly bindings=new Map<string,Binding>();
  private readonly proposals=new Map<string,{binding:Binding; index:number}>();

  bind(id:string,items:Todo[],content:string,user?:string,independent=false){
    this.bindings.set(id,{items:structuredClone(items),content,user,independent,revision:this.revision});
  }
  request(id:string){
    const binding=this.bindings.get(id);
    if(binding)return {items:binding.items.map(todo=>todo.content),content:binding.content};
  }
  revised(){
    this.revision++;
    this.bindings.clear();
    this.proposals.clear();
  }
  check(id:string,key:string,index?:number|null){
    const binding=this.bindings.get(id);
    this.bindings.delete(id);
    if(binding && index!=null && binding.revision===this.revision &&
       binding.items[index]?.content===binding.content &&
       binding.items.filter(t=>t.content===binding.content).length===1) this.proposals.set(key,{binding,index});
  }
  take(key:string,items:Todo[],user?:string){
    const proposal=this.proposals.get(key);
    this.proposals.delete(key);
    if(!proposal)return;
    const {binding,index}=proposal;
    if(binding.revision!==this.revision || binding.user!==user || !isDeepStrictEqual(binding.items,items))return;
    const firstOpen = items.findIndex(item=>item.status!=="completed");
    if(index!==firstOpen && (!binding.independent || items[index]?.status!=="pending"))return;
    return items.map((item,i)=>i===index?{...item,status:"completed" as const}:item);
  }
}
