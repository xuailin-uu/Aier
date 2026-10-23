import { describe, expect, it } from "vitest";
import type { DatabaseTableDefinition, DatabaseValue } from "../../lib/ipc/bindings";
import { editableValue, TableDrafts, tableRowIdentity } from "./table-drafts";
const definition: DatabaseTableDefinition = { totalRows: null, database:"fixture",schema:null,table:"values",engine:"InnoDB",schemaHash:"a".repeat(64),keyColumns:["id"],editable:true,readOnlyReason:null,columns:[
  {name:"id",dataType:"bigint",nativeType:"bigint unsigned",typeHash:"a".repeat(64),expressionHash:"a".repeat(64),nullable:false,generated:false,autoIncrement:false,hasDefault:false,defaultHash:"a".repeat(64),collation:null,numericPrecision:20,numericScale:0,maxCharacters:null,editable:true},
  {name:"value",dataType:"text",nativeType:"text",typeHash:"a".repeat(64),expressionHash:"a".repeat(64),nullable:true,generated:false,autoIncrement:false,hasDefault:true,defaultHash:"a".repeat(64),collation:"utf8mb4_0900_ai_ci",numericPrecision:null,numericScale:null,maxCharacters:"65535",editable:true},
] };
const row: DatabaseValue[] = [{type:"integer",value:"18446744073709551615"},{type:"text",value:"old",truncated:false},{type:"text",value:"b".repeat(64),truncated:false}];
const identity = () => { const value = tableRowIdentity(definition,row); if (!value) throw new Error("fixture identity"); return value; };

