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

/** Exact continuous-time compensator transfer function Hc(j*2*pi*f). */
export function evalCompensatorBode(
  state: CompDesignState,
  freqHz: number
): { magDb: number; phaseDeg: number } {
  const f = Math.max(1e-6, freqHz);
  // Integrator: f_ugf / (j * f)
  let mag = state.fUgf / f;
  let phase = -90;

  if (state.compType === "type2" || state.compType === "type3") {
    const fz1 = Math.max(1e-3, state.fZ1);
    const fp1 = Math.max(1e-3, state.fP1);
    mag *= Math.hypot(1, f / fz1) / Math.hypot(1, f / fp1);
    phase += (Math.atan(f / fz1) - Math.atan(f / fp1)) * (180 / Math.PI);
  }
  if (state.compType === "type3") {
    const fz2 = Math.max(1e-3, state.fZ2);
    const fp2 = Math.max(1e-3, state.fP2);
    mag *= Math.hypot(1, f / fz2) / Math.hypot(1, f / fp2);
    phase += (Math.atan(f / fz2) - Math.atan(f / fp2)) * (180 / Math.PI);
  }
  return {
    magDb: 20 * Math.log10(Math.max(1e-30, mag)),
    phaseDeg: phase,
  };
}

/** Exact op-amp RC component synthesis given R1. */
export function synthesizeRcBom(state: CompDesignState): RcNetworkBom {
  const r1 = Math.max(100, state.r1Ohm || 10000);
  const fUgf = Math.max(1, state.fUgf || 1000);
  const cTot = 1 / (2 * Math.PI * fUgf * r1);

  if (state.compType === "type1") {
    return {
      compType: "type1",
      r1Ohm: r1,
      r2Ohm: null,
      r3Ohm: null,
      c1F: cTot,
      c2F: null,
      c3F: null,
      dcUgfHz: fUgf,
      midbandGainDb: 0,
    };
  }

  const fz1 = Math.max(1, state.fZ1);
  const fp1 = Math.max(fz1 * 1.05, state.fP1);
  const c2 = cTot * (fz1 / fp1);
  const c1 = Math.max(1e-15, cTot - c2);
  const r2 = 1 / (2 * Math.PI * fz1 * c1);
  const midbandGainDb = 20 * Math.log10(Math.max(1e-12, r2 / r1));

  if (state.compType === "type2") {
    return {
      compType: "type2",
      r1Ohm: r1,
      r2Ohm: r2,
      r3Ohm: null,
      c1F: c1,
      c2F: c2,
      c3F: null,
      dcUgfHz: fUgf,
      midbandGainDb,
    };
  }

  const fz2 = Math.max(1, state.fZ2);
  const fp2 = Math.max(fz2 * 1.05, state.fP2);
  const ratio = Math.max(0.05, fp2 / fz2 - 1);
  const r3 = r1 / ratio;
  const c3 = 1 / (2 * Math.PI * fp2 * r3);

  return {
    compType: "type3",
    r1Ohm: r1,
    r2Ohm: r2,
    r3Ohm: r3,
    c1F: c1,
    c2F: c2,
    c3F: c3,
    dcUgfHz: fUgf,
    midbandGainDb,
  };
}

/**
 * Recover uncompensated plant Bode Gp(jw):
 * - If AC is closed-loop loop_gain T(jw) and circuit already has an existing Compensator,
 *   divide out the existing Hc_old(jw) so modifying poles/zeros predicts the true new T_new(jw).
 * - Otherwise treat the AC points directly as Gp(jw).
 */
export function recoverPlantPoints(
  acPoints: AcPoint[],
  acMode: string | undefined,
  existingComp: CompDesignState | null
): AcPoint[] {
  if (!acPoints.length) return [];
  let pts = acPoints;
  if (acMode === "loop_gain" && existingComp) {
    pts = acPoints.map((p) => {
      const oldC = evalCompensatorBode(existingComp, p.freqHz);
      return {
        ...p,
        magDb: p.magDb - oldC.magDb,
        phaseDeg: p.phaseDeg - oldC.phaseDeg,
      };
    });
  }
  // Normalize recovered plant DC phase into physical (-180, 180] branch
  let ph0 = pts[0].phaseDeg;
  let shift = 0;
  while (ph0 > 180) {
    ph0 -= 360;
    shift -= 360;
  }
  while (ph0 < -180) {
    ph0 += 360;
    shift += 360;
  }
  if (Math.abs(shift) > 1) {
    pts = pts.map((p) => ({ ...p, phaseDeg: p.phaseDeg + shift }));
  }
  return pts;
}

