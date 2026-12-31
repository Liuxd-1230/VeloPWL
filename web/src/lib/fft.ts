import { calculate } from "./wave";
export interface FftResult {
  freqHz: number[];
  magDb: number[];
  magLinear: number[];
  dcValue: number;
  fundamentalHz: number | null;
  fundamentalAmp: number;
  fundamentalDb: number | null;
  thdPct: number | null;
  subharmonicHz: number | null;
  subharmonicRelDb: number | null;
  fsHz: number;
  nBins: number;
}

export function computeFftSpectrum(t: number[], y: number[], n = 2048): FftResult | null {
  try { return calculate<FftResult | null>({ op: "fft", t, y, n }); }
  catch { return null; }
}
