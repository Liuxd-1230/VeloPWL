export interface Target {
  param: string;
  lower: number;
  upper: number;
  v_min: number;
  v_max: number;
  ripple_mv?: number;
}
export interface Measurement {
  param: string;
  value: number;
  vout: number;
  ripple_mv: number;
  passed: boolean;
  period_s: number;
  residual: number;
  samples: number;
}
export const emptyFields = {lower:"",upper:"",v_min:"",v_max:"",ripple_mv:""};
export function parseTarget(param:string, f:typeof emptyFields):Target | null {
  const number = (s:string) => s.trim() ? Number(s) : NaN;
  const lower=number(f.lower), upper=number(f.upper), v_min=number(f.v_min), v_max=number(f.v_max);
  const ripple_mv=f.ripple_mv.trim() ? number(f.ripple_mv) : undefined;
  if (!param || ![lower,upper,v_min,v_max,ripple_mv ?? 1].every(Number.isFinite)
      || lower>=upper || v_min>v_max || (ripple_mv ?? 1)<=0) return null;
  return {param,lower,upper,v_min,v_max,ripple_mv};
}

export function accepted(t:Target, m:Measurement | null | undefined, params:Record<string,number>) {
  return !!m && m.passed===true && t.param===m.param && params[t.param]===m.value
    && m.value>=t.lower && m.value<=t.upper && m.vout>=t.v_min && m.vout<=t.v_max
    && Number.isFinite(m.ripple_mv) && m.ripple_mv>=0 && m.ripple_mv<=(t.ripple_mv ?? Infinity)
    && Number.isFinite(m.period_s) && m.period_s>0 && Number.isFinite(m.residual) && m.samples>=2;
}

export interface Checkpoint { digest:string; target:Target; history:Measurement[]; prompt:string }
export async function fingerprint(circuit:unknown) {
  const bytes = new TextEncoder().encode(JSON.stringify(circuit));
  return Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256",bytes)), b=>b.toString(16).padStart(2,"0")).join("");
}
const key="velopwl.tuning.v1";
export function readCheckpoint():Checkpoint|null {
  try {
    const cp=JSON.parse(sessionStorage.getItem(key) ?? "null");
    if (!cp || typeof cp.prompt!=="string" || !Array.isArray(cp.history) || !cp.history.length) return null;
    const t=cp.target;
    if (typeof t.param!=="string" || ![t.lower,t.upper,t.v_min,t.v_max,t.ripple_mv ?? 1].every(Number.isFinite)
      || !cp.history.every((m:Measurement)=>m.param===t.param && [m.value,m.vout,m.ripple_mv,m.period_s,m.residual,m.samples].every(Number.isFinite))) return null;
    return cp;
  } catch {return null;}
}
export function saveCheckpoint(cp:Checkpoint|null) {
  try {
    if (cp) sessionStorage.setItem(key,JSON.stringify(cp));
    else sessionStorage.removeItem(key);
  } catch { /* In-memory resume still works with storage disabled. */ }
}