function interpPlant(pts: AcPoint[], freqHz: number): { magDb: number; phaseDeg: number } | null {
  if (!pts.length) return null;
  if (freqHz <= pts[0].freqHz) return { magDb: pts[0].magDb, phaseDeg: pts[0].phaseDeg };
  const last = pts[pts.length - 1];
  if (freqHz >= last.freqHz) return { magDb: last.magDb, phaseDeg: last.phaseDeg };
  const lf = Math.log(freqHz);
  for (let i = 0; i < pts.length - 1; i++) {
    if (freqHz >= pts[i].freqHz && freqHz <= pts[i + 1].freqHz) {
      const l0 = Math.log(pts[i].freqHz);
      const l1 = Math.log(pts[i + 1].freqHz);
      const t = Math.abs(l1 - l0) > 1e-12 ? (lf - l0) / (l1 - l0) : 0;
      return {
        magDb: pts[i].magDb + t * (pts[i + 1].magDb - pts[i].magDb),
        phaseDeg: pts[i].phaseDeg + t * (pts[i + 1].phaseDeg - pts[i].phaseDeg),
      };
    }
  }
  return null;
}

/** Venable K-Factor auto synthesis for Type I / II / III on client side (0 ms instant preview). */
export function designKFactorClient(
  compType: CompType,
  plantPoints: AcPoint[],
  targetFcHz: number,
  targetPmDeg: number,
  r1Ohm: number
): CompDesignState {
  const fc = Math.max(10, targetFcHz);
  const pm = Math.min(85, Math.max(20, targetPmDeg));
  const pl = interpPlant(plantPoints, fc) ?? { magDb: 0, phaseDeg: -145 };
  const rawBoost = pm - 90 - pl.phaseDeg;

  let fZ1 = fc * 0.25;
  let fP1 = fc * 4;
  let fZ2 = fc * 0.25;
  let fP2 = fc * 4;

  if (compType === "type2") {
    const boost = Math.min(82, Math.max(5, rawBoost));
    const k = Math.max(1.1, Math.tan(((45 + boost * 0.5) * Math.PI) / 180));
    fZ1 = fc / k;
    fP1 = fc * k;
  } else if (compType === "type3") {
    const boost = Math.min(155, Math.max(10, rawBoost));
    const sqrtK = Math.max(1.1, Math.tan(((45 + boost * 0.25) * Math.PI) / 180));
    fZ1 = fc / sqrtK;
    fZ2 = fZ1;
    fP1 = fc * sqrtK;
    fP2 = fP1;
  }

  const unitState: CompDesignState = {
    compType,
    fUgf: 1,
    fZ1,
    fP1,
    fZ2,
    fP2,
    r1Ohm: Math.max(100, r1Ohm),
  };
  const unitMag = evalCompensatorBode(unitState, fc).magDb;
  const fUgf = Math.min(1e8, Math.max(1, Math.pow(10, (-pl.magDb - unitMag) / 20)));

  return {
    ...unitState,
    fUgf: Number(fUgf.toPrecision(4)),
    fZ1: Number(fZ1.toPrecision(4)),
    fP1: Number(fP1.toPrecision(4)),
    fZ2: Number(fZ2.toPrecision(4)),
    fP2: Number(fP2.toPrecision(4)),
  };
}

/** Predict compensated open-loop gain T_new(jw) = Hc(jw) * Gp(jw) and margins across plantPoints. */
export function predictLoopClient(
  state: CompDesignState,
  plantPoints: AcPoint[]
): PredictedLoopResult {
  const loopMagDb: number[] = [];
  const loopPhaseDeg: number[] = [];
  const compMagDb: number[] = [];
  const compPhaseDeg: number[] = [];

  for (const p of plantPoints) {
    const c = evalCompensatorBode(state, p.freqHz);
    compMagDb.push(c.magDb);
    compPhaseDeg.push(c.phaseDeg);
    loopMagDb.push(p.magDb + c.magDb);
    loopPhaseDeg.push(p.phaseDeg + c.phaseDeg);
  }

  let fcHz: number | null = null;
  let phaseMarginDeg: number | null = null;
  for (let i = 0; i < plantPoints.length - 1; i++) {
    if (loopMagDb[i] >= 0 && loopMagDb[i + 1] < 0) {
      const t = -loopMagDb[i] / (loopMagDb[i + 1] - loopMagDb[i]);
      const f = Math.exp(
        Math.log(plantPoints[i].freqHz) +
          t * (Math.log(plantPoints[i + 1].freqHz) - Math.log(plantPoints[i].freqHz))
      );
      const ph = loopPhaseDeg[i] + t * (loopPhaseDeg[i + 1] - loopPhaseDeg[i]);
      const pm = 180 + ph;
      if (phaseMarginDeg === null || pm < phaseMarginDeg) {
        fcHz = f;
        phaseMarginDeg = pm;
      }
    }
  }

  let gainMarginDb: number | null = null;
  for (let i = 0; i < plantPoints.length - 1; i++) {
    if (loopPhaseDeg[i] >= -180 && loopPhaseDeg[i + 1] < -180) {
      const t = (-180 - loopPhaseDeg[i]) / (loopPhaseDeg[i + 1] - loopPhaseDeg[i]);
      const m = loopMagDb[i] + t * (loopMagDb[i + 1] - loopMagDb[i]);
      const gm = -m;
      if (gainMarginDb === null || gm < gainMarginDb) {
        gainMarginDb = gm;
      }
    }
  }

  return {
    fcHz,
    phaseMarginDeg,
    gainMarginDb,
    loopMagDb,
    loopPhaseDeg,
    compMagDb,
    compPhaseDeg,
  };
}
