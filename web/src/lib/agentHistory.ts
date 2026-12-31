export type Usage = {input:number|null; output:number|null; cached:number|null; capacity:number|null};
export type SavedMessage = {id:string;role:"assistant"|"user";text:string;model?:string;usage?:Usage[];drawing?:string};
export type Thread = {id:string;updated:number;messages:SavedMessage[]};
const prefix="velopwl.chat.v1.";
const active="velopwl.activeChat";
export function listThreads():Thread[] {
  const threads:Thread[]=[];
  try {
    for(let i=0;i<localStorage.length;i++){
      const key=localStorage.key(i);
      if(!key?.startsWith(prefix)) continue;
      try {
        const t=JSON.parse(localStorage.getItem(key) ?? "null");
        if(t && prefix+t.id===key && Array.isArray(t.messages) && t.messages.length &&
          t.messages.every((m:SavedMessage)=>typeof m.text==="string" && ["user","assistant"].includes(m.role)))
          threads.push(t);
      } catch { /* A broken entry must not make other conversations unreadable. */ }
    }
  } catch {return [];}
  return threads.sort((a,b)=>b.updated-a.updated);
}
export function openThread():Thread {
  const all=listThreads();
  try {
    const id=sessionStorage.getItem(active);
    const current=id ? all.find(t=>t.id===id) : all[0];
    if(current) return current;
  } catch { /* storage unavailable */ }
  return {id:crypto.randomUUID(),updated:Date.now(),messages:[]};
}
export function selectThread(id:string) {
  try {sessionStorage.setItem(active,id);} catch { /* ephemeral */ }
}
export function saveThread(id:string, messages:(SavedMessage & {streaming?:boolean})[]) {
  if(!messages.length) return true;
  // Explicit allowlist. No API config, private circuit snapshots or executable drafts.
  const saved=messages.slice(-160).map(({id,role,text,model,usage,drawing,streaming})=>({
    id,role,text:text.slice(0,24000)+(streaming?"\n（上次生成中断）":""),model,usage,drawing
  }));
  try {
    localStorage.setItem(prefix+id,JSON.stringify({id,updated:Date.now(),messages:saved}));
    return true;
  } catch {return false;}
}
export function deleteThread(id:string){
  try {localStorage.removeItem(prefix+id);return true;} catch {return false;}
}
export function summarizeUsage(rounds:Usage[]) {
  const sum=(key:"input"|"output"|"cached")=>rounds.length && rounds.every(r=>Number.isSafeInteger(r[key]) && r[key]!>=0)
    ? rounds.reduce((n,r)=>n+r[key]!,0) : null;
  const input=sum("input"), output=sum("output"), cached=sum("cached");
  const last=rounds.at(-1);
  return {input,output,context:last?.input ?? null,capacity:last?.capacity ?? null,
    hit:input && cached!==null && cached<=input ? 100*cached/input : null};
}
