export type AnyObj = Record<string, any>;
async function post(path: string, body: AnyObj): Promise<any> {
  const r = await fetch(path, { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) });
  if (!r.ok) throw new Error(await r.text());
  return r.json();
}
export async function getExamples(): Promise<AnyObj[]> { const r = await fetch("/api/examples"); return (await r.json()).examples ?? []; }
export const apiValidate = (circuit: AnyObj) => post("/api/validate", { circuit });
export const apiPop = (circuit: AnyObj, overrides?: AnyObj) => post("/api/pop", { circuit, overrides, includeOneCycle: true });
export const apiAc = (circuit: AnyObj, overrides?: AnyObj) => post("/api/ac", { circuit, overrides, mode: "auto" });
export const apiTransient = (circuit: AnyObj, overrides?: AnyObj) => post("/api/transient", { circuit, overrides, maxPoints: 1600 });
export const apiSweep = (circuit: AnyObj, param: string, values: number[]) => post("/api/sweep", { circuit, param, values, analysis: "pop" });
export const apiImport = (payload: AnyObj) => post("/api/import", payload);
