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

async function post<T>(path: string, body: AnyObj, signal?: AbortSignal): Promise<T> {
  const timeout = AbortSignal.timeout(120_000);
  const r = await fetch(path, {
    signal: signal ? AbortSignal.any([signal, timeout]) : timeout,
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  }).catch((error) => {
    if (signal?.aborted) throw new Error("已取消等待，后台计算可能仍在运行");
    if (timeout.aborted) throw new Error("等待超过 120 秒，请缩小计算范围后重试");
    throw error;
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
    lteRelTol: cfg?.lteRelTol,
    maxPoints: cfg?.maxPoints ?? 4000,
    windowCycles: cfg?.windowCycles ?? 0,
    extraProbes,
  });

export const apiSweep = (
  circuit: CircuitIR,
  param: string,
  values: number[],
  analysis: "pop" | "ac" = "pop", signal?: AbortSignal
) => post<SweepResponse>("/api/sweep", { circuit, param, values, analysis }, signal);

export const apiImport = (payload: AnyObj) =>
  post<ImportResponse>("/api/import", payload);

export const apiStability = (circuit: CircuitIR, overrides?: Record<string, number>) =>
  post<{ valid: boolean; stability: StabilityReport | null; diagnostics: AnyObj[] }>(
    "/api/stability",
    { circuit, overrides }
  );

export const apiCanvasSync = (circuit: CircuitIR) =>
  post<{ ok: boolean }>("/api/canvas/sync", { circuit });

export const apiCanvasTool = (name: string, args: AnyObj = {}, signal?: AbortSignal) =>
  post<AnyObj>("/api/canvas/tool", { name, arguments: args }, signal);

export const apiMonteCarlo = (
  circuit: CircuitIR,
  tolerances: ParamTolerance[],
  samples = 40,
  seed = 20260101,
  includeStability = false,
  specs?: MonteCarloSpecs, signal?: AbortSignal
) =>
  post<MonteCarloResponse>("/api/montecarlo", {
    circuit,
    tolerances,
    samples,
    seed,
    includeStability,
    specs: specs ?? {},
  }, signal);

export interface DetectedLlmProvider {
  env_var: string;
  provider: string;
  base_url: string;
  model: string;
  key_preview: string;
}

export type ThinkingLevel = "off" | "low" | "medium" | "high";

export interface PublicSavedLlmConfig {
  base_url: string;
  model: string;
  api_key_display: string;
  is_env_ref: boolean;
  has_saved_key: boolean;
  key_preview: string | null;
  thinking_level: ThinkingLevel;
  models: string[];
}

export interface LlmEnvStatus {
  harness?: string;
  harness_version?: string;
  mcp_exe_path?: string;
  detected: DetectedLlmProvider[];
  default: DetectedLlmProvider | null;
  saved?: PublicSavedLlmConfig | null;
}

export async function apiLlmStatus(): Promise<LlmEnvStatus> {
  const r = await fetch("/api/llm/status");
  if (!r.ok) return { detected: [], default: null, saved: null };
  return r.json();
}

export interface RemoteModelInfo {
  id: string;
  owned_by?: string;
}

export const apiLlmModels = (payload: { base_url: string; api_key?: string }) =>
  post<{
    ok: boolean;
    base_url: string;
    models: RemoteModelInfo[];
    count: number;
    latency_ms: number;
    auth_source?: string;
    harness?: string;
  }>("/api/llm/models", payload);

export const apiLlmTest = (payload: {
  base_url: string;
  model?: string;
  api_key?: string;
  ping_chat?: boolean;
}) =>
  post<{
    ok: boolean;
    base_url: string;
    model: string;
    models: RemoteModelInfo[];
    models_count: number;
    latency_ms: number;
    reply_preview?: string;
    auth_source?: string;
    harness?: string;
    message: string;
  }>("/api/llm/test", payload);

export const apiLlmSaveConfig = (payload: {
  base_url: string;
  model: string;
  api_key?: string;
  thinking_level?: ThinkingLevel;
  models?: string[];
  clear_saved_key?: boolean;
}) =>
  post<{
    ok: boolean;
    harness?: string;
    config: PublicSavedLlmConfig;
    config_path: string;
  }>("/api/llm/config", payload);

import type { Measurement, Target } from "./lib/agentTask";
export type PiStreamEvent =
  | { type:"usage"; turn:number; stats:import("./lib/agentHistory").Usage }
  | { type:"verifying" }
  | { type:"measurement"; report:Measurement; attempt:number }
  | {type:"geometry_check"; placement?:import("./lib/placement").PlacementCommand | null; ticket:string; proposal:import("./lib/agentDraft").DraftProposal | null; detailed:boolean}
  | import("./lib/ws").WsUiGuide
  | {
      type: "agent_start";
      harness: string;
      harness_version: string;
      model: string;
      thinking_level: string;
      auth_source?: string;
      max_turns: number;
    }
  | { type: "retrying" }
  | { type: "turn_start"; turn: number }
  | { type: "thinking_delta"; delta: string }
  | { type: "text_delta"; delta: string }
  | {
      type: "tool_execution_start";
      tool_call_id: string;
      tool_name: string;
      arguments: AnyObj;
    }
  | {
      type: "tool_execution_end";
      tool_call_id: string;
      tool_name: string;
      ok: boolean;
      execution_ok?: boolean;
      converged?: boolean | null;
      valid?: boolean | null;
      summary: string;
      elapsed_ms: number;
      logs?: string[];
      tool_calls?: string[];
    }
  | { type: "turn_end"; turn: number; stop_reason: string }
  | { type: "agent_end"; verification?:Measurement|null; harness?: string; turns: number; actions: string[];
      request_id?: string; proposal?: import("./lib/agentDraft").DraftProposal | null }
  | { type: "error"; message: string };

/** Stream typed Pi Agent Harness SSE events from `POST /api/agent/pi/stream`. */
export async function apiPiStream(
  payload: {
    base_url: string;
    model: string;
    api_key?: string;
    thinking_level: ThinkingLevel;
    ptc_mode?: boolean;
    geometry_checks?: boolean;
    target?:Target;
    resume_value?:number;
    request_id: string;
    circuit: CircuitIR;
    history: Array<{ role: "user" | "assistant"; content: string }>;
    prompt: string;
    context_summary?: string;
  },
  onEvent: (ev: PiStreamEvent) => void,
  signal?: AbortSignal
): Promise<void> {
  const res = await fetch("/api/agent/pi/stream", {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      Accept: "text/event-stream",
    },
    body: JSON.stringify(payload),
    signal,
  });
  if (!res.ok) {
    const txt = await res.text().catch(() => "");
    let msg = `HTTP ${res.status}`;
    try {
      const j = JSON.parse(txt);
      if (j?.error) msg = j.error;
    } catch {
      if (txt) msg = txt;
    }
    throw new Error(msg);
  }
  if (!res.body) throw new Error("浏览器不支持响应流读取");

  const reader = res.body.getReader();
  const decoder = new TextDecoder();
  let buf = "";

  let ended = false;
  const flushLine = (rawLine: string) => {
    const line = rawLine.trim();
    if (!line || line.startsWith(":")) return;
    const data = line.startsWith("data:") ? line.slice(5).trim() : line;
    if (!data || data === "[DONE]") return;
    if (ended || signal?.aborted) return;
    const event = JSON.parse(data) as PiStreamEvent;
    if (event.type === "agent_end" && event.proposal && event.request_id !== payload.request_id) {
      throw new Error("草稿与本次请求不匹配，已忽略。");
    }
    ended = event.type === "error" || event.type === "agent_end";
    onEvent(event);
  };

  while (true) {
    const { done, value } = await reader.read();
    if (done) break;
    buf += decoder.decode(value, { stream: true });
    let nl = buf.indexOf("\n");
    while (nl !== -1) {
      const line = buf.slice(0, nl);
      buf = buf.slice(nl + 1);
      flushLine(line);
      nl = buf.indexOf("\n");
    }
  }
  buf += decoder.decode();
  if (buf.trim()) flushLine(buf);
  signal?.throwIfAborted();
  if (!ended) throw new Error("连接提前中断，未收到完整结果。原图未更改。");
}

