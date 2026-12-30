import type {
  AcMode,
  AcResponse,
  CircuitIR,
  ExampleEntry,
  ImportResponse,
  MonteCarloResponse,
  MonteCarloSpecs,
  ParamTolerance,
  PopResponse,
  StabilityReport,
  SweepResponse,
  TransientConfig,
  TransientResponse,
  ValidateResponse,
} from "./types";

export type AnyObj = Record<string, any>;

async function post<T>(path: string, body: AnyObj): Promise<T> {
  const r = await fetch(path, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });
  if (!r.ok) {
    let msg = await r.text();
    try {
      const parsed = JSON.parse(msg);
      if (parsed?.error) msg = parsed.error;
    } catch {
      // keep raw text
    }
    throw new Error(msg || `HTTP ${r.status}`);
  }
  return r.json();
}

export async function getHealth(): Promise<{ status: string; version: string }> {
  const r = await fetch("/api/health");
  if (!r.ok) throw new Error(`Health check failed: ${r.status}`);
  return r.json();
}

export async function getExamples(): Promise<ExampleEntry[]> {
  const r = await fetch("/api/examples");
  if (!r.ok) throw new Error(`Failed to load examples: ${r.status}`);
  return (await r.json()).examples ?? [];
}

export const apiValidate = (circuit: CircuitIR) =>
  post<ValidateResponse>("/api/validate", { circuit });

export const apiPop = (
  circuit: CircuitIR,
  overrides?: Record<string, number>,
  extraProbes?: string[]
) =>
  post<PopResponse>("/api/pop", {
    circuit,
    overrides,
    includeOneCycle: true,
    extraProbes,
  });

export const apiAc = (
  circuit: CircuitIR,
  overrides?: Record<string, number>,
  opts?: {
    mode?: AcMode;
    sourceId?: string;
    outputNode?: string;
    fStart?: number;
    fStop?: number;
    pointsPerDecade?: number;
  }
) =>
  post<AcResponse>("/api/ac", {
    circuit,
    overrides,
    mode: opts?.mode ?? "auto",
    sourceId: opts?.sourceId || undefined,
    outputNode: opts?.outputNode || undefined,
    fStart: opts?.fStart,
    fStop: opts?.fStop,
    pointsPerDecade: opts?.pointsPerDecade,
  });

export const apiTransient = (
  circuit: CircuitIR,
  overrides?: Record<string, number>,
  cfg?: Partial<TransientConfig>,
  extraProbes?: string[]
) =>
  post<TransientResponse>("/api/transient", {
    circuit,
    overrides,
    tStart: cfg?.tStart,
    tEnd: cfg?.tEnd,
    hMax: cfg?.hMax,
    maxPoints: cfg?.maxPoints ?? 4000,
    windowCycles: cfg?.windowCycles ?? 0,
    extraProbes,
  });

export const apiSweep = (
  circuit: CircuitIR,
  param: string,
  values: number[],
  analysis: "pop" | "ac" = "pop"
) => post<SweepResponse>("/api/sweep", { circuit, param, values, analysis });

export const apiImport = (payload: AnyObj) =>
  post<ImportResponse>("/api/import", payload);

export const apiStability = (circuit: CircuitIR, overrides?: Record<string, number>) =>
  post<{ valid: boolean; stability: StabilityReport | null; diagnostics: AnyObj[] }>(
    "/api/stability",
    { circuit, overrides }
  );

export const apiCanvasSync = (circuit: CircuitIR) =>
  post<{ ok: boolean }>("/api/canvas/sync", { circuit });

export const apiCanvasTool = (name: string, args: AnyObj = {}) =>
  post<AnyObj>("/api/canvas/tool", { name, arguments: args });

export const apiMonteCarlo = (
  circuit: CircuitIR,
  tolerances: ParamTolerance[],
  samples = 40,
  seed = 20260101,
  includeStability = false,
  specs?: MonteCarloSpecs
) =>
  post<MonteCarloResponse>("/api/montecarlo", {
    circuit,
    tolerances,
    samples,
    seed,
    includeStability,
    specs: specs ?? {},
  });
