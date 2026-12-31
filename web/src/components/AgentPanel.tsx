import { accepted, emptyFields, fingerprint, parseTarget, readCheckpoint, saveCheckpoint, type Checkpoint, type Measurement, type Target } from "../lib/agentTask";
import { listThreads, saveThread, openThread, deleteThread, selectThread, summarizeUsage, type Thread, type Usage } from "../lib/agentHistory";
import { SlidersHorizontal, History, Plus, Trash2, ChartNoAxesColumn } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import {
  ScanEye, Brain,
  Check,
  CheckCircle2,
  Copy,
  KeyRound,
  Loader2,
  Plug,
  RefreshCw,
  Save,
  Send,
  Settings,
  Sparkles,
  Square,
  Wifi,
  X,
  XCircle,
  Zap,
} from "lucide-react";
import {
  apiLlmModels,
  apiLlmSaveConfig,
  apiLlmStatus,
  apiLlmTest,
  apiPiStream, submitGeometry,
  type DetectedLlmProvider,
  type ThinkingLevel,
} from "../api";
import { solvePlacement } from "../lib/placement";
import { inspectDraft, reviewDraft, snapshot, type AgentBaseline, type DraftProposal } from "../lib/agentDraft";
import type { WsUiGuide } from "../lib/ws";
import type { StabilityReport } from "../types";
import { DraftPreview } from "./DraftPreview";
import { RichMarkdown } from "./RichMarkdown";

export interface AgentUiContext {
  viewLayout: "schematic" | "split" | "scope";
  dockTab: "scope" | "bode" | "stability";
  scopeSource: "pop" | "transient";
  selectedId: string | null;
  acOpts: {
    mode: string;
    sourceId: string;
    outputNode: string;
    fStart: number;
    fStop: number;
  };
  transientCfg: {
    tStart: number;
    tEnd: number;
    hMax: number;
    windowCycles: number;
  };
  popSummary?: string;
  acSummary?: string;
  transientSummary?: string;
  diagnosticsSummary?: string;
}

interface AgentPanelProps {
  baseline: AgentBaseline | null;
  onApply: (base: AgentBaseline, review: ReturnType<typeof reviewDraft>) => boolean;
  onGuide: (event: WsUiGuide) => void;
  stability: StabilityReport | null;
  uiContext?: AgentUiContext;
  pendingPrompt?: string | null;
  onPendingPromptConsumed?: () => void;
  onClose: () => void;
}

interface ToolRunCard {
  id: string;
  name: string;
  status: "running" | "done" | "error";
  summary?: string;
  elapsedMs?: number;
  code?: string;
  logs?: string[];
  innerCalls?: string[];
}

interface ChatMessage {
  id: string;
  role: "user" | "assistant";
  text: string;
  thinking?: string;
  tools?: ToolRunCard[];
  streaming?: boolean;
  drawing?:string;
  usage?:Usage[];
  retryPrompt?: string;
  tuning?: {base:AgentBaseline; history:Measurement[]; target:Target; confirmed?:boolean; resolved?:"applied"|"discarded"};
  model?: string;
  thinkingLevel?: ThinkingLevel;
}

interface LlmConfig {
  baseUrl: string;
  model: string;
  apiKey: string;
  thinkingLevel: ThinkingLevel;
  models: string[];
  hasSavedKey: boolean;
  savedKeyPreview: string | null;
}

const LLM_STORAGE_KEY = "velopwl.agent.llm.v2";

const THINKING_OPTIONS: Array<{ value: ThinkingLevel; label: string }> = [
  { value: "off", label: "关闭" },
  { value: "low", label: "低" },
  { value: "medium", label: "中" },
  { value: "high", label: "高" },
];

const DEFAULT_MODEL_SUGGESTIONS = [
  "gpt-4o-mini",
  "gpt-4o",
  "o3-mini",
  "deepseek-chat",
  "deepseek-reasoner",
  "gemini-2.5-flash",
  "gemini-2.5-pro",
];

function loadLocalLlmConfig(): LlmConfig {
  try {
    const raw =
      localStorage.getItem(LLM_STORAGE_KEY) || localStorage.getItem("velopwl.agent.llm");
    if (raw) {
      const p = JSON.parse(raw);
      return {
        baseUrl: typeof p.baseUrl === "string" ? p.baseUrl : "https://api.openai.com/v1",
        model: typeof p.model === "string" ? p.model : "gpt-4o-mini",
        apiKey: typeof p.apiKey === "string" ? p.apiKey : "",
        thinkingLevel:
          p.thinkingLevel === "off" ||
          p.thinkingLevel === "low" ||
          p.thinkingLevel === "medium" ||
          p.thinkingLevel === "high"
            ? p.thinkingLevel
            : "medium",
        models: Array.isArray(p.models)
          ? p.models.filter((x: unknown): x is string => typeof x === "string" && x.trim() !== "")
          : [],
        hasSavedKey: Boolean(p.hasSavedKey),
        savedKeyPreview: typeof p.savedKeyPreview === "string" ? p.savedKeyPreview : null,
      };
    }
  } catch {
    // ignore storage errors
  }
  return {
    baseUrl: "https://api.openai.com/v1",
    model: "gpt-4o-mini",
    apiKey: "",
    thinkingLevel: "medium",
    models: [],
    hasSavedKey: false,
    savedKeyPreview: null,
  };
}

function persistLocalLlmConfig(cfg: LlmConfig) {
  try {
    // Only store non-secret / $ENV_VAR config in localStorage; literal keys live safely on backend disk
    const isEnv = /^\$\{?[A-Za-z0-9_]+\}?$/.test(cfg.apiKey.trim());
    localStorage.setItem(
      LLM_STORAGE_KEY,
      JSON.stringify({
        baseUrl: cfg.baseUrl,
        model: cfg.model,
        apiKey: isEnv ? cfg.apiKey.trim() : "",
        thinkingLevel: cfg.thinkingLevel,
        models: cfg.models,
        hasSavedKey: cfg.hasSavedKey,
        savedKeyPreview: cfg.savedKeyPreview,
      })
    );
  } catch {
    // ignore
  }
}

function providerBrandColor(model: string, baseUrl: string): string {
  const s = `${model} ${baseUrl}`.toLowerCase();
  if (s.includes("deepseek")) return "#6366f1"; // Indigo
  if (s.includes("gemini") || s.includes("google")) return "#0ea5e9"; // Sky
  if (s.includes("claude") || s.includes("anthropic")) return "#f59e0b"; // Amber
  if (s.includes("gpt") || s.includes("o1") || s.includes("o3") || s.includes("openai"))
    return "#10b981"; // Emerald
  if (s.includes("qwen") || s.includes("dashscope")) return "#8b5cf6"; // Violet
  if (s.includes("localhost") || s.includes("127.0.0.1") || s.includes("ollama"))
    return "#64748b"; // Slate
  return "#3b82f6";
}

function nextThinkingLevel(cur: ThinkingLevel): ThinkingLevel {
  const order: ThinkingLevel[] = ["off", "low", "medium", "high"];
  return order[(order.indexOf(cur) + 1) % order.length];
}

function thinkingBarsCount(level: ThinkingLevel): number {
  return level === "high" ? 3 : level === "medium" ? 2 : level === "low" ? 1 : 0;
}

const THINKING_LABEL_MAP: Record<ThinkingLevel, string> = {
  off: "思考关闭",
  low: "低思考",
  medium: "中思考",
  high: "高思考",
};