export const apiDesignSynthesize = (spec: AnyObj, signal?: AbortSignal) =>
  post<AnyObj>("/api/design/synthesize", spec, signal);

export const apiDesignReport = (
  circuit: CircuitIR,
  overrides?: Record<string, number>,
  schematicSvg?: string | null,
  signal?: AbortSignal
) =>
  post<{
    title: string;
    elapsedMs: number;
    markdown: string;
    html: string;
    bom: Array<{ id: string; kind: string; value: string; notes: string }>;
    rcBom: AnyObj | null;
    checks: Array<{ id: string; label: string; target: string; actual: string; passed: boolean }>;
    allPassed: boolean;
  }>("/api/design/report", {
    circuit,
    overrides,
    schematicSvg: schematicSvg || undefined,
  }, signal);

export const apiExportNetlist = (
  circuit: CircuitIR,
  format: "spice" | "ltspice" | "sxsch" | "sxcmp" | "wxsch",
  overrides?: Record<string, number>
) =>
  post<{ format: string; filename: string; content: string; warnings: string[] }>(
    "/api/export/netlist",
    { circuit, format, overrides }
  );

export interface RemoteUpdateInfo {
  currentVersion: string;
  latestVersion: string | null;
  updateAvailable: boolean;
  repo: string;
  releaseUrl: string;
  releaseNotes: string | null;
  publishedAt: string | null;
  assetName: string | null;
  assetSize: number | null;
  downloadUrl: string | null;
  sha256: string | null;
  canSelfUpdate: boolean;
  installDir: string;
  message: string | null;
}

