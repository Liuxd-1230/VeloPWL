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
    | "compensator"
    | "ac_source"
    | "bode_probe"
    | string;
  [key: string]: any;
}

export interface ElementLayout {
  pinned?: boolean;
  x?: number;
  y?: number;
  rot?: number;
  flipX?: boolean;
  flipY?: boolean;
}

export interface SubcircuitGroup {
  id: string;
  name: string;
  members: string[];
  collapsed: boolean;
}

export interface SchematicRegion {
  id: string;
  name: string;
  members: string[];
}

export interface CircuitIR {
  regions?: SchematicRegion[];
  schemaVersion: string;
  meta?: CircuitMeta;
  parameters: Record<string, number>;
  nodes: string[];
  ground: string;
  signals?: string[];
  elements: CircuitElement[];
  analyses: Record<string, any>[];
  layout?: Record<string, ElementLayout>;
  wireOffsets?: Record<string, number>;
  groups?: SubcircuitGroup[];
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

export interface LossBreakdown {
  switch_cond_w: number;
  switch_sw_w?: number;
  diode_cond_w: number;
  resistor_other_w: number;
}

export interface SimMetrics {
  mode: string;
  vout_avg: number;
  vout_ripple_pp: number;
  vout_min?: number;
  vout_max?: number;
  il_peak: number;
  il_valley: number;
  il_rms?: number;
  p_in_w?: number;
  p_out_w?: number;
  p_loss_w?: number;
  efficiency_pct?: number;
  efficiency_valid?: boolean;
  window_status?: string;
  loss_breakdown?: LossBreakdown;
}

export interface WaveformData {
  t: number[];
  vout: number[];
  il: number[];
  iin: number[];
  probes?: Record<string, number[]>;
  nPoints?: number;
  sourcePoints?: number;
}

export interface PopResponse {
  converged: boolean;
  iterations: number;
  residualNorm: number;
  period?: number | null;
  switchingFreqHz?: number | null;
  triggered?: boolean;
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
  detectedPeriod?: number | null;
  detectedFreqHz?: number | null;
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

export type AcMode = "auto" | "gvd" | "gvr" | "loop_gain" | "gvg" | "zout";

export interface AcResponse {
  mode: AcMode | string;
  sourceLabel?: string;
  outputNode?: string;
  converged: boolean;
  points: AcPoint[];
  dcGainDb: number;
  resonantPeakHz: number | null;
  maxMagDb: number;
  fcHz: number | null;
  phaseMarginDeg?: number | null;
  gainMarginDb?: number | null;
  fswHz?: number | null;
  nyquistHz?: number | null;
  aliasedBeyondNyquist?: boolean;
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
export type ProbeSubMode = "auto" | "voltage" | "current";

export interface TraceSpec {
  id: string;
  label: string;
  kind: "probe" | "math";
  expr: string; // e.g. "v(vout)", "i(L1)", "s(dctrl)", or "v(sw)*i(S1)"
  pane: number; // 0, 1, 2...
  enabled: boolean;
}

export interface TransientConfig {
  tStart: number;
  tEnd: number;
  hMax: number;
  lteRelTol?: number;
  maxPoints: number;
  windowCycles: number; // 0 = full transient, >0 = last N switching cycles (alias-free)
}

export interface ViewSettings {
  cleanSchematic: boolean; // true = open transparent schematic symbols (no dark boxes)
  showMinimap: boolean;
  showLegend: boolean;
  showProbeBadges: boolean;
  showAcMarkers: boolean;
  showMetricsSidebar: boolean;
  showPalette: boolean;
  popCycles: number; // number of steady-state switching cycles to display in POP scope (default 5)
}

export interface FloquetMode {
  re: number;
  im: number;
  mag: number;
  angle_deg: number;
  natural_freq_hz: number | null;
  damping_ratio: number | null;
}

export interface StabilityReport {
  pop_converged: boolean;
  pop_residual: number;
  switching_freq_hz: number | null;
  max_floquet_mag: number;
  floquet_stable: boolean;
  floquet_modes: FloquetMode[];
  dominant_damping_ratio: number | null;
  dominant_osc_freq_hz: number | null;
  damping_classification: string;
  subharmonic_risk: boolean;
  subharmonic_reason: string | null;
  cycle_events: {
    total_events: number;
    clock_edges: number;
    diode_events: number;
    diode_toggles: number;
    comparator_events: number;
    multi_toggle_detected: boolean;
    notes: string[];
  };
  ac_summary: {
    mode: string;
    dc_gain_db: number;
    max_mag_db: number;
    peaking_db: number;
    crossings_count: number;
    worst_fc_hz: number | null;
    worst_phase_margin_deg: number | null;
    gain_margin_db: number | null;
    min_phase_deg: number;
    rhpz_suspected: boolean;
    secondary_crossing_risk: boolean;
  } | null;
  overall_health: "HEALTHY" | "MARGINAL" | "UNSTABLE_OR_RISK" | string;
  recommendations: string[];
}

export interface AgentChatResponse {
  reply: string;
  toolTrace: Array<Record<string, any>>;
  stability: StabilityReport | null;
  proposedCircuit: CircuitIR | null;
}

export interface ParamTolerance {
  param: string;
  tolerancePct: number;
  distribution: "gaussian" | "uniform";
}

export interface MonteCarloSpecs {
  voutMin?: number;
  voutMax?: number;
  maxRipplePp?: number;
  minEfficiencyPct?: number;
  minPhaseMarginDeg?: number;
  requireStable?: boolean;
}

export interface StatSummary {
  count: number;
  mean: number;
  std: number;
  min: number;
  p05: number;
  p50: number;
  p95: number;
  max: number;
}

export interface MonteCarloSample {
  index: number;
  params: Record<string, number>;
  converged: boolean;
  passed: boolean;
  mode: string;
  voutAvg: number;
  voutRipplePp: number;
  efficiencyPct: number;
  floquetStable: boolean | null;
  subharmonicRisk: boolean | null;
  worstPhaseMarginDeg: number | null;
  failReasons: string[];
}

export interface MonteCarloResponse {
  totalSamples: number;
  convergedCount: number;
  passCount: number;
  yieldPct: number;
  elapsedMs: number;
  voutStats: StatSummary | null;
  rippleStats: StatSummary | null;
  efficiencyStats: StatSummary | null;
  phaseMarginStats: StatSummary | null;
  worstVoutSample: MonteCarloSample | null;
  worstRippleSample: MonteCarloSample | null;
  samples: MonteCarloSample[];
}
