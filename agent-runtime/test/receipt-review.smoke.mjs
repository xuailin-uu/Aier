import test from "node:test";
import assert from "node:assert/strict";
import {ReceiptReview} from "../dist/test-modules/receipt-review.js";
const items=[{content:"read error",status:"in_progress"}];

test("a verified unique binding can complete once",()=>{
  const review=new ReceiptReview();
  review.bind("call",items,"read error","user");
  assert.deepEqual(review.request("call").items,["read error"]);
  review.check("call","key",0);
  assert.equal(review.take("key",items,"user")[0].status,"completed");
  assert.equal(review.take("key",items,"user"),undefined);
});
test("stale, incomplete, repeated and unverified work remains pending",()=>{
  const review=new ReceiptReview();
  for(const kind of ["partial","old","duplicate","user","download","search"]){
    const list=kind==="duplicate"?[...items,...items]:items;
    review.bind("call",list,"read error","user");
    if(kind==="old")review.revised();
    review.check("call","key",["partial","search","download"].includes(kind)?null:0);
    assert.equal(review.take("key",list,kind==="user"?"new":"user"),undefined,kind);
  }
});

test("a background receipt cannot skip an earlier open item",()=>{
  const review=new ReceiptReview();
  const list=[...items,{content:"next",status:"pending"}];
  review.bind("call",list,"next","user");
  review.check("call","key",1);
  assert.equal(review.take("key",list,"user"),undefined);
});