describe("table drafts preserve identity and unsaved changes", () => {
  it("keeps exact keys, original hashes and values outside the immutable result row", () => {
    const drafts = new TableDrafts(); const key = identity();
    drafts.set("tab",definition,key,"value",{type:"scalar",value:"new"},{type:"scalar",value:"old"});
    expect(drafts.changes("tab")).toEqual([{type:"update",originalKey:[{column:"id",value:{type:"scalar",value:"18446744073709551615"}}],originalHash:"b".repeat(64),values:[{column:"value",value:{type:"scalar",value:"new"}}]}]);
    expect(row[1]).toEqual({type:"text",value:"old",truncated:false});
    drafts.reset("tab",definition,key.id,"value"); expect(drafts.isDirty("tab")).toBe(false);
  });
  it("distinguishes null, empty, default and unchanged values", () => {
    const drafts = new TableDrafts(),key=identity();
    for (const value of [{type:"null"},{type:"scalar",value:""},{type:"default"}] as const) { drafts.set("tab",definition,key,"value",value,{type:"scalar",value:"old"}); expect(drafts.changes("tab")[0]).toMatchObject({values:[{column:"value",value}]}); }
    drafts.set("tab",definition,key,"value",{type:"scalar",value:"old"},{type:"scalar",value:"old"}); expect(drafts.isDirty("tab")).toBe(false);
  });
  it("keeps edits while marking delete, restores them on undo and removes new rows locally", () => {
    const drafts = new TableDrafts(),key=identity();drafts.set("tab",definition,key,"value",{type:"scalar",value:"new"},null);drafts.toggleDelete("tab",definition,key);expect(drafts.changes("tab")[0]?.type).toBe("delete");drafts.toggleDelete("tab",definition,key);expect(drafts.changes("tab")[0]).toMatchObject({type:"update",values:[{column:"value",value:{type:"scalar",value:"new"}}]});
    const added=drafts.insert("tab",definition);drafts.set("tab",definition,added,"value",{type:"scalar",value:"inserted"},null);expect(drafts.inserted("tab")).toHaveLength(1);drafts.toggleDelete("tab",definition,added);expect(drafts.inserted("tab")).toHaveLength(0);
  });
  it("deletes selected rows atomically, removes new rows locally, and preserves other drafts", () => {
    const drafts = new TableDrafts(), first = identity(), second = { ...identity(), id: "row:2", originalKey: [{ column: "id", value: { type: "scalar" as const, value: "2" } }] };
    drafts.set("tab", definition, second, "value", { type: "scalar", value: "kept" }, null);
    const added = drafts.insert("tab", definition);
    drafts.deleteRows("tab", definition, [first, added]);
    expect(drafts.inserted("tab")).toHaveLength(0);
    expect(drafts.changes("tab")).toEqual(expect.arrayContaining([expect.objectContaining({ type: "delete", originalHash: first.originalHash }), expect.objectContaining({ type: "update", values: [{ column: "value", value: { type: "scalar", value: "kept" } }] })]));
    drafts.deleteRows("tab", definition, [first]);
    expect(drafts.changes("tab").filter((change) => change.type === "delete")).toHaveLength(1);
  });
  it("rolls back a batch when a stale hash or the global row budget rejects it", () => {
    const drafts = new TableDrafts(), first = identity();
    drafts.set("tab", definition, first, "value", { type: "scalar", value: "kept" }, null);
    const other = { ...first, id: "other" };
    expect(() => drafts.deleteRows("tab", definition, [other, { ...first, originalHash: "c".repeat(64) }])).toThrow("目标行已变化");
    expect(drafts.count("tab")).toBe(1);
    expect(drafts.changes("tab")[0]?.type).toBe("update");
    expect(() => drafts.deleteRows("tab", definition, Array.from({ length: 101 }, (_, index) => ({ ...first, id: `batch:${index}` })))).toThrow("100 行");
    expect(drafts.count("tab")).toBe(1);
  });
  it("refuses readonly targets, stale definitions and oversized values without losing earlier changes", () => {
    const drafts = new TableDrafts(),key=identity();drafts.set("tab",definition,key,"value",{type:"scalar",value:"kept"},null);
    expect(()=>drafts.set("tab",{...definition,editable:false},key,"value",{type:"scalar",value:"bad"},null)).toThrow("只读");
    expect(()=>drafts.set("tab",{...definition,schemaHash:"c".repeat(64)},key,"value",{type:"scalar",value:"bad"},null)).toThrow("定义已变化");
    expect(()=>drafts.set("tab",definition,key,"value",{type:"scalar",value:"中".repeat(100000)},null)).toThrow("256 KiB");
    expect(drafts.changes("tab")[0]).toMatchObject({values:[{column:"value",value:{type:"scalar",value:"kept"}}]});
  });
  it("allows edits in more than eight table tabs while retaining the shared row budget", () => {
    const drafts = new TableDrafts();
    for (let index = 0; index < 12; index++) drafts.insert(`tab-${index}`, definition);
    expect(drafts.count()).toBe(12);
    expect(drafts.isDirty("tab-11")).toBe(true);
  });
  it("caps global pending rows and preserves every accepted row when the next edit is rejected", () => {
    const drafts = new TableDrafts();for(let i=0;i<100;i++)drafts.insert("tab",definition);expect(()=>drafts.insert("tab",definition)).toThrow("100 行");expect(drafts.count()).toBe(100);drafts.clear("tab");expect(drafts.count()).toBe(0);
  });
  it("retains cells hidden by a pending deletion in its memory and byte budgets", () => {
    const drafts = new TableDrafts();let accepted=0;
    for(let i=0;i<10;i++){const key={...identity(),id:`row:${i}`};try{drafts.set("tab",definition,key,"value",{type:"scalar",value:"x".repeat(200000)},null);drafts.toggleDelete("tab",definition,key);accepted++;}catch{break;}}
    expect(accepted).toBeGreaterThan(0);expect(accepted).toBeLessThan(10);expect(drafts.count()).toBe(accepted);
  });
  it("blocks replay after an uncertain save until edits are explicitly cleared", () => {
    const drafts = new TableDrafts(),key=identity();drafts.set("tab",definition,key,"value",{type:"scalar",value:"pending"},null);drafts.markUncertain("tab");expect(()=>drafts.set("tab",definition,key,"value",{type:"scalar",value:"retry"},null)).toThrow("结果未确认");expect(drafts.isDirty("tab")).toBe(true);drafts.clear();expect(drafts.isUncertain("tab")).toBe(false);
  });
  it("never derives a writable identity from a null, truncated or unsupported key", () => {
    expect(tableRowIdentity(definition,[{type:"null"},row[1]!,row[2]!])).toBeNull();
    expect(tableRowIdentity(definition,[{type:"text",value:"partial",truncated:true},row[1]!,row[2]!])).toBeNull();
    expect(editableValue({type:"text",value:"partial",truncated:true})).toBeNull();
    expect(editableValue({type:"temporal",value:"2024-02-29 01:02:03",nativeType:"TIMESTAMP",zone:"UTC"})).toEqual({type:"scalar",value:"2024-02-29 01:02:03"});
  });
});
