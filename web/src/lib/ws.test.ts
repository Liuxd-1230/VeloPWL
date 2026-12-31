import assert from "node:assert/strict";
import { test } from "node:test";
import type { CircuitIR } from "../types";
import { SimWsClient } from "./ws.ts";

test("discard superseded and invalidated simulations while keeping canvas messages", () => {
  let socket: FakeSocket;
  class FakeSocket {
    static OPEN = 1;
    readyState = 1;
    sent: string[] = [];
    onmessage!: (event: { data: string }) => void;
    constructor() { socket = this; }
    send(text: string) { this.sent.push(text); }
    close() {}
    reply(type: string) { this.onmessage({ data: JSON.stringify({ type }) }); }
  }
  const globals = { WebSocket: globalThis.WebSocket, window: globalThis.window, document: globalThis.document };
  Object.assign(globalThis, {
    WebSocket: FakeSocket,
    window: { location: { protocol: "http:", host: "localhost" } },
    document: { querySelector: () => null },
  });
  try {
    const events: string[] = [];
    const client = new SimWsClient(() => {}, () => events.push("result"),
      () => events.push("error"), () => events.push("sync"));
    const run = (value: number) => client.run({} as CircuitIR, { value }, true);
    run(1);
    run(2);
    run(3);
    socket!.reply("canvas_sync");
    socket!.reply("result");
    assert.deepEqual(events, ["sync"]);
    assert.deepEqual(socket!.sent.map((s) => JSON.parse(s).overrides.value), [1, 3]);
    client.invalidate();
    socket!.reply("error");
    run(4);
    socket!.reply("result");
    assert.deepEqual(events, ["sync", "result"]);
    client.dispose();
  } finally {
    Object.assign(globalThis, globals);
  }
});

import { apiPiStream, type PiStreamEvent } from "../api";

test("rejects incomplete and mismatched Agent responses, accepting only one terminal event", async () => {
  const original = globalThis.fetch;
  const payload: Parameters<typeof apiPiStream>[0] = {
    request_id:"mine", prompt:"check", history:[], base_url:"", model:"", thinking_level:"off",
    circuit:{} as CircuitIR,
  };
  const events: PiStreamEvent[] = [];
  const read = (body:string) => {
    globalThis.fetch = async () => new Response(body);
    return apiPiStream(payload, e => events.push(e));
  };
  try {
    await assert.rejects(read("data: [DONE]\n"), /提前中断/);
    await assert.rejects(read('data: {"type":"agent_end","request_id":"other","proposal":{}}'), /不匹配/);
    await read('data: {"type":"error","message":"失败"}\n\ndata: {"type":"agent_end"}');
    assert.deepEqual(events, [{type:"error", message:"失败"}]);
  } finally {
    globalThis.fetch = original;
  }
});

import {accepted,emptyFields,fingerprint,parseTarget} from "./agentTask.ts";
test("tuning requires explicit finite ranges, optional positive ripple and a matching report",()=>{
  const fields={...emptyFields,lower:"0",upper:"1",v_min:"5",v_max:"5.1"};
  for (const overrides of [{lower:" "},{upper:"Infinity"},{ripple_mv:"0"},{v_min:"5.2"},{lower:"1"}])
    assert.equal(parseTarget("D",{...fields,...overrides}),null);
  const t=parseTarget("D",{...fields,ripple_mv:"1"})!;
  const m={param:"D",value:0.44,vout:5,ripple_mv:1,passed:true,samples:21,period_s:5e-6,residual:1e-9};
  assert.equal(accepted(t,m,{D:.44}),true);
  assert.equal(accepted(t,m,{D:.43}),false);
  for (const change of [{passed:false},{param:"Vin"},{vout:5.2},{ripple_mv:1.1},{samples:0},{residual:Infinity}])
    assert.equal(accepted(t,{...m,...change},{D:.44}),false);
});
test("checkpoint fingerprint includes overridden values and layout",async()=>{
  const a={parameters:{D:.4},layout:{x:10}};
  assert.equal(await fingerprint(a),await fingerprint(structuredClone(a)));
  assert.notEqual(await fingerprint(a),await fingerprint({...a,parameters:{D:.41}}));
  assert.notEqual(await fingerprint(a),await fingerprint({...a,layout:{x:11}}));
});

import { summarizeUsage, saveThread, listThreads, deleteThread, openThread, selectThread } from "./agentHistory.ts";
test("usage uses final context and weighted cache hits without inventing missing data",()=>{
  const a={input:100,output:5,cached:0,capacity:null};
  const b={input:900,output:10,cached:500,capacity:4096};
  assert.deepEqual(summarizeUsage([a,b]),{input:1000,output:15,context:900,capacity:4096,hit:50});
  assert.equal(summarizeUsage([a,{...b,cached:null}]).hit,null);
  assert.equal(summarizeUsage([a]).hit,0);
  assert.equal(summarizeUsage([]).input,null);
});
test("history survives reopening without serializing private drafts or settings",()=>{
  const values=new Map<string,string>();
  const mock={get length(){return values.size;},key:(i:number)=>[...values.keys()][i],getItem:(k:string)=>values.get(k),
    setItem:(k:string,v:string)=>values.set(k,v),removeItem:(k:string)=>values.delete(k)};
  const saved=["sessionStorage","localStorage"].map(k=>Object.getOwnPropertyDescriptor(globalThis,k));
  try {
    for(const k of ["sessionStorage","localStorage"]) Object.defineProperty(globalThis,k,{configurable:true,value:mock});
    const msg={id:"m",role:"assistant" as const,text:"answer",tuning:{base:"private"},apiKey:"secret",streaming:true};
    assert.ok(saveThread("one",[msg]));
    selectThread("one");
    assert.equal(openThread().id,"one");
    assert.match(listThreads()[0].messages[0].text,/中断/);
    assert.doesNotMatch(JSON.stringify(listThreads()),/secret|private/);
    deleteThread("one");
    assert.equal(listThreads().length,0);
  } finally {
    ["sessionStorage","localStorage"].forEach((key,i)=>{
      if(saved[i]) Object.defineProperty(globalThis,key,saved[i]!);else Reflect.deleteProperty(globalThis,key);
    });
  }
});
