export type NumExpr = number | string;

export interface CircuitMeta {
  name?: string;
  description?: string;
  tags?: string[];
}

export interface CircuitElement {
  id: string;
  kind:
    | "resistor"
    | "capacitor"
    | "inductor"
    | "vsource"
    | "isource"
    | "diode"
    | "pwl_switch"
    | "vcvs"
    | "vccs"
    | "comparator"
    | "sawtooth"
    | "gain"
    | "limiter"
    | "integrator"
    | "summer"
    | string;
  [key: string]: any;
}

export interface CircuitIR {
  schemaVersion: string;
  meta?: CircuitMeta;
  parameters: Record<string, number>;
  nodes: string[];
  ground: string;
  signals?: string[];
  elements: CircuitElement[];
  analyses: Record<string, any>[];
}

export interface ExampleEntry {
  id: string;
  name: string | null;
  circuit: CircuitIR;
}

export interface Diagnostic {
  severity: "error" | "warning" | "info" | string;
  code: string;
  message: string;
  hint?: string | null;
  elements?: string[];
  nodes?: string[];
}

export interface SimMetrics {
  mode: string;
  vout_avg: number;
  vout_ripple_pp: number;
  il_peak: number;
  il_valley: number;
}

export interface WaveformData {
  t: number[];
  vout: number[];
  il: number[];
  iin: number[];
  nPoints?: number;
  sourcePoints?: number;
}

export interface PopResponse {
  converged: boolean;
  iterations: number;
  residualNorm: number;
  elapsedMs: number;
  metrics: SimMetrics;
  steadyStateVec?: number[];
  stateLabels?: string[];
  diagnostics: Diagnostic[];
  waveform?: WaveformData;
}

export interface SolveStats {
  steps: number;
  be_steps: number;
  tr_steps: number;
  events: number;
  lcp_calls: number;
  total_mode_pivots: number;
  max_mode_pivots: number;
  rejected_steps: number;
  diode_toggles: number;
}

export interface TransientResponse {
  converged: boolean;
  metrics: SimMetrics;
  stats: SolveStats;
  diagnostics: Diagnostic[];
  waveform: WaveformData;
}

export interface AcPoint {
  freqHz: number;
  magDb: number;
  phaseDeg: number;
  re: number;
  im: number;
}

export interface AcResponse {
  mode: "gvd" | "gvr" | string;
  converged: boolean;
  points: AcPoint[];
  dcGainDb: number;
  resonantPeakHz: number | null;
  maxMagDb: number;
  fcHz: number | null;
  phaseMarginDeg: number | null;
  gainMarginDb: number | null;
  diagnostics: Diagnostic[];
}

export interface SweepPoint {
  value: number;
  converged: boolean;
  mode?: string;
  voutAvg?: number;
  voutRipplePp?: number;
  ilPeak?: number;
  ilValley?: number;
  dcGainDb?: number;
  fcHz?: number | null;
  phaseMarginDeg?: number | null;
  error?: string;
  diagnostics?: Diagnostic[];
}

export interface SweepResponse {
  elapsedMs: number;
  param: string;
  analysis: "pop" | "ac" | string;
  results: SweepPoint[];
}

export interface ImportResponse {
  ok: boolean;
  elements: CircuitElement[];
  circuit?: CircuitIR | null;
  metadata?: Record<string, any>;
  diagnostics: Diagnostic[];
}

export interface ValidateResponse {
  valid: boolean;
  diagnostics: Diagnostic[];
}

export type ProbeChannel = "vout" | "il" | "iin";