export const apiCheckUpdate = async (): Promise<RemoteUpdateInfo> => {
  const res = await fetch("/api/update/check");
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  return (await res.json()) as RemoteUpdateInfo;
};

export const apiApplyUpdate = () =>
  post<{
    status: string;
    fromVersion: string;
    toVersion: string | null;
    extractedFiles: number;
    sha256: string;
    sha256Verified: boolean;
    message: string;
  }>("/api/update/apply", {});

// ── Community Plugin System v1 API ──────────────────────────────────────────

export interface PluginTemplateContrib {
  id: string;
  name: string;
  description: string;
  file: string;
}

export interface PluginMacroContrib {
  id: string;
  name: string;
  description: string;
  file: string;
}

export interface PluginCommandInput {
  key: string;
  label: string;
  type: string;
  default?: unknown;
}

export interface PluginCommandContrib {
  id: string;
  title: string;
  description: string;
  inputs: PluginCommandInput[];
  script: string;
}

export interface PluginPanelContrib {
  id: string;
  title: string;
  description: string;
  entry: string;
}

export interface InstalledPluginInfo {
  id: string;
  name: string;
  version: string;
  author: string;
  description: string;
  category: string;
  homepage?: string | null;
  permissions: string[];
  contributes: {
    templates: PluginTemplateContrib[];
    macros: PluginMacroContrib[];
    commands: PluginCommandContrib[];
    panels: PluginPanelContrib[];
  };
  enabled: boolean;
  builtin: boolean;
  rootDir: string;
}

export interface PluginsListResponse {
  sdkVersion: string;
  pluginsDir: string;
  builtinDir: string | null;
  plugins: InstalledPluginInfo[];
}

export const apiListPlugins = async (): Promise<PluginsListResponse> => {
  const r = await fetch("/api/plugins");
  if (!r.ok) throw new Error(`HTTP ${r.status}`);
  return r.json();
};

export const apiTogglePlugin = (id: string, enabled: boolean) =>
  post<{ ok: boolean; id: string; enabled: boolean }>("/api/plugins/toggle", { id, enabled });

export const apiInstallPlugin = (payload: {
  mode: "zip_base64" | "url" | "scaffold";
  zipBase64?: string;
  url?: string;
  id?: string;
  name?: string;
  author?: string;
  description?: string;
}) => post<{ ok: boolean; plugin: InstalledPluginInfo }>("/api/plugins/install", payload);

export const apiDeletePlugin = async (id: string): Promise<{ ok: boolean; id: string }> => {
  const r = await fetch(`/api/plugins/${encodeURIComponent(id)}`, { method: "DELETE" });
  const data = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error(data?.error || `HTTP ${r.status}`);
  return data;
};

export const pluginAssetUrl = (pluginId: string, relPath: string) =>
  `/api/plugins/${encodeURIComponent(pluginId)}/asset/${relPath
    .split("/")
    .map(encodeURIComponent)
    .join("/")}`;

export function submitGeometry(ticket:string, report:unknown, signal:AbortSignal) {
  return post("/api/agent/pi/check", {ticket,report}, signal);
}
