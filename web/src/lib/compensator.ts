import { calculate, waveReady } from "./wave";
import type { AcPoint, CircuitElement } from "../types";

export type CompType = "type1" | "type2" | "type3";

export interface CompDesignState {
  compType: CompType;
  fUgf: number;
  fZ1: number;
  fP1: number;
  fZ2: number;
  fP2: number;
  r1Ohm: number;
}

export interface RcNetworkBom {
  compType: CompType;
  r1Ohm: number;
  r2Ohm: number | null;
  r3Ohm: number | null;
  c1F: number;
  c2F: number | null;
  c3F: number | null;
  dcUgfHz: number;
  midbandGainDb: number;
}

export interface PredictedLoopResult {
  fcHz: number | null;
  phaseMarginDeg: number | null;
  gainMarginDb: number | null;
  loopMagDb: number[];
  loopPhaseDeg: number[];
  compMagDb: number[];
  compPhaseDeg: number[];
}

export function normalizeCompType(raw?: string): CompType {
  const s = (raw ?? "type3").toLowerCase().trim();
  if (s === "type1" || s === "1" || s === "i") return "type1";
  if (s === "type2" || s === "2" || s === "ii") return "type2";
  return "type3";
}

export function extractCompStateFromElement(
  el: CircuitElement | null | undefined,
  params: Record<string, number>
): CompDesignState {
  const resolve = (v: any, fallback: number): number => {
    if (typeof v === "number" && Number.isFinite(v) && v > 0) return v;
    if (typeof v === "string" && v.startsWith("$")) {
      const p = params[v.slice(1)];
      if (typeof p === "number" && Number.isFinite(p) && p > 0) return p;
    }
    return fallback;
  };
  if (!el || el.kind !== "compensator") {
    return {
      compType: "type3",
      fUgf: 1200,
      fZ1: 1800,
      fP1: 70000,
      fZ2: 2500,
      fP2: 90000,
      r1Ohm: 10000,
    };
  }
  const fUgf = resolve(el.f_ugf, 1200);
  const fZ1 = resolve(el.f_z1, 1800);
  const fP1 = resolve(el.f_p1, 70000);
  const fZ2 = resolve(el.f_z2, 2500);
  const fP2 = resolve(el.f_p2, 90000);
  const r1Ohm = resolve(el.r1_ref, 10000);
  return {
    compType: normalizeCompType(el.comp_type),
    fUgf,
    fZ1,
    fP1: Math.max(fP1, fZ1 * 1.05),
    fZ2,
    fP2: Math.max(fP2, fZ2 * 1.05),
    r1Ohm,
  };
}

function spec(s: CompDesignState) {
  return { comp_type: s.compType, f_ugf_hz: s.fUgf, f_z1_hz: s.fZ1, f_p1_hz: s.fP1,
    f_z2_hz: s.fZ2, f_p2_hz: s.fP2, r1_ohm: s.r1Ohm };
}

export function synthesizeRcBom(state: CompDesignState): RcNetworkBom {
  const b = calculate<{r1_ohm:number; r2_ohm:number|null; r3_ohm:number|null; c1_f:number;
    c2_f:number|null; c3_f:number|null; dc_integrator_ugf_hz:number; midband_gain_db:number}>(
      {op:"bom", spec:spec(state)});
  return {compType:state.compType, r1Ohm:b.r1_ohm, r2Ohm:b.r2_ohm, r3Ohm:b.r3_ohm,
    c1F:b.c1_f, c2F:b.c2_f, c3F:b.c3_f, dcUgfHz:b.dc_integrator_ugf_hz, midbandGainDb:b.midband_gain_db};
}

export function recoverPlantPoints(points: AcPoint[], mode: string | undefined, old: CompDesignState | null): AcPoint[] {
  if (!points.length || !waveReady()) return [];
  return calculate({op:"plant", points, existing:mode === "loop_gain" && old ? spec(old) : null});
}

export function designKFactorClient(kind: CompType, points: AcPoint[], fc: number, pm: number, r1: number): CompDesignState {
  const d = calculate<ReturnType<typeof spec>>({op:"design", kind, points, fc, pm, r1});
  const f = Math.max(10, fc);
  return {compType:kind, fUgf:d.f_ugf_hz, fZ1:d.f_z1_hz ?? f/4, fP1:d.f_p1_hz ?? f*4,
    fZ2:d.f_z2_hz ?? f/4, fP2:d.f_p2_hz ?? f*4, r1Ohm:d.r1_ohm};
}

export function predictLoopClient(state: CompDesignState, points: AcPoint[]): PredictedLoopResult {
  if (!points.length) return {fcHz:null, phaseMarginDeg:null, gainMarginDb:null,
    loopMagDb:[], loopPhaseDeg:[], compMagDb:[], compPhaseDeg:[]};
  return calculate({op:"predict", spec:spec(state), points});
}