function buildMcpSnippet(mcpExePath: string): string {
  const escaped = mcpExePath.replace(/\\/g, "\\\\");
  return `{
  "mcpServers": {
    "velopwl": {
      "command": "${escaped}",
      "args": [],
      "env": {
        "VELOPWL_SERVER_URL": "http://127.0.0.1:3001"
      }
    }
  }
}`;
}

export function AgentPanel({
  baseline,
  onApply,
  onGuide,
  stability,
  uiContext,
  pendingPrompt,
  onPendingPromptConsumed,
  onClose,
}: AgentPanelProps) {
  const [pending, setPending] = useState<{
    target?:Target; base: AgentBaseline; proposal: DraftProposal; review: ReturnType<typeof reviewDraft>; messageId: string; instruction: string;
  } | null>(null);
  const [editing,setEditing]=useState(false);
  useEffect(()=>{setEditing(false);setFields(emptyFields);setSelected("");},[baseline]);
  const [fields,setFields]=useState(emptyFields);
  const [selected,setSelected]=useState("");
  const [checkpoint,setCheckpoint]=useState(readCheckpoint);
  const [identity,setIdentity]=useState<{base:AgentBaseline;digest:string}>();
  useEffect(()=>{
    if (!baseline || !checkpoint || identity?.base===baseline) return;
    let active=true;
    void fingerprint(snapshot(baseline)).then(digest=>{ if(active) setIdentity({base:baseline,digest}); }).catch(()=>{});
    return ()=>{active=false;};
  },[baseline,checkpoint]);
  const remember=(cp:Checkpoint|null)=>{saveCheckpoint(cp);setCheckpoint(cp);};
  const compatible=!!checkpoint && identity?.base===baseline && identity?.digest===checkpoint.digest;
  const params=baseline ? snapshot(baseline).parameters : {};
  const keys=Object.keys(params);
  const param=keys.includes(selected) ? selected : keys.includes("D") ? "D" : keys[0] ?? "";
  const goal=parseTarget(param,fields);
  const [preview, setPreview] = useState(false);
  const stale = pending && pending.base !== baseline;
  const resolveDraft = (apply: boolean) => {
    if (!pending) return;
    if (apply && !onApply(pending.base, pending.review)) return;
    const note = apply ? pending.review.newDocument ? "已打开新图纸，可撤销。" : "已应用到当前图纸，可撤销。" : "已丢弃草稿，原图未更改。";
    setMessages(prev => prev.map(m => m.id === pending.messageId ? {...m, tuning:m.tuning ? {...m.tuning,resolved:apply ? "applied" : "discarded"} : undefined, text:m.text+"\n\n"+note} : m));
    setPreview(false);
    setPending(null);
  };
  const [tab, setTab] = useState<"chat" | "config">("chat");
  const [cfg, setCfg] = useState<LlmConfig>(loadLocalLlmConfig);
  const [envProviders, setEnvProviders] = useState<DetectedLlmProvider[]>([]);
  const [harnessTag, setHarnessTag] = useState<string>("pi-harness/1.0");
  const [mcpExePath, setMcpExePath] = useState<string>("%LOCALAPPDATA%\\VeloPWL\\velopwl-mcp.exe");
  const [refreshingEnv, setRefreshingEnv] = useState(false);
  const [copiedMcp, setCopiedMcp] = useState(false);

  const [fetchingModels, setFetchingModels] = useState(false);
  const [testingConn, setTestingConn] = useState(false);
  const [savingCfg, setSavingCfg] = useState(false);
  const [configFeedback, setConfigFeedback] = useState<{
    kind: "ok" | "err" | "info";
    text: string;
  } | null>(null);

  const [initial]=useState(openThread);
  const [threadId,setThreadId]=useState(initial.id);
  const [messages, setMessages] = useState<ChatMessage[]>(initial.messages);
  const [threads,setThreads]=useState<Thread[]|null>(null);
  const [storeError,setStoreError]=useState(false);
  const [confirmDelete,setConfirmDelete]=useState("");
  const lastSaved=useRef<ChatMessage[]>(initial.messages);
  useEffect(()=>{
    selectThread(threadId);
    if (messages===lastSaved.current) return;
    const persist=()=>{
      if (saveThread(threadId,messages)) {lastSaved.current=messages;setStoreError(false);}
      else setStoreError(true);
    };
    if(!messages.at(-1)?.streaming){persist();return;}
    const timer=setTimeout(persist,350);
    window.addEventListener("pagehide",persist);
    return ()=>{clearTimeout(timer);window.removeEventListener("pagehide",persist);};
  },[messages,threadId]);
  const switchThread=(thread?:Thread)=>{
    if (running || pending) return;
    const next=thread?.messages ?? [];
    lastSaved.current=next;
    setThreadId(thread?.id ?? crypto.randomUUID());
    setMessages(next);setThreads(null);setTab("chat");setInput("");setEditing(false);
    setConfirmDelete("");setStoreError(false);
  };
  const [input, setInput] = useState("");
  const [ptcMode, setPtcMode] = useState<boolean>(() => {
    try {
      return localStorage.getItem("velopwl.agent.ptc") !== "0";
    } catch {
      return true;
    }
  });
  const togglePtcMode = () => {
    setPtcMode((v) => {
      const next = !v;
      try {
        localStorage.setItem("velopwl.agent.ptc", next ? "1" : "0");
      } catch {
        // ignore
      }
      return next;
    });
  };
  const [running, setRunning] = useState(false);
  const [liveStatus, setLiveStatus] = useState<string | null>(null);
  const abortRef = useRef<AbortController | null>(null);
  useEffect(() => () => abortRef.current?.abort(), []);
  const latestBase = useRef(baseline);
  latestBase.current = baseline;
  const inputRef = useRef<HTMLInputElement>(null);
  const msgsEndRef = useRef<HTMLDivElement | null>(null);

  const mcpSnippet = useMemo(() => buildMcpSnippet(mcpExePath), [mcpExePath]);

  const refreshEnvStatus = async (applyDefaultsIfEmpty: boolean) => {
    setRefreshingEnv(true);
    try {
      const st = await apiLlmStatus();
      setEnvProviders(st.detected ?? []);
      if (st.harness_version) setHarnessTag(st.harness_version);
      if (st.mcp_exe_path) setMcpExePath(st.mcp_exe_path);

      if (applyDefaultsIfEmpty) {
        if (st.saved && st.saved.base_url) {
          const next: LlmConfig = {
            baseUrl: st.saved.base_url,
            model: st.saved.model || "gpt-4o-mini",
            apiKey: st.saved.api_key_display || "",
            thinkingLevel: st.saved.thinking_level || "medium",
            models: st.saved.models ?? [],
            hasSavedKey: st.saved.has_saved_key,
            savedKeyPreview: st.saved.key_preview,
          };
          setCfg(next);
          persistLocalLlmConfig(next);
        } else if (st.default && !localStorage.getItem(LLM_STORAGE_KEY)) {
          const next: LlmConfig = {
            baseUrl: st.default.base_url,
            model: st.default.model,
            apiKey: `$${st.default.env_var}`,
            thinkingLevel: "medium",
            models: [st.default.model],
            hasSavedKey: true,
            savedKeyPreview: `$${st.default.env_var}`,
          };
          setCfg(next);
          persistLocalLlmConfig(next);
        }
      } else {
        setConfigFeedback({
          kind: (st.detected?.length ?? 0) > 0 ? "ok" : "info",
          text:
            (st.detected?.length ?? 0) > 0
              ? `已扫描进程与系统注册表，识别到 ${st.detected.length} 个环境变量 API Key。`
              : "未在当前进程或 Windows 用户/系统环境变量中找到 *_API_KEY 变量。",
        });
      }
    } finally {
      setRefreshingEnv(false);
    }
  };

  // Sync saved backend config + OS environment API keys + confirm Pi Harness version
  useEffect(() => {
    void refreshEnvStatus(true);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    msgsEndRef.current?.scrollIntoView({ behavior: "smooth", block: "end" });
  }, [messages, liveStatus, tab, threads]);

  const isLocalOllama = /localhost|127\.0\.0\.1/.test(cfg.baseUrl);
  const isEnvRef = /^\$\{?[A-Za-z0-9_]+\}?$/.test(cfg.apiKey.trim());
  const hasAutoEnv = envProviders.length > 0;
  const isConfigured = Boolean(
    cfg.baseUrl.trim() &&
      cfg.model.trim() &&
      (cfg.apiKey.trim() || cfg.hasSavedKey || isLocalOllama || hasAutoEnv)
  );

  // Deduplicated model dropdown options: fetched remote models first, then current model, then presets if empty
  const selectableModels = useMemo(() => {
    const set = new Set<string>();
    if (cfg.model.trim()) set.add(cfg.model.trim());
    for (const m of cfg.models) {
      if (m.trim()) set.add(m.trim());
    }
    if (set.size <= 1) {
      for (const m of DEFAULT_MODEL_SUGGESTIONS) set.add(m);
    }
    return Array.from(set);
  }, [cfg.model, cfg.models]);

  const patchCfg = (partial: Partial<LlmConfig>) => {
    setCfg((prev) => {
      const next = { ...prev, ...partial };
      persistLocalLlmConfig(next);
      return next;
    });
  };

  // Persist model / thinking level changes made directly in the chat bar to backend as well
  const handleQuickChatSetting = (partial: Partial<Pick<LlmConfig, "model" | "thinkingLevel">>) => {
    const next = { ...cfg, ...partial };
    setCfg(next);
    persistLocalLlmConfig(next);
    void apiLlmSaveConfig({
      base_url: next.baseUrl.trim(),
      model: next.model.trim(),
      api_key: next.apiKey.trim(),
      thinking_level: next.thinkingLevel,
      models: next.models,
    }).catch(() => {
      // keep local state even if backend save skipped
    });
  };

  const handleFetchModels = async () => {
    if (!cfg.baseUrl.trim()) {
      setConfigFeedback({ kind: "err", text: "请先输入 Base URL" });
      return;
    }
    setFetchingModels(true);
    setConfigFeedback({ kind: "info", text: "正在从远端接口拉取可用模型列表…" });
    try {
      const res = await apiLlmModels({
        base_url: cfg.baseUrl.trim(),
        api_key: cfg.apiKey.trim() || undefined,
      });
      const ids = res.models.map((m) => m.id);
      const nextModel =
        ids.length > 0 && (!cfg.model.trim() || !ids.includes(cfg.model.trim()))
          ? ids[0]
          : cfg.model;
      patchCfg({ models: ids, model: nextModel });
      setConfigFeedback({
        kind: "ok",
        text: `已获取 ${res.count} 个模型（${res.latency_ms.toFixed(0)} ms）`,
      });
    } catch (e) {
      setConfigFeedback({
        kind: "err",
        text: e instanceof Error ? e.message : String(e),
      });
    } finally {
      setFetchingModels(false);
    }
  };

  const handleTestConnectivity = async () => {
    if (!cfg.baseUrl.trim()) {
      setConfigFeedback({ kind: "err", text: "请先输入 Base URL" });
      return;
    }
    setTestingConn(true);
    setConfigFeedback({ kind: "info", text: "正在验证接口连通性与模型推理响应…" });
    try {
      const res = await apiLlmTest({
        base_url: cfg.baseUrl.trim(),
        model: cfg.model.trim() || undefined,
        api_key: cfg.apiKey.trim() || undefined,
        ping_chat: true,
      });
      const ids = res.models?.map((m) => m.id) ?? [];
      if (ids.length > 0) {
        patchCfg({ models: ids, model: res.model || cfg.model });
      }
      setConfigFeedback({
        kind: "ok",
        text: `${res.message}${res.models_count > 0 ? ` · 共 ${res.models_count} 个模型` : ""}`,
      });
    } catch (e) {
      setConfigFeedback({
        kind: "err",
        text: e instanceof Error ? e.message : String(e),
      });
    } finally {
      setTestingConn(false);
    }
  };

  const handleSaveConfig = async () => {
    if (!cfg.baseUrl.trim()) {
      setConfigFeedback({ kind: "err", text: "Base URL 不能为空" });
      return;
    }
    setSavingCfg(true);
    try {
      const res = await apiLlmSaveConfig({
        base_url: cfg.baseUrl.trim(),
        model: cfg.model.trim() || "gpt-4o-mini",
        api_key: cfg.apiKey.trim(),
        thinking_level: cfg.thinkingLevel,
        models: cfg.models,
      });
      const next: LlmConfig = {
        baseUrl: res.config.base_url,
        model: res.config.model,
        apiKey: res.config.api_key_display,
        thinkingLevel: res.config.thinking_level,
        models: res.config.models,
        hasSavedKey: res.config.has_saved_key,
        savedKeyPreview: res.config.key_preview,
      };
      setCfg(next);
      persistLocalLlmConfig(next);
      setConfigFeedback({
        kind: "ok",
        text: `配置已保存至后端与本地（${next.model} · 思考:${THINKING_OPTIONS.find((o) => o.value === next.thinkingLevel)?.label}）`,
      });
    } catch (e) {
      setConfigFeedback({
        kind: "err",
        text: e instanceof Error ? e.message : String(e),
      });
    } finally {
      setSavingCfg(false);
    }
  };

  // Auto-dispatch context-aware guide prompts triggered from anywhere in the workbench
  useEffect(() => {
    if (!pendingPrompt || running || pending || !baseline) return;
    setTab("chat");
    setThreads(null);
    if (isConfigured) {
      void handleSend(pendingPrompt);
    } else {
      setInput(pendingPrompt);
    }
    onPendingPromptConsumed?.();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [pendingPrompt, running, isConfigured, pending, baseline]);

  const handleStop = () => {
    abortRef.current?.abort();
    abortRef.current = null;
  };

  const handleSend = async (raw?: string, retry = false, resume?:Checkpoint) => {
    const target=resume?.target ?? (retry ? pending?.target : raw===undefined && editing ? goal ?? undefined : undefined);
    if (editing && raw===undefined && !target) return;
    const text = (resume?.prompt ?? raw ?? input).trim() || (target ? "按所设范围调整参数" : "");
    if (!text || running || !isConfigured || !baseline || abortRef.current) return;
    if (pending && !retry) return;
    if (retry && (!pending || (!stale && !pending.review.blocked))) return;
    if (retry) { setPreview(false); setPending(null); }
    const circuit = snapshot(baseline);
    if (!raw && !resume) setInput("");
    setEditing(false);
    let history=resume?.history ?? [];

    const userMsg: ChatMessage = { drawing:circuit.meta?.name, id: `u-${Date.now()}`, role: "user", text: retry ? "根据检查结果重新生成" : text };
    const assistantId = crypto.randomUUID();
    const assistantInit: ChatMessage = {
      id: assistantId,
      role: "assistant",
      text: "",
      thinking: "",
      tools: [],
      usage:[],
      tuning:target ? {base:baseline,history,target} : undefined,
      streaming: true,
      model: cfg.model,
      thinkingLevel: cfg.thinkingLevel,
    };

    const historySnapshot = messages
      .slice(-8)
      .filter((m) => m.text.trim().length > 0 || (m.tools && m.tools.length > 0))
      .map((m) => {
        const toolLog =
          m.tools && m.tools.length > 0
            ? `[工具调用记录: ${m.tools
                .map((t) => `${t.name}(${t.status}${t.summary ? `: ${t.summary}` : ""})`)
                .join("; ")}]\n`
            : "";
        return { role: m.role, content: `${m.drawing ? "[当时图纸 "+m.drawing+"] " : ""}${toolLog}${m.text}`.trim() };
      });

    setMessages((prev) => [...prev, userMsg, assistantInit]);
    setRunning(true);
    setLiveStatus("正在连接…");

    const uiLines = uiContext
      ? ` Live UI state: layout=${uiContext.viewLayout}, bottomTab=${uiContext.dockTab}, scopeSource=${uiContext.scopeSource}, selectedElement=${uiContext.selectedId ?? "none"}, bodeConfig={mode:${uiContext.acOpts.mode}, acSource:${uiContext.acOpts.sourceId}, bodeProbe:v(${uiContext.acOpts.outputNode}), f:${uiContext.acOpts.fStart}-${uiContext.acOpts.fStop}Hz}, transientCfg={tEnd:${uiContext.transientCfg.tEnd}, hMax:${uiContext.transientCfg.hMax}, windowCycles:${uiContext.transientCfg.windowCycles}}. POP=${uiContext.popSummary ?? "none"}; AC=${uiContext.acSummary ?? "none"}; Transient=${uiContext.transientSummary ?? "none"}; Diagnostics=${uiContext.diagnosticsSummary ?? "none"}.`
      : "";
    const contextSummary = circuit
      ? `Current schematic "${circuit.meta?.name ?? "untitled"}": ${circuit.elements.length} elements, nodes=[${circuit.nodes.join(", ")}], params=${JSON.stringify(circuit.parameters)}. Latest stability=${stability ? `${stability.overall_health}, |λ|max=${stability.max_floquet_mag.toFixed(4)}, ζ=${stability.dominant_damping_ratio?.toFixed(3) ?? "n/a"}, subharmonic=${stability.subharmonic_risk}, multi_toggle=${stability.cycle_events.multi_toggle_detected}` : "not run yet"}.${uiLines}`
      : `No schematic loaded yet.${uiLines}`;

    const ac = new AbortController();
    abortRef.current = ac;

    const updateAssistant = (fn: (m: ChatMessage) => ChatMessage) => {
      setMessages((prev) => prev.map((m) => (m.id === assistantId ? fn(m) : m)));
    };

    try {
      const digest=target ? await fingerprint(circuit) : "";
      if (resume && digest!==resume.digest) throw new Error("图纸已变化，请重新设置目标");
      await apiPiStream(
        {
          base_url: cfg.baseUrl.trim(),
          model: cfg.model.trim(),
          api_key: cfg.apiKey.trim() || undefined,
          thinking_level: cfg.thinkingLevel,
          ptc_mode: target ? false : ptcMode,
          target,
          resume_value:resume?.history.at(-1)?.value,
          geometry_checks:true,
          circuit,
          request_id: assistantId,
          history: historySnapshot,
          prompt: text,
          context_summary: contextSummary,
        },
        (ev) => {
          if (ac.signal.aborted) return;
          switch (ev.type) {
            case "usage":
              updateAssistant(m=>({...m,usage:m.usage?.map((r,i)=>i===ev.turn-1 ? ev.stats : r)}));
              break;
            case "verifying":
              setLiveStatus("求解周期稳态…");
              break;
            case "measurement": {
              if (!target) break;
              const r=ev.report;
              history=[...history,r].slice(-32);
              updateAssistant(m=>({...m,tuning:{base:baseline,history,target}}));
              if (r.param===target.param && r.value>=target.lower && r.value<=target.upper)
                remember({target,history,digest,prompt:text});
              setLiveStatus(r.passed ? "核对草稿…" : "调整参数…");
              break;
            }
            case "geometry_check": {
              let report: unknown;
              try {
                if (ev.placement) {
                  const current = ev.proposal ? reviewDraft(baseline,ev.proposal).next : circuit;
                  report = solvePlacement(current, ev.placement);
                } else {
                  report = inspectDraft(baseline, ev.proposal, ev.detailed);
                }
              } catch {
                report = {error:"Cannot compute layout. Check the draft structure."};
              }
              void submitGeometry(ev.ticket, report, ac.signal).catch(() => {
                if (!ac.signal.aborted && abortRef.current === ac) setLiveStatus("画布检查未送达");
              });
              break;
            }
            case "ui_guide":
              if (latestBase.current === baseline) onGuide(ev);
              break;
            case "agent_start":
              setLiveStatus("已连接");
              break;
            case "retrying":
              setLiveStatus("正在重新连接…");
              break;
            case "turn_start":
              updateAssistant(m=>({...m,usage:[...m.usage ?? [],{input:null,output:null,cached:null,capacity:null}]}));
              setLiveStatus(ev.turn > 1 ? `处理中 · ${ev.turn}` : "生成中…");
              break;
            case "thinking_delta":
              setLiveStatus("思考中…");
              break;
            case "text_delta":
              setLiveStatus("流式输出中…");
              updateAssistant((m) => ({
                ...m,
                text: m.text + ev.delta,
              }));
              break;
            case "tool_execution_start":
              setLiveStatus(
                ev.tool_name === "run_ptc"
                  ? "PTC 代码沙箱执行中…"
                  : `正在执行 ${ev.tool_name}…`
              );
              updateAssistant((m) => ({
                ...m,
                tools: [
                  ...(m.tools ?? []),
                  {
                    id: ev.tool_call_id,
                    name: ev.tool_name,
                    status: "running",
                    code:
                      ev.tool_name === "run_ptc" && typeof ev.arguments?.code === "string"
                        ? ev.arguments.code
                        : undefined,
                  },
                ],
              }));
              break;
            case "tool_execution_end":
              updateAssistant((m) => ({
                ...m,
                tools: (m.tools ?? []).map((t) =>
                  t.status === "running" && t.id === ev.tool_call_id
                    ? {
                        ...t,
                        status: ev.ok ? "done" : "error",
                        summary: ev.summary,
                        elapsedMs: ev.elapsed_ms,
                        logs: Array.isArray(ev.logs) ? ev.logs : undefined,
                        innerCalls: Array.isArray(ev.tool_calls) ? ev.tool_calls : undefined,
                      }
                    : t
                ),
              }));
              break;
            case "error":
              updateAssistant((m) => ({
                ...m,
                text: ev.message,
                retryPrompt: target ? undefined : pending?.instruction ?? text,
                streaming: false,
              }));
              break;
            case "agent_end":
              if (target) {
                const next=ev.proposal?.circuit.parameters ?? circuit.parameters;
                const otherKeys=new Set([...Object.keys(next),...Object.keys(circuit.parameters)]);
                if (ev.request_id!==assistantId || !accepted(target,ev.verification,next)
                  || !accepted(target,history.at(-1),next)
                  || (ev.proposal && (ev.proposal.changed.length!==1 || ev.proposal.changed[0]!=="parameters"))
                  || [...otherKeys].some(k=>k!==target.param && next[k]!==circuit.parameters[k])) {
                  updateAssistant(m=>({...m,text:"测量与草稿不一致，已停止。",streaming:false}));
                  break;
                }
                remember(null);
                updateAssistant(m=>({...m,tuning:{base:baseline,history,target,confirmed:true},
                  text:ev.proposal ? "参数草稿待确认。" : "原图已满足目标。"}));
              }
              if (ev.proposal && ev.request_id === assistantId) {
                setPending({target,base:baseline, proposal:ev.proposal, review:reviewDraft(baseline,ev.proposal), messageId:assistantId, instruction:pending?.instruction ?? text});
              }
              updateAssistant((m) => ({
                ...m,
                text:
                  m.text ||
                  (ev.proposal ? "草稿待检查，尚未应用。" : "没有新的图纸改动。"),
                streaming: false,
              }));
              break;
          }
        },
        ac.signal
      );
    } catch (e: unknown) {
      const aborted = e instanceof DOMException && e.name === "AbortError";
      updateAssistant((m) => ({
        ...m,
        text: aborted ? "已停止" : String(e instanceof Error ? e.message : e),
        retryPrompt: target ? undefined : pending?.instruction ?? text,
        streaming: false,
      }));
    } finally {
      abortRef.current = null;
      setRunning(false);
      setLiveStatus(null);
      updateAssistant((m) => ({ ...m, streaming: false, tools:m.tools?.map(t =>
        t.status === "running" ? {...t, status:"error", summary:"已中断"} : t) }));
    }
  };

  const retryDraft = () => {
    if (!pending) return;
    if (stale) {
      void handleSend(pending.instruction, true);
      return;
    }
    const reasons = [
      ...pending.review.newIssues,
      ...pending.proposal.diagnostics.map(d => d.message),
      ...pending.review.conflicts.map(c => c.name + "：" + c.reason),
    ].slice(0, 8);
    void handleSend("原任务：" + pending.instruction + "\n上次草稿已丢弃。请从原图重新完成完整任务，修正以下问题：\n" +
      reasons.join("\n"), true);
  };

  const handleCopyMcp = () => {
    void navigator.clipboard?.writeText(mcpSnippet);
    setCopiedMcp(true);
    setTimeout(() => setCopiedMcp(false), 1800);
  };

  return (
    <aside className="inspector" aria-label="Agent 实时协同">
      <div className="inspector-head">
        <div className="seg seg-sm">
          <button
            type="button"
            className={tab === "chat" ? "active" : ""}
            onClick={() => {setThreads(null);setTab("chat");}}
          >
            <Sparkles size={12} /> 对话
          </button>
          <button
            type="button"
            className={tab === "config" ? "active" : ""}
            onClick={() => {setThreads(null);setTab("config");}}
          >
            <Settings size={12} /> 模型 & MCP
          </button>
        </div>

        <button className="icon-btn" aria-label="历史对话" title="历史对话" aria-pressed={!!threads}
          disabled={running || !!pending} onClick={()=>{setConfirmDelete("");setThreads(threads ? null : listThreads());}}><History size={15}/></button>
        <button className="icon-btn" aria-label="新对话" title="新对话" disabled={running || !!pending}
          onClick={()=>switchThread()}><Plus size={16}/></button>
        <button
          type="button"
          className="icon-btn"
          onClick={onClose}
          title="返回属性面板"
          aria-label="返回属性面板"
        >
          <X size={14} />
        </button>
      </div>

      {storeError && <div role="alert">本地记录未保存，请检查浏览器存储空间。</div>}
      {threads ? <section className="inspector-body thread-list" aria-label="历史对话">
        {!threads.length && <p className="muted">暂无历史对话</p>}
        {threads.map(t=><div key={t.id} className="thread-row">
          <button className="thread-open" aria-current={t.id===threadId} onClick={()=>switchThread(t)}>
            <strong>{t.messages[0].text}</strong>
            <small>{new Date(t.updated).toLocaleString()} · {t.messages.length} 条</small>
          </button>
          {confirmDelete===t.id ? <>
            <button className="btn" onClick={()=>{if(!deleteThread(t.id)){setStoreError(true);return;}
              if(t.id===threadId) switchThread(); else setThreads(listThreads());}}>删除</button>
            <button className="btn" onClick={()=>setConfirmDelete("")}>取消</button>
          </> : <button className="icon-btn" aria-label="删除对话" onClick={()=>setConfirmDelete(t.id)}><Trash2 size={14}/></button>}
        </div>)}
      </section> : tab === "chat" ? (
        <div className="agent-chat">
          {!isConfigured ? (
            <div className="agent-setup-card">
              <div className="row" style={{ justifyContent: "flex-start", gap: 8 }}>
                <span className="agent-orb" />
                <strong>连接模型即可协同绘图与仿真</strong>
              </div>
              <div className="btn-group" style={{ marginTop: 12, flexWrap: "wrap" }}>
                <button
                  type="button"
                  className="btn btn-xs primary"
                  onClick={() => {setThreads(null);setTab("config");}}
                >
                  <Settings size={11} /> 配置接口
                </button>
                <button
                  type="button"
                  className="btn btn-xs"
                  onClick={() => {
                    handleCopyMcp();
                    setTab("config");
                  }}
                >
                  <Plug size={11} /> 复制 MCP
                </button>
              </div>
            </div>
          ) : (
            <>
              <div className="agent-msgs">
                {messages.length === 0 && (
                  <div className="agent-empty-stage">
                    <div className="agent-prompts">
                      {[
                        "优化布局，保留连线和固定位置",
                        "按功能分区，保留原有连线",
                        "诊断电路与波形",
                        "配置波特图与补偿器",
                        "搭一个 18V→1V 20A 500kHz ACOT Buck",
                      ].map((q) => (
                        <button
                          key={q}
                          type="button"
                          className="agent-prompt-btn"
                          onClick={() => void handleSend(q)}
                        >
                          {q}
                        </button>
                      ))}
                    </div>
                  </div>
                )}

                {messages.map((m) => (
                  <div key={m.id} className={`agent-msg ${m.role}`}>
                    {m.drawing && <small className="muted">{m.drawing}</small>}
                    {m.tools && m.tools.length > 0 && (
                      <details className="agent-steps">
                        <summary>{m.tools.at(-1)?.status === "running" ? "执行中" :
                          m.tools.at(-1)?.status === "error" ? "检查未通过" : "操作记录"} · {m.tools.length}</summary>
                        <div className="agent-tool-list">
                        {m.tools.map((t,i) => (
                          <div key={i} className={`agent-tool-pill ${t.status}`}>
                            {t.status === "running" ? (
                              <Loader2 size={11} className="spin" />
                            ) : t.status === "done" ? (
                              <CheckCircle2 size={11} />
                            ) : (
                              <XCircle size={11} />
                            )}
                            <span className="numeric">
                              {t.name === "run_ptc"
                                ? "⚡ PTC"
                                : t.name === "get_workbench_guide"
                                  ? "🧭 查阅向导"
                                  : t.name === "guide_ui_action"
                                    ? "🧭 界面指引"
                                    : t.name}
                            </span>
                            {t.summary && <span className="muted">· {t.summary}</span>}
                            {t.elapsedMs !== undefined && (
                              <span className="muted numeric">{t.elapsedMs.toFixed(0)}ms</span>
                            )}
                            {(t.code || (t.logs && t.logs.length > 0)) && (
                              <details className="ptc-detail" style={{ width: "100%" }}>
                                <summary className="muted">
                                  查看脚本{t.logs?.length ? ` & 日志 (${t.logs.length})` : ""}
                                </summary>
                                {t.code && <pre className="ptc-pre">{t.code}</pre>}
                                {t.logs && t.logs.length > 0 && (
                                  <pre className="ptc-pre ptc-logs">{t.logs.join("\n")}</pre>
                                )}
                              </details>
                            )}
                          </div>
                        ))}
                      </div></details>
                    )}

                    {m.tuning && <Measurements task={m.tuning} stale={m.tuning.base!==baseline}/>}
                    <div className="agent-msg-text">
                      {m.role === "assistant" ? (
                        <RichMarkdown content={m.text} />
                      ) : (
                        m.text
                      )}
                      {m.streaming && <span className="stream-caret" aria-hidden="true" />}
                      {m.retryPrompt && messages.at(-1) === m && !running && !pending && !input &&
                        <button className="btn btn-xs" onClick={() => { setInput(m.retryPrompt!); inputRef.current?.focus(); }}>
                          <RefreshCw size={12}/> 恢复指令
                        </button>}
                    </div>
                  </div>
                ))}

                {liveStatus && (
                  <div className="agent-live-bar muted">
                    <Loader2 size={11} className="spin" />
                    <span>{liveStatus}</span>
                  </div>
                )}
                <div ref={msgsEndRef} />
              </div>

              {pending && <section className="agent-review" aria-label="检查草稿">
                <div className="review-head">
                  <strong>{stale ? "原图已变化" : pending.review.blocked ? "需要修正" : pending.review.newDocument ? "新图纸 · 待打开" : "待应用"}</strong>
                  {!stale && <button className="btn" onClick={() => setPreview(true)}><ScanEye size={14}/>对照</button>}
                </div>
                {preview && !stale && <DraftPreview review={pending.review} close={() => setPreview(false)}
                  apply={() => resolveDraft(true)} />}
                {stale ? <p role="alert">请基于最新图纸重试</p> : <>
                  {pending.review.blocked && <p className="region-warning" role="alert">{pending.review.reason ?? "拓扑异常"}</p>}
                  {!pending.review.blocked && <p>{pending.review.changes.join("、")}</p>}
                  {pending.review.added.length > 0 && <p>新增 {pending.review.added.length} 个元件</p>}
                  {pending.review.removed.length > 0 && <p className="region-warning">移除 {pending.review.removed.length} 个元件</p>}
                  {!pending.review.blocked && pending.review.paramChanges.slice(0,2).map(line =>
                    <p className="numeric" key={line}>{line}</p>)}
                  {!pending.review.blocked && !pending.review.layoutOnly && <p className="muted">应用后需重新仿真</p>}
                </>}
                <details><summary>检查详情</summary>
                  <p>{pending.proposal.valid ? "拓扑通过" : "拓扑异常"} · 几何预检{pending.review.lint.pass ? "通过" : "有警告"}</p>
                  {pending.review.diagnostics.map((d,i) => <p key={i} className="region-warning">{d}</p>)}
                  {pending.review.conflicts.map(c => <p className="region-warning" key={c.id}>{c.name} · {c.reason}</p>)}
                  {pending.review.added.length > 0 && <p>新增 {pending.review.added.join("、")}</p>}
                  {pending.review.removed.length > 0 && <p>移除 {pending.review.removed.join("、")}</p>}
                  {pending.review.paramChanges.map(line => <p className="numeric" key={line}>{line}</p>)}
                  {pending.review.lint.issues.filter(issue => issue.code !== "aspect").map((issue,i) =>
                    <p key={i}>{issue.message}</p>)}
                  {pending.proposal.changed.map(key => <div key={key}>
                    <b>{key}</b>
                    <pre>原值 {JSON.stringify(pending.review.before[key] ?? null, null, 2)}</pre>
                    <pre>新值 {JSON.stringify(pending.review.next[key] ?? null, null, 2)}</pre>
                  </div>)}
                </details>
                <div className="agent-review-actions">
                  <button className="btn" disabled={running} aria-label="丢弃草稿" onClick={() => resolveDraft(false)}>丢弃</button>
                  {(pending.review.blocked || stale) && <button className="btn" disabled={running || !isConfigured}
                    onClick={retryDraft} title={stale ? "基于最新图纸重新生成" : "丢弃这份草稿，将检查结果交给 Agent，从原图重新开始"}>重新生成</button>}
                  <button className="btn primary" disabled={running || !!stale || pending.review.blocked}
                    aria-label="应用更改" onClick={() => resolveDraft(true)}>应用</button>
                </div>
              </section>}
              <div className="agent-composer-wrap">
                {!running && !pending && baseline && <div className="tune">
                  {checkpoint ? <><div>{checkpoint.target.v_min}–{checkpoint.target.v_max} V
                    {checkpoint.target.ripple_mv && " · ≤ "+checkpoint.target.ripple_mv+" mV"}</div><div className="tune-row">
                    <span>{compatible ? checkpoint.target.param+" = "+Number(checkpoint.history.at(-1)!.value.toPrecision(7)) : "检查点与图纸不匹配"}</span>
                    <button className="btn" disabled={!compatible || !isConfigured} onClick={()=>void handleSend(undefined,false,checkpoint)}>继续调参</button>
                    <button className="btn" onClick={()=>remember(null)}>清除</button>
                  </div></> : <>
                    <button className="btn" aria-expanded={editing} onClick={()=>setEditing(!editing)}>
                      <SlidersHorizontal size={13}/> 稳态调参 {editing ? "−" : "+"}
                    </button>
                    {editing && (!keys.length ? <span> 图纸没有可调参数</span> : <>
                      <div className="tune-row">
                        <select className="input" aria-label="可调参数" value={param} onChange={e=>{setSelected(e.target.value);setFields({...fields,lower:"",upper:""});}}>
                          {keys.map(k=><option key={k}>{k}</option>)}
                        </select>
                        <span>当前 {Number(params[param]?.toPrecision(7))}</span>
                      </div>
                      <div className="tune-grid">{(Object.keys(emptyFields) as (keyof typeof emptyFields)[]).map((key,i)=>
                        <label key={key}>{["参数下限","参数上限","Vout 下限 · V","Vout 上限 · V","纹波峰峰值 ≤ mV"][i]}
                          <input className="input" type="number" step="any" placeholder={i===4?"可选":"必填"} value={fields[key]}
                            onChange={e=>setFields({...fields,[key]:e.target.value})}/>
                        </label>)}</div>
                      {!goal && Object.values(fields).slice(0,4).every(Boolean) && <span role="alert">请检查上下限，纹波须大于零</span>}
                    </>)}
                  </>}
                </div>}
                <div className="agent-composer-controls">
                  {/* Provider-color-coded compact model pill (no redundant "模型" word!) */}
                  <label className="model-chip" title={`切换模型（当前：${cfg.model}）`}>
                    <span
                      className="provider-dot"
                      style={{ background: providerBrandColor(cfg.model, cfg.baseUrl) }}
                      aria-hidden="true"
                    />
                    <select
                      aria-label="选择对话模型"
                      value={cfg.model}
                      disabled={running}
                      onChange={(e) => handleQuickChatSetting({ model: e.target.value })}
                    >
                      {selectableModels.map((id) => (
                        <option key={id} value={id}>
                          {id}
                        </option>
                      ))}
                    </select>
                  </label>

                  {/* Visual 3-bar color-coded thinking intensity toggle (zero verbose text!) */}
                  <button
                    type="button"
                    className={`thinking-pill level-${cfg.thinkingLevel}`}
                    disabled={running}
                    onClick={() =>
                      handleQuickChatSetting({
                        thinkingLevel: nextThinkingLevel(cfg.thinkingLevel),
                      })
                    }
                    title={`点击切换思考强度（当前：${THINKING_LABEL_MAP[cfg.thinkingLevel]}）`}
                    aria-label={`思考等级：${THINKING_LABEL_MAP[cfg.thinkingLevel]}`}
                  >
                    <Brain size={11} />
                    <span className="thinking-bars" aria-hidden="true">
                      {[1, 2, 3].map((bar) => (
                        <i
                          key={bar}
                          className={bar <= thinkingBarsCount(cfg.thinkingLevel) ? "lit" : ""}
                        />
                      ))}
                    </span>
                  </button>

                  {/* DSH / PTC Programmatic Tool Calling mode toggle */}
                  <button
                    type="button"
                    className={`ptc-pill ${ptcMode && !editing ? "on" : ""}`}
                    disabled={running || editing}
                    onClick={togglePtcMode}
                    title={
                      ptcMode
                        ? "PTC 代码编排模式已开启：单轮 JS 沙箱一次完成完整电路搭建、仿真与闭环调参"
                        : "PTC 模式已关闭（逐工具调用模式），点击开启 PTC"
                    }
                    aria-label="切换 PTC 模式"
                  >
                    <Zap size={11} />
                    <span>PTC</span>
                  </button>
                </div>

                <form
                  className="agent-input-row"
                  onSubmit={(e) => {
                    e.preventDefault();
                    void handleSend();
                  }}
                >
                  <input
                    type="text"
                    className="input"
                    style={{ flex: 1 }}
                    ref={inputRef}
                    value={input}
                    onChange={(e) => setInput(e.target.value)}
                    placeholder={pending ? "请先处理草稿" : editing ? "补充要求（可选）" : "输入指令…"}
                    disabled={!!pending}
                  />
                  {running ? (
                    <button
                      type="button"
                      className="btn"
                      onClick={handleStop}
                      title="停止流式生成"
                      aria-label="停止生成"
                    >
                      <Square size={12} />
                    </button>
                  ) : (
                    <button
                      type="submit"
                      className="btn primary"
                      disabled={(editing ? !goal : !input.trim()) || !!pending || !baseline || !isConfigured}
                      aria-label="发送"
                    >
                      <Send size={13} />
                    </button>
                  )}
                </form>
                <UsageBar model={cfg.model} provider={cfg.baseUrl} messages={messages}/>
              </div>
            </>
          )}
        </div>
      ) : (
        <div className="inspector-body">
          <div className="row" style={{ marginBottom: 6 }}>
            <span className="section-label" style={{ marginBottom: 0 }}>
              模型接口配置
            </span>
            <span
              className="numeric"
              style={{
                fontSize: 10,
                padding: "2px 6px",
                borderRadius: 999,
                background: "color-mix(in srgb, var(--accent) 12%, var(--surface-2))",
                color: "var(--accent)",
                fontWeight: 600,
              }}
              title="后端 Agent 循环由 Pi Agent Harness 驱动，支持 SSE 流式输出与 28 项工具调用"
            >
              Harness: Pi ({harnessTag})
            </span>
          </div>

          {envProviders.length > 0 ? (
            <div className="env-detect-box">
              <div className="row" style={{ gap: 5 }}>
                <div className="row" style={{ justifyContent: "flex-start", gap: 5 }}>
                  <KeyRound size={12} className="c4" />
                  <strong style={{ fontSize: 11.5 }}>已自动识别系统环境变量</strong>
                </div>
                <button
                  type="button"
                  className="btn btn-xs"
                  onClick={() => void refreshEnvStatus(false)}
                  disabled={refreshingEnv}
                  title="实时重扫进程与 Windows 注册表中的用户/系统环境变量（无需重启）"
                >
                  <RefreshCw size={10} className={refreshingEnv ? "spin" : ""} /> 刷新
                </button>
              </div>
              <div className="btn-group" style={{ marginTop: 6, flexWrap: "wrap" }}>
                {envProviders.map((ep) => (
                  <button
                    key={ep.env_var}
                    type="button"
                    className={`btn btn-xs ${cfg.apiKey.trim() === `$${ep.env_var}` ? "primary" : ""}`}
                    onClick={() =>
                      patchCfg({
                        baseUrl: ep.base_url,
                        model: ep.model,
                        apiKey: `$${ep.env_var}`,
                      })
                    }
                    title={`使用系统环境变量 ${ep.env_var} (${ep.key_preview})，密钥永不回传前端`}
                  >
                    ${ep.env_var} ({ep.key_preview})
                  </button>
                ))}
              </div>
            </div>
          ) : (
            <div className="env-detect-box" style={{ marginBottom: 8 }}>
              <div className="row" style={{ gap: 6 }}>
                <span className="muted" style={{ fontSize: 11, lineHeight: 1.45 }}>
                  支持 <code>$DEEPSEEK_API_KEY</code> / <code>OPENAI_API_KEY</code> / 任意 <code>*_API_KEY</code>，可直接扫描 Windows 用户/系统环境变量。
                </span>
                <button
                  type="button"
                  className="btn btn-xs"
                  onClick={() => void refreshEnvStatus(false)}
                  disabled={refreshingEnv}
                >
                  <RefreshCw size={10} className={refreshingEnv ? "spin" : ""} /> 刷新
                </button>
              </div>
            </div>
          )}

          <div className="btn-group" style={{ marginBottom: 8, flexWrap: "wrap" }}>
            <button
              type="button"
              className="btn btn-xs"
              onClick={() =>
                patchCfg({
                  baseUrl: "https://api.openai.com/v1",
                  model: "gpt-4o-mini",
                  apiKey: envProviders.some((e) => e.env_var === "OPENAI_API_KEY")
                    ? "$OPENAI_API_KEY"
                    : cfg.apiKey,
                })
              }
            >
              OpenAI
            </button>
            <button
              type="button"
              className="btn btn-xs"
              onClick={() =>
                patchCfg({
                  baseUrl: "https://api.deepseek.com/v1",
                  model: "deepseek-chat",
                  apiKey: envProviders.some((e) => e.env_var === "DEEPSEEK_API_KEY")
                    ? "$DEEPSEEK_API_KEY"
                    : cfg.apiKey,
                })
              }
            >
              DeepSeek
            </button>
            <button
              type="button"
              className="btn btn-xs"
              onClick={() =>
                patchCfg({
                  baseUrl: "https://generativelanguage.googleapis.com/v1beta/openai",
                  model: "gemini-2.5-flash",
                  apiKey: envProviders.some((e) => e.env_var === "GEMINI_API_KEY")
                    ? "$GEMINI_API_KEY"
                    : cfg.apiKey,
                })
              }
            >
              Gemini
            </button>
            <button
              type="button"
              className="btn btn-xs"
              onClick={() =>
                patchCfg({
                  baseUrl: "http://127.0.0.1:11434/v1",
                  model: "qwen2.5:14b",
                  apiKey: "",
                })
              }
            >
              Ollama 本地
            </button>
          </div>

          <div className="param-list">
            <label className="field">
              <span>Base URL</span>
              <input
                className="input numeric"
                value={cfg.baseUrl}
                onChange={(e) => patchCfg({ baseUrl: e.target.value })}
                placeholder="https://api.openai.com/v1"
              />
            </label>

            <label className="field">
              <span>
                API Key
                {cfg.hasSavedKey && !cfg.apiKey.trim() && cfg.savedKeyPreview && (
                  <span className="c4 numeric" style={{ marginLeft: 6, fontSize: 10 }}>
                    (后端已保存 {cfg.savedKeyPreview})
                  </span>
                )}
              </span>
              <input
                type={isEnvRef ? "text" : "password"}
                className="input numeric"
                value={cfg.apiKey}
                onChange={(e) => patchCfg({ apiKey: e.target.value })}
                placeholder={
                  cfg.hasSavedKey && cfg.savedKeyPreview
                    ? `留空继续使用已保存密钥 (${cfg.savedKeyPreview})`
                    : "$DEEPSEEK_API_KEY 或 sk-..."
                }
              />
            </label>

            <div className="btn-group" style={{ flexWrap: "wrap", gap: 6, marginTop: 2 }}>
              <button
                type="button"
                className="btn btn-xs"
                onClick={() => void handleFetchModels()}
                disabled={fetchingModels || testingConn}
              >
                {fetchingModels ? <Loader2 size={11} className="spin" /> : <RefreshCw size={11} />}
                获取模型
              </button>
              <button
                type="button"
                className="btn btn-xs"
                onClick={() => void handleTestConnectivity()}
                disabled={testingConn || fetchingModels}
              >
                {testingConn ? <Loader2 size={11} className="spin" /> : <Wifi size={11} />}
                验证连通性
              </button>
              <button
                type="button"
                className="btn btn-xs primary"
                onClick={() => void handleSaveConfig()}
                disabled={savingCfg}
              >
                {savingCfg ? <Loader2 size={11} className="spin" /> : <Save size={11} />}
                保存配置
              </button>
            </div>

            {configFeedback && (
              <div className={`agent-feedback ${configFeedback.kind}`}>
                {configFeedback.kind === "ok" ? (
                  <CheckCircle2 size={12} />
                ) : configFeedback.kind === "err" ? (
                  <XCircle size={12} />
                ) : (
                  <Loader2 size={12} className="spin" />
                )}
                <span>{configFeedback.text}</span>
              </div>
            )}

            <label className="field">
              <span>
                默认模型{cfg.models.length > 0 ? `（已拉取 ${cfg.models.length} 个）` : ""}
              </span>
              {cfg.models.length > 0 ? (
                <select
                  className="input numeric"
                  value={cfg.model}
                  onChange={(e) => patchCfg({ model: e.target.value })}
                >
                  {selectableModels.map((id) => (
                    <option key={id} value={id}>
                      {id}
                    </option>
                  ))}
                </select>
              ) : (
                <input
                  className="input numeric"
                  value={cfg.model}
                  onChange={(e) => patchCfg({ model: e.target.value })}
                  placeholder="gpt-4o-mini / deepseek-chat / gemini-2.5-flash"
                />
              )}
            </label>

            <label className="field">
              <span>默认思考等级（Thinking / Reasoning Effort）</span>
              <select
                className="input"
                value={cfg.thinkingLevel}
                onChange={(e) => patchCfg({ thinkingLevel: e.target.value as ThinkingLevel })}
              >
                {THINKING_OPTIONS.map((opt) => (
                  <option key={opt.value} value={opt.value}>
                    {opt.label} ({opt.value})
                  </option>
                ))}
              </select>
            </label>
          </div>

          <details className="el-section mcp-collapse">
            <summary className="row" style={{ cursor: "pointer", userSelect: "none" }}>
              <span className="section-label" style={{ marginBottom: 0 }}>
                MCP 接入 (28 工具)
              </span>
              <button
                type="button"
                className="btn btn-xs"
                onClick={(e) => {
                  e.preventDefault();
                  handleCopyMcp();
                }}
              >
                {copiedMcp ? <Check size={11} /> : <Copy size={11} />}
                {copiedMcp ? "已复制" : "复制"}
              </button>
            </summary>
            <pre className="json-mini" style={{ marginTop: 8 }}>{mcpSnippet}</pre>
          </details>
        </div>
      )}
    </aside>
  );
}

function Measurements({task,stale}:{task:NonNullable<ChatMessage["tuning"]>; stale:boolean}) {
  const {history,target:t}=task;
  const last=history.at(-1);
  return <details className="tune-report">
    <summary>{task.resolved==="applied" ? "应用时测量" : task.resolved==="discarded" ? "已丢弃" : stale ? "原图已变化" : task.confirmed ? "稳态达标" : !last || last.passed ? "待核验" : "未达标"}
      {last && <span> {last.vout.toFixed(4)} V · {last.ripple_mv.toPrecision(4)} mV</span>}
    </summary>
    <div>{t.param} ∈ [{t.lower}, {t.upper}] · {t.v_min}–{t.v_max} V {t.ripple_mv && " · ≤ "+t.ripple_mv+" mV"}</div>
    {history.map((r,i)=><div key={i}>{r.param} = {r.value} · {r.vout.toPrecision(6)} V · {r.ripple_mv.toPrecision(4)} mV</div>)}
    {last && <div>POP · {(last.period_s*1e6).toPrecision(4)} µs · {last.samples} 点 · 残差 {last.residual.toExponential(2)}</div>}
  </details>;
}

const usageLabels={context:"上下文",hit:"缓存命中",input:"输入",output:"输出"};
type Metric=keyof typeof usageLabels;
const metrics=Object.keys(usageLabels) as Metric[];
function UsageBar({model,provider,messages}:{model:string;provider:string;messages:ChatMessage[]}) {
  const [show,setShow]=useState(false);
  const [visible,setVisible]=useState<Metric[]>(()=>{
    try {const list=JSON.parse(localStorage.getItem("velopwl.usage")??"[]");return metrics.filter(k=>list.includes(k));}
    catch {return [];}
  });
  const key="velopwl.window."+provider+"."+model;
  const [limit,setLimit]=useState("");
  useEffect(()=>{try{setLimit(localStorage.getItem(key)??"");}catch{setLimit("");}},[key]);
  const latest=messages.at(-1);
  const stats=summarizeUsage(latest?.usage ?? []);
  const capacity=stats.capacity ?? (latest?.model===model ? Number(limit) : null);
  const fmt=(n:number|null)=>n===null?"—":n.toLocaleString();
  const values={context:fmt(stats.context)+(capacity ? " / "+fmt(capacity) : ""),
    hit:stats.hit===null?"—":stats.hit.toFixed(1)+"%",input:fmt(stats.input),output:fmt(stats.output)};
  return <div className="usage-wrap">
    <div className="usage-row" title={"最近一次回复 · "+(latest?.model ?? model)+" · 上下文为最后一轮输入，其余为各轮合计"}>
      <button className="icon-btn" title="显示用量" aria-label="显示用量" aria-expanded={show}
        onClick={()=>setShow(!show)}><ChartNoAxesColumn size={14}/></button>
      {metrics.filter(k=>visible.includes(k)).map(k=><span key={k}>{usageLabels[k]} <b>{values[k]}</b></span>)}
    </div>
    {show && <div className="usage-menu" onKeyDown={e=>{if(e.key==="Escape")setShow(false);}}>
      {metrics.map(k=><label key={k}><input type="checkbox" checked={visible.includes(k)} onChange={e=>{
        const next=e.target.checked?[...visible,k]:visible.filter(m=>m!==k);
        setVisible(next);try{localStorage.setItem("velopwl.usage",JSON.stringify(next));}catch{}
      }}/>{usageLabels[k]}</label>)}
      <label>窗口上限<input type="number" className="input" min="1" step="1" value={limit} placeholder="自动"
        onChange={e=>{const v=e.target.value;if(v && (!Number.isSafeInteger(+v)||+v<=0)) return;
          setLimit(v);try{localStorage.setItem(key,v);}catch{}}}/></label>
      <button className="btn" onClick={()=>setShow(false)}>完成</button>
    </div>}
  </div>;
}
