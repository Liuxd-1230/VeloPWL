import type {
  AcResponse,
  CircuitIR,
  ExampleEntry,
  ImportResponse,
  PopResponse,
  SweepResponse,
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

export const apiPop = (circuit: CircuitIR, overrides?: Record<string, number>) =>
  post<PopResponse>("/api/pop", { circuit, overrides, includeOneCycle: true });

export const apiAc = (
  circuit: CircuitIR,
  overrides?: Record<string, number>,
  opts?: { mode?: "auto" | "gvd" | "gvr"; fStart?: number; fStop?: number; pointsPerDecade?: number }
) =>
  post<AcResponse>("/api/ac", {
    circuit,
    overrides,
    mode: opts?.mode ?? "auto",
    fStart: opts?.fStart,
    fStop: opts?.fStop,
    pointsPerDecade: opts?.pointsPerDecade,
  });

export const apiTransient = (
  circuit: CircuitIR,
  overrides?: Record<string, number>,
  maxPoints = 2400
) => post<TransientResponse>("/api/transient", { circuit, overrides, maxPoints });

export const apiSweep = (
  circuit: CircuitIR,
  param: string,
  values: number[],
  analysis: "pop" | "ac" = "pop"
) => post<SweepResponse>("/api/sweep", { circuit, param, values, analysis });

export const apiImport = (payload: AnyObj) =>
  post<ImportResponse>("/api/import", payload);
