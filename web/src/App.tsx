import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import {
  Bot,
  Braces,
  ChevronDown,
  ChevronRight,
  CloudDownload,
  Crosshair,
  Download,
  FileCode2,
  FilePlus2,
  FileText,
  Folder,
  FolderOpen,
  ImageDown,
  Keyboard,
  Moon,
  MoreHorizontal,
  MousePointer2,
  PanelLeft,
  Play,
  Puzzle,
  Redo2,
  Rows2,
  Save,
  Settings2,
  SlidersHorizontal,
  Square,
  Sun,
  SunMoon,
  Trash2,
  Undo2,
  Wand2,
  Waves,
} from "lucide-react";
import {
  apiAc,
  apiCanvasSync,
  apiCheckUpdate,
  apiExportNetlist,
  apiPop,
  apiStability,
  apiTransient,
  apiValidate,
  getExamples,
  type RemoteUpdateInfo,
} from "./api";
import { AgentPanel, type AgentUiContext } from "./components/AgentPanel";
import { ComponentPalette } from "./components/ComponentPalette";
import { DesignWizardDialog, type DesignDialogTab } from "./components/DesignWizardDialog";
import { ImportDialog } from "./components/ImportDialog";
import { InspectorPanel } from "./components/InspectorPanel";
import { JsonEditorDialog } from "./components/JsonEditorDialog";
import { ModalDialog } from "./components/ModalDialog";
import { PluginManagerDialog } from "./components/PluginManagerDialog";
import { SchematicCanvas } from "./components/SchematicCanvas";
import { ShortcutsDialog } from "./components/ShortcutsDialog";
import { SweepDialog, type AnalysisDialogMode } from "./components/SweepDialog";
import { UpdateDialog } from "./components/UpdateDialog";
import { WaveformDock } from "./components/WaveformDock";
import { exportSchematicSvg } from "./lib/exportSvg";
import { nextDirtyFlag } from "./lib/dirtyState";
import { placeTopbarMenu } from "./lib/topbarMenu";
import {
  deleteProject,
  fetchProjects,
  listLegacyLocalProjects,
  ProjectStoreError,
  saveProject,
  type SavedProject,
} from "./lib/projects";
import {
  alignElementsInCircuit,
  connectElementPins,
  createElementInCircuit,
  createTemplateSchematic,
  deleteElementFromCircuit,
  insertLoopBodeKit,
  deleteElementsFromCircuit,
  disconnectEdgeInCircuit,
  duplicateElementsInCircuit,
  flipElementsInCircuit,
  groundElementPin,
  groupElementsIntoSubcircuit,
  renameElementId,
  renameNetLabel,
  rotateElementsInCircuit,
  toggleSubcircuitCollapse,
  ungroupSubcircuit,
  updateElementPin,
  updateWireOffsetInCircuit,
  type AlignMode,
} from "./lib/circuitEdit";
import {
  buildMacroFromGroup,
  deleteSubcircuitMacro,
  listSubcircuitLibrary,
  saveSubcircuitMacro,
  type SavedSubcircuitMacro,
} from "./lib/subcircuits";
import type { CompDesignState } from "./lib/compensator";
import { extractProbeRefs } from "./lib/mathExpr";
import { SimWsClient, type WsStatus } from "./lib/ws";
import { applyTheme, effectiveTheme, readTheme, watchSystemTheme, type ThemeMode } from "./theme";
import type {
  AcMode,
  AcResponse,
  CircuitElement,
  CircuitIR,
  Diagnostic,
  ElementLayout,
  ExampleEntry,
  PopResponse,
  ProbeSubMode,
  StabilityReport,
  TraceSpec,
  TransientConfig,
  TransientResponse,
  ViewSettings,
} from "./types";

function defaultTracesFor(ir: CircuitIR): { traces: TraceSpec[]; paneCount: number } {
  const ta = ir.analyses.find((a) => a.kind === "transient");
  const rawProbes: string[] = Array.isArray(ta?.probes) ? ta.probes : ["v(vout)", "i(L1)"];
  const traces: TraceSpec[] = [];
  const seen = new Set<string>();
  const add = (expr: string, pane: number, enabled: boolean) => {
    if (seen.has(expr)) return;
    seen.add(expr);
    traces.push({ id: `probe:${expr}`, label: expr, kind: "probe", expr, pane, enabled });
  };
  rawProbes.forEach((p, idx) => {
    // Put voltage on P1, current/extra on P2 by default for clean split reading
    const pane = p.startsWith("v(") ? 0 : 1;
    add(p, pane, idx < 3);
  });
  if (traces.length === 0) {
    add("v(vout)", 0, true);
    add("i(L1)", 1, true);
  }
  const maxPane = traces.reduce((m, t) => Math.max(m, t.pane), 0);
  return { traces, paneCount: Math.max(1, maxPane + 1) };
}

function defaultTransientCfgFor(ir: CircuitIR): TransientConfig {
  const ta = ir.analyses.find((a) => a.kind === "transient");
  const hasPulse = ir.elements.some(
    (e) => e.waveform?.type === "pulse" || e.waveform?.type === "pwl"
  );
  return {
    tStart: typeof ta?.tStart === "number" ? ta.tStart : 0,
    tEnd: typeof ta?.tEnd === "number" ? ta.tEnd : 0.015,
    hMax: typeof ta?.hMax === "number" ? ta.hMax : 1e-7,
    maxPoints: 6000,
    // For periodic converters default to last 8 cycles in transient view to prevent aliasing;
    // for load-step/pulse circuits show full transient!
    windowCycles: hasPulse ? 0 : 8,
  };
}

function defaultRefSource(ir: CircuitIR): string {
  const ref = ir.elements.find(
    (e) => e.kind === "vsource" && e.id.toUpperCase().includes("REF")
  );
  if (ref) return ref.id;
  const anyV = ir.elements.find((e) => e.kind === "vsource");
  return anyV?.id ?? "VREF";
}

function collectExtraProbes(traces: TraceSpec[]): string[] {
  const set = new Set<string>();
  for (const t of traces) {
    if (t.kind === "probe") {
      set.add(t.expr);
    } else {
      for (const r of extractProbeRefs(t.expr)) set.add(r);
    }
  }
  return Array.from(set);
}

export default function App() {
  const [theme, setTheme] = useState<ThemeMode>(readTheme());
  const [resolvedTheme, setResolvedTheme] = useState<"light" | "dark">(() =>
    effectiveTheme(readTheme())
  );

  const [viewSettings, setViewSettings] = useState<ViewSettings>(() => {
    let savedCycles = 5;
    try {
      const raw = Number(localStorage.getItem("velopwl.popCycles"));
      if (Number.isFinite(raw) && raw >= 1 && raw <= 20) savedCycles = Math.round(raw);
    } catch {
      // ignore storage errors
    }
    return {
      cleanSchematic: true, // Default: clean transparent schematic symbols (no black boxes)
      showMinimap: false, // Default: hidden (no black corner box)
      showLegend: false,
      showProbeBadges: true,
      showAcMarkers: true, // Explicitly show ~AC injection & BODE probe locations on schematic
      showMetricsSidebar: true,
      showPalette: false,
      popCycles: savedCycles,
    };
  });

  const [examples, setExamples] = useState<ExampleEntry[]>([]);
  const [exId, setExId] = useState<string>("");
  const [circuit, setCircuit] = useState<CircuitIR | null>(null);
  const [undoStack, setUndoStack] = useState<CircuitIR[]>([]);
  const [redoStack, setRedoStack] = useState<CircuitIR[]>([]);

  const [overrides, setOverrides] = useState<Record<string, number>>({});
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [lastAddedId, setLastAddedId] = useState<string | null>(null);
  const [tool, setTool] = useState<"select" | "probe">("select");
  const [probeSubMode, setProbeSubMode] = useState<ProbeSubMode>("auto");

  const [viewLayout, setViewLayout] = useState<"schematic" | "split" | "scope">(() => {
    try {
      const p = new URLSearchParams(window.location.search).get("view");
      if (p === "scope") return "scope";
      if (p === "schematic") return "schematic";
    } catch {
      // ignore
    }
    return "split";
  });
  const [showShortcuts, setShowShortcuts] = useState(false);
  const [dockOpen, setDockOpen] = useState(true);
  const [dockH, setDockH] = useState(310);
  const [dockTab, setDockTab] = useState<"scope" | "bode" | "stability">("scope");
  const [scopeSource, setScopeSource] = useState<"pop" | "transient">("pop");
  const [traces, setTraces] = useState<TraceSpec[]>([]);
  const [paneCount, setPaneCount] = useState<number>(2);
  const [transientCfg, setTransientCfg] = useState<TransientConfig>({
    tStart: 0,
    tEnd: 0.015,
    hMax: 1e-7,
    maxPoints: 6000,
    windowCycles: 8,
  });

  const [pop, setPop] = useState<PopResponse | null>(null);
  const [transient, setTransient] = useState<TransientResponse | null>(null);
  const [ac, setAc] = useState<AcResponse | null>(null);
  const [stability, setStability] = useState<StabilityReport | null>(null);
  const [busyStability, setBusyStability] = useState(false);
  const [acOpts, setAcOpts] = useState<{
    mode: AcMode;
    sourceId: string;
    outputNode: string;
    fStart: number;
    fStop: number;
    pointsPerDecade: number;
  }>({ mode: "auto", sourceId: "VREF", outputNode: "vout", fStart: 10, fStop: 50000, pointsPerDecade: 60 });
  const [diagnostics, setDiagnostics] = useState<Diagnostic[]>([]);

  const [busy, setBusy] = useState(false);
  const [busyTransient, setBusyTransient] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const dirtyRef = useRef(false);
  const acOptsRef = useRef(acOpts);
  acOptsRef.current = acOpts;
  const AUTOSAVE_KEY = "velopwl.autosave.circuit";
  const docMenuBtnRef = useRef<HTMLButtonElement | null>(null);
  const moreMenuBtnRef = useRef<HTMLButtonElement | null>(null);
  const [docMenuPos, setDocMenuPos] = useState({ top: 0, left: 0 });
  const [moreMenuPos, setMoreMenuPos] = useState({ top: 0, left: 0 });
  const [lastLatencyMs, setLastLatencyMs] = useState<number | null>(null);

  const [liveWs, setLiveWs] = useState(true);
  const [wsStatus, setWsStatus] = useState<WsStatus>("connecting");
  const wsRef = useRef<SimWsClient | null>(null);

  const [showSweep, setShowSweep] = useState(false);
  const [sweepInitMode, setSweepInitMode] = useState<AnalysisDialogMode>("sweep");
  const [showDesignWizard, setShowDesignWizard] = useState(false);
  const [designInitTab, setDesignInitTab] = useState<DesignDialogTab>("wizard");
  const [showImport, setShowImport] = useState(false);
  const [showJson, setShowJson] = useState(false);
  const [showSettings, setShowSettings] = useState(false);
  const [showPlugins, setShowPlugins] = useState(false);
  const [pluginCount, setPluginCount] = useState<number>(0);
  const [showUpdate, setShowUpdate] = useState(false);
  const [updateInfo, setUpdateInfo] = useState<RemoteUpdateInfo | null>(null);
  const [showNewModal, setShowNewModal] = useState(false);
  const [showMoreMenu, setShowMoreMenu] = useState(false);
  const [showDocMenu, setShowDocMenu] = useState(false);
  const [defaultFolderOpen, setDefaultFolderOpen] = useState(false);
  const [activeProjectId, setActiveProjectId] = useState<string | null>(null);
  const [compDesignerOpen, setCompDesignerOpen] = useState(false);
  const [savedProjects, setSavedProjects] = useState<SavedProject[]>(() => listLegacyLocalProjects());
  const [savedMacros, setSavedMacros] = useState<SavedSubcircuitMacro[]>(() =>
    listSubcircuitLibrary()
  );
  const [newTpl, setNewTpl] = useState<"blank" | "buck_ol" | "boost_ol">("buck_ol");
  const [newName, setNewName] = useState("my-converter");
  const [newOverwriteConfirmed, setNewOverwriteConfirmed] = useState(false);
  const [newProjectErr, setNewProjectErr] = useState<string | null>(null);
  const [rightPane, setRightPane] = useState<"inspector" | "agent">("inspector");
  const [pendingAgentPrompt, setPendingAgentPrompt] = useState<string | null>(null);
  const [guideHint, setGuideHint] = useState<string | null>(null);
  const latestSimStateRef = useRef({ circuit, overrides, acOpts });
  latestSimStateRef.current = { circuit, overrides, acOpts };

  const isPopoutScope = useMemo(() => {
    try {
      return new URLSearchParams(window.location.search).get("view") === "scope";
    } catch {
      return false;
    }
  }, []);

  // Per-tab scope session ID isolates popout Scope windows across multiple workbench tabs (#24)
  const scopeSessionId = useMemo(() => {
    try {
      const sp = new URLSearchParams(window.location.search);
      const fromUrl = sp.get("session")?.trim();
      if (fromUrl) return fromUrl;
    } catch {
      // ignore
    }
    return `s_${Date.now().toString(36)}_${Math.random().toString(36).slice(2, 8)}`;
  }, []);

  const applyScopeSnapshot = useCallback((d: Record<string, any>) => {
    if (!d) return;
    if (d.circuit) setCircuit(d.circuit);
    if (d.pop !== undefined) setPop(d.pop);
    if (d.transient !== undefined) setTransient(d.transient);
    if (d.ac !== undefined) setAc(d.ac);
    if (d.stability !== undefined) setStability(d.stability);
    if (Array.isArray(d.traces)) setTraces(d.traces);
    if (typeof d.paneCount === "number") setPaneCount(d.paneCount);
    if (d.scopeSource === "pop" || d.scopeSource === "transient") setScopeSource(d.scopeSource);
    if (d.dockTab === "scope" || d.dockTab === "bode" || d.dockTab === "stability") {
      setDockTab(d.dockTab);
    }
    if (d.acOpts) setAcOpts(d.acOpts);
    if (d.transientCfg) setTransientCfg(d.transientCfg);
  }, []);

  // Load cross-port persistent project library from backend disk store (and migrate legacy localStorage once)
  useEffect(() => {
    let active = true;
    void fetchProjects().then((list) => {
      if (active) setSavedProjects(list);
    });
    return () => {
      active = false;
    };
  }, []);

  const askWorkbenchGuide = useCallback((prompt: string) => {
    setRightPane("agent");
    if (viewLayout === "scope") setViewLayout("split");
    setPendingAgentPrompt(prompt);
  }, [viewLayout]);

  // Quiet background check for remote GitHub Releases updates
  useEffect(() => {
    let active = true;
    apiCheckUpdate()
      .then((info) => {
        if (active) setUpdateInfo(info);
      })
      .catch(() => {
        // Offline / rate-limited: ignore silently on startup
      });
    return () => {
      active = false;
    };
  }, []);

  // Theme lifecycle
  useEffect(() => {
    applyTheme(theme);
    setResolvedTheme(effectiveTheme(theme));
    return watchSystemTheme(theme, () => {
      applyTheme(theme);
      setResolvedTheme(effectiveTheme(theme));
    });
  }, [theme]);

  // Persistent WebSocket connection: sub-ms live tuning + live MCP/Agent canvas sync!
  useEffect(() => {
    const client = new SimWsClient(
      (s) => setWsStatus(s),
      (res) => {
        setPop(res.pop);
        if (res.ac) setAc(res.ac);
        setLastLatencyMs(res.elapsedMs);
        setDiagnostics(res.pop.diagnostics ?? []);
        setErr(null);
      },
      (msg) => {
        setPop(null);
        setAc(null);
        setStability(null);
        setTransient(null);
        setErr(msg);
      },
      (syncEv) => {
        if (syncEv.circuit) {
          const cir = syncEv.circuit;
          setCircuit(cir);
          setExId("__custom__");
          const trDef = defaultTracesFor(cir);
          setTraces(trDef.traces);
          setPaneCount(trDef.paneCount);
          setTransientCfg(defaultTransientCfgFor(cir));
          const hasLoop = cir.elements.some(
            (e) => e.kind === "compensator" || e.kind === "comparator" || e.kind === "sawtooth"
          );
          const gnd = cir.ground || "gnd";
          const preferredOut = cir.nodes.includes("vout")
            ? "vout"
            : cir.nodes.find((n) => n !== gnd && !n.toLowerCase().includes("ref")) ??
              cir.nodes.find((n) => n !== gnd) ??
              "vout";
          setAcOpts((prev) => ({
            ...prev,
            mode: hasLoop ? "loop_gain" : "auto",
            sourceId: defaultRefSource(cir),
            outputNode: preferredOut,
            fStop: hasLoop ? 150000 : prev.fStop,
          }));
        }
        if (syncEv.simulation?.pop) setPop(syncEv.simulation.pop);
        if (syncEv.simulation?.ac) setAc(syncEv.simulation.ac);
        if (syncEv.simulation?.transient) setTransient(syncEv.simulation.transient);
        if (syncEv.simulation?.stability) setStability(syncEv.simulation.stability);
        setErr(null);
      },
      (guideEv) => {
        const act = guideEv.action ?? {};
        if (act.view_layout === "schematic" || act.view_layout === "split" || act.view_layout === "scope") {
          setViewLayout(act.view_layout);
          setDockOpen(act.view_layout !== "schematic");
        }
        if (act.tab === "scope" || act.tab === "bode" || act.tab === "stability") {
          setDockTab(act.tab);
          setDockOpen(true);
        }
        if (act.scope_source === "pop" || act.scope_source === "transient") {
          setScopeSource(act.scope_source);
        }
        if (typeof act.focus_element === "string" && act.focus_element.trim()) {
          setSelectedId(act.focus_element.trim());
        }
        if (act.open_comp_designer === true) {
          setDockTab("bode");
          setDockOpen(true);
          setCompDesignerOpen(true);
          setDockH((h) => Math.max(h, 430));
        }
        if (act.open_shortcuts === true) {
          setShowShortcuts(true);
        }
        if (act.ac_mode || act.ac_source || act.bode_probe || act.run_ac) {
          const cur = latestSimStateRef.current;
          const nextAc = {
            ...cur.acOpts,
            ...(act.ac_mode ? { mode: act.ac_mode } : {}),
            ...(act.ac_source ? { sourceId: act.ac_source } : {}),
            ...(act.bode_probe ? { outputNode: act.bode_probe } : {}),
          };
          setAcOpts(nextAc);
          if (act.run_ac && cur.circuit) {
            setDockTab("bode");
            setDockOpen(true);
            void apiAc(cur.circuit, cur.overrides, nextAc)
              .then((a) => setAc(a))
              .catch(() => {});
          }
        }
        const hintText = guideEv.hint || act.hint;
        if (typeof hintText === "string" && hintText.trim()) {
          setGuideHint(hintText.trim());
          window.setTimeout(() => {
            setGuideHint((cur) => (cur === hintText.trim() ? null : cur));
          }, 5000);
        }
      },
      (snapEv) => {
        if (isPopoutScope && snapEv.snapshot && (!snapEv.session || snapEv.session === scopeSessionId)) {
          applyScopeSnapshot(snapEv.snapshot);
        }
      }
    );
    wsRef.current = client;
    return () => {
      client.dispose();
      wsRef.current = null;
    };
  }, [isPopoutScope, applyScopeSnapshot]);

  // Keep server live canvas synchronized whenever user switches/edits schematics in browser
  useEffect(() => {
    if (!circuit) return;
    void apiCanvasSync(circuit).catch(() => {});
  }, [circuit]);

  const runFullRest = useCallback(
    async (
      cir: CircuitIR,
      ov: Record<string, number>,
      customAc: {
        mode: AcMode;
        sourceId: string;
        outputNode: string;
        fStart: number;
        fStop: number;
        pointsPerDecade: number;
      },
      extraProbes: string[]
    ) => {
      setBusy(true);
      setErr(null);
      const t0 = performance.now();
      try {
        const [p, a, st] = await Promise.all([
          apiPop(cir, ov, extraProbes),
          apiAc(cir, ov, customAc),
          apiStability(cir, ov).catch(() => null),
        ]);
        setPop(p);
        setAc(a);
        if (st?.stability) setStability(st.stability);
        setDiagnostics([...(p.diagnostics ?? []), ...(a.diagnostics ?? [])]);
        setLastLatencyMs(performance.now() - t0);
      } catch (e: any) {
        setPop(null);
        setAc(null);
        setStability(null);
        setTransient(null);
        setErr(String(e?.message ?? e));
      } finally {
        setBusy(false);
      }
    },
    []
  );

  // Load built-in examples ONCE on mount (SKIP in popout Scope window so it never overwrites synced main-window data!)
  useEffect(() => {
    if (isPopoutScope) {
      let active = true;
      fetch(`/api/scope/snapshot?session=${encodeURIComponent(scopeSessionId)}`, { cache: "no-store" })
        .then((r) => (r.ok ? r.json() : null))
        .then((data: { snapshot?: Record<string, any> | null } | null) => {
          if (active && data?.snapshot) applyScopeSnapshot(data.snapshot);
        })
        .catch(() => {});
      return () => {
        active = false;
      };
    }
    let active = true;
    getExamples()
      .then((list) => {
        if (!active) return;
        setExamples(list);
        try {
          const raw = localStorage.getItem(AUTOSAVE_KEY);
          if (raw) {
            const saved = JSON.parse(raw) as { circuit?: CircuitIR; overrides?: Record<string, number>; exId?: string };
            if (saved?.circuit?.elements) {
              setExId(saved.exId || "__custom__");
              setCircuit(saved.circuit);
              setOverrides(saved.overrides ?? {});
              const trDef = defaultTracesFor(saved.circuit);
              setTraces(trDef.traces);
              setPaneCount(trDef.paneCount);
              void runFullRest(saved.circuit, saved.overrides ?? {}, acOptsRef.current, collectExtraProbes(trDef.traces));
              return;
            }
          }
        } catch {
          // ignore corrupt autosave
        }
        if (list[0]) {
          const cir = list[0].circuit;
          const initTr = defaultTracesFor(cir);
          const initTc = defaultTransientCfgFor(cir);
          const initAc = {
            mode: "auto" as AcMode,
            sourceId: defaultRefSource(cir),
            outputNode: cir.nodes.includes("vout")
              ? "vout"
              : cir.nodes.find((n) => n !== cir.ground) ?? "vout",
            fStart: 10,
            fStop: 50000,
            pointsPerDecade: 60,
          };
          setExId(list[0].id);
          setCircuit(cir);
          setTraces(initTr.traces);
          setPaneCount(initTr.paneCount);
          setTransientCfg(initTc);
          setAcOpts(initAc);
          void runFullRest(cir, {}, initAc, collectExtraProbes(initTr.traces));
        }
      })
      .catch((e) => {
        if (active) setErr(String(e?.message ?? e));
      });
    return () => {
      active = false;
    };
  }, [runFullRest, isPopoutScope, applyScopeSnapshot]);

  const hydratedRef = useRef(false);
  useEffect(() => {
    if (!circuit) return;
    const next = nextDirtyFlag(hydratedRef.current, true);
    hydratedRef.current = next.hydrated;
    dirtyRef.current = next.dirty;
    try {
      localStorage.setItem(
        AUTOSAVE_KEY,
        JSON.stringify({ circuit, overrides, exId, savedAt: Date.now() })
      );
    } catch {
      // quota failures must not look like a successful save
    }
  }, [circuit, overrides, exId]);

  useLayoutEffect(() => {
    if (showDocMenu && docMenuBtnRef.current) {
      const r = docMenuBtnRef.current.getBoundingClientRect();
      setDocMenuPos(placeTopbarMenu(r, { width: window.innerWidth, height: window.innerHeight }, "left", 296));
    }
    if (showMoreMenu && moreMenuBtnRef.current) {
      const r = moreMenuBtnRef.current.getBoundingClientRect();
      setMoreMenuPos(placeTopbarMenu(r, { width: window.innerWidth, height: window.innerHeight }, "right", 184));
    }
  }, [showDocMenu, showMoreMenu]);

  useEffect(() => {
    const onBeforeUnload = (ev: BeforeUnloadEvent) => {
      if (!dirtyRef.current) return;
      ev.preventDefault();
      ev.returnValue = "";
    };
    window.addEventListener("beforeunload", onBeforeUnload);
    return () => window.removeEventListener("beforeunload", onBeforeUnload);
  }, []);

  const extraProbes = useMemo(() => collectExtraProbes(traces), [traces]);
  const probedExprs = useMemo(
    () => new Set(traces.filter((t) => t.enabled).map((t) => t.expr)),
    [traces]
  );

  const commitCircuitEdit = useCallback(
    (next: CircuitIR) => {
      if (circuit) {
        setUndoStack((s) => [...s.slice(-29), circuit]);
        setRedoStack([]);
      }
      setCircuit(next);
      void apiValidate(next).then((v) => setDiagnostics(v.diagnostics ?? []));
    },
    [circuit]
  );

  const handleUndo = useCallback(() => {
    if (undoStack.length === 0 || !circuit) return;
    const prev = undoStack[undoStack.length - 1];
    setUndoStack((s) => s.slice(0, -1));
    setRedoStack((s) => [...s, circuit]);
    setCircuit(prev);
    void apiValidate(prev).then((v) => setDiagnostics(v.diagnostics ?? []));
  }, [undoStack, circuit]);

  const handleRedo = useCallback(() => {
    if (redoStack.length === 0 || !circuit) return;
    const next = redoStack[redoStack.length - 1];
    setRedoStack((s) => s.slice(0, -1));
    setUndoStack((s) => [...s, circuit]);
    setCircuit(next);
    void apiValidate(next).then((v) => setDiagnostics(v.diagnostics ?? []));
  }, [redoStack, circuit]);

  const runStabilityNow = useCallback(async () => {
    if (!circuit) return;
    setBusyStability(true);
    try {
      const res = await apiStability(circuit, overrides);
      setStability(res.stability);
    } catch (e: any) {
      setErr(String(e?.message ?? e));
    } finally {
      setBusyStability(false);
    }
  }, [circuit, overrides]);

  const run = useCallback(() => {
    if (!circuit) return;
    setTransient(null);
    void runFullRest(circuit, overrides, acOpts, extraProbes);
  }, [circuit, overrides, acOpts, extraProbes, runFullRest]);

  const runAcOnly = useCallback(
    async (optsOverride = acOpts) => {
      if (!circuit) return;
      setBusy(true);
      setErr(null);
      try {
        const a = await apiAc(circuit, overrides, optsOverride);
        setAc(a);
      } catch (e: any) {
        setAc(null);
        setErr(String(e?.message ?? e));
      } finally {
        setBusy(false);
      }
    },
    [circuit, overrides, acOpts]
  );

  const runTransientNow = useCallback(
    async (cfgOverride = transientCfg, probesOverride = extraProbes) => {
      if (!circuit) return;
      setBusyTransient(true);
      setErr(null);
      try {
        const tr = await apiTransient(circuit, overrides, cfgOverride, probesOverride);
        setTransient(tr);
        setScopeSource("transient");
      } catch (e: any) {
        setTransient(null);
        setErr(String(e?.message ?? e));
      } finally {
        setBusyTransient(false);
      }
    },
    [circuit, overrides, transientCfg, extraProbes]
  );

  const validateNow = useCallback(async () => {
    if (!circuit) return;
    try {
      const v = await apiValidate(circuit);
      setDiagnostics(v.diagnostics ?? []);
      setErr(null);
    } catch (e: any) {
      setErr(String(e?.message ?? e));
    }
  }, [circuit]);

  const triggerLiveSim = useCallback(
    (cir: CircuitIR, nextOv: Record<string, number>, probesList = extraProbes) => {
      setTransient(null);
      if (!liveWs) return;
      const sent = wsRef.current?.run(
        cir,
        nextOv,
        true,
        true,
        acOpts.mode,
        probesList,
        acOpts.sourceId,
        acOpts.outputNode
      );
      if (!sent) {
        void runFullRest(cir, nextOv, acOpts, probesList);
      }
    },
    [liveWs, runFullRest, acOpts, extraProbes]
  );

  const handleDeleteElement = useCallback(
    (elId: string) => {
      if (!circuit) return;
      const next = deleteElementFromCircuit(circuit, elId);
      commitCircuitEdit(next);
      if (selectedId === elId) setSelectedId(null);
    },
    [circuit, selectedId, commitCircuitEdit]
  );

  // Sync live waveform/circuit state across windows via BOTH BroadcastChannel and backend WS relay
  // Scoped strictly to `scopeSessionId` so multiple open workbench tabs never overwrite each other (#24)
  useEffect(() => {
    if (typeof BroadcastChannel === "undefined") return;
    const ch = new BroadcastChannel(`velopwl-scope-sync-${scopeSessionId}`);
    if (isPopoutScope) {
      ch.postMessage({ type: "request_snapshot", session: scopeSessionId });
      ch.onmessage = (ev) => {
        const d = ev.data;
        if (!d || d.type !== "snapshot" || (d.session && d.session !== scopeSessionId)) return;
        applyScopeSnapshot(d);
      };
    } else {
      ch.onmessage = (ev) => {
        if (ev.data?.type === "request_snapshot") {
          ch.postMessage({
            type: "snapshot",
            session: scopeSessionId,
            circuit,
            pop,
            transient,
            ac,
            stability,
            traces,
            paneCount,
            scopeSource,
            dockTab,
            acOpts,
            transientCfg,
          });
        }
      };
    }
    return () => ch.close();
  }, [
    isPopoutScope,
    scopeSessionId,
    applyScopeSnapshot,
    circuit,
    pop,
    transient,
    ac,
    stability,
    traces,
    paneCount,
    scopeSource,
    dockTab,
    acOpts,
    transientCfg,
  ]);

  useEffect(() => {
    if (isPopoutScope || !circuit) return;
    const snap = {
      session: scopeSessionId,
      circuit,
      pop,
      transient,
      ac,
      stability,
      traces,
      paneCount,
      scopeSource,
      dockTab,
      acOpts,
      transientCfg,
    };
    if (typeof BroadcastChannel !== "undefined") {
      const ch = new BroadcastChannel(`velopwl-scope-sync-${scopeSessionId}`);
      ch.postMessage({ type: "snapshot", ...snap });
      ch.close();
    }
    const timer = window.setTimeout(() => {
      void fetch(`/api/scope/snapshot?session=${encodeURIComponent(scopeSessionId)}`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(snap),
      }).catch(() => {});
    }, 60);
    return () => window.clearTimeout(timer);
  }, [
    isPopoutScope,
    scopeSessionId,
    circuit,
    pop,
    transient,
    ac,
    stability,
    traces,
    paneCount,
    scopeSource,
    dockTab,
    acOpts,
    transientCfg,
  ]);

  // Keyboard shortcuts
  useEffect(() => {
    const onKey = (ev: KeyboardEvent) => {
      const target = ev.target as HTMLElement | null;
      const tag = target?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
      if (target?.closest?.(".uplot-host")) return;
      if ((ev.ctrlKey || ev.metaKey) && ev.key.toLowerCase() === "z") {
        ev.preventDefault();
        if (ev.shiftKey) handleRedo();
        else handleUndo();
        return;
      }
      if ((ev.ctrlKey || ev.metaKey) && ev.key.toLowerCase() === "y") {
        ev.preventDefault();
        handleRedo();
        return;
      }
      if (ev.metaKey || ev.ctrlKey || ev.altKey) return;
      if (ev.key === "?" || (ev.key === "/" && ev.shiftKey)) {
        ev.preventDefault();
        setShowShortcuts((v) => !v);
        return;
      }
      if (ev.key === "1") {
        setViewLayout("schematic");
        setDockOpen(false);
        return;
      }
      if (ev.key === "2") {
        setViewLayout("split");
        setDockOpen(true);
        return;
      }
      if (ev.key === "3") {
        setViewLayout("scope");
        setDockOpen(true);
        return;
      }
      if (ev.key === "v" || ev.key === "V") setTool("select");
      if (ev.key === "p" || ev.key === "P") setTool("probe");
      if ((ev.key === "r" || ev.key === "R") && !selectedId) run();
      if (ev.key === "Escape") {
        setSelectedId(null);
        setShowShortcuts(false);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [run, handleUndo, handleRedo, selectedId, handleDeleteElement]);

  const handleOverrideChange = useCallback(
    (param: string, value: number) => {
      if (!circuit) return;
      const next = { ...overrides, [param]: value };
      setOverrides(next);
      triggerLiveSim(circuit, next);
    },
    [circuit, overrides, triggerLiveSim]
  );

  const handleResetOverride = useCallback(
    (param: string) => {
      if (!circuit) return;
      const next = { ...overrides };
      delete next[param];
      setOverrides(next);
      triggerLiveSim(circuit, next);
    },
    [circuit, overrides, triggerLiveSim]
  );

  const handleResetAllOverrides = useCallback(() => {
    if (!circuit) return;
    setOverrides({});
    triggerLiveSim(circuit, {});
  }, [circuit, triggerLiveSim]);

  const handleUpdateElementField = useCallback(
    (elId: string, updater: (el: CircuitElement) => CircuitElement) => {
      if (!circuit) return;
      const next: CircuitIR = {
        ...circuit,
        elements: circuit.elements.map((e) => (e.id === elId ? updater(e) : e)),
      };
      commitCircuitEdit(next);
      triggerLiveSim(next, overrides);
    },
    [circuit, overrides, commitCircuitEdit, triggerLiveSim]
  );

  const handleUpdateElementPin = useCallback(
    (elId: string, field: string, value: string) => {
      if (!circuit) return;
      const next = updateElementPin(circuit, elId, field, value);
      commitCircuitEdit(next);
    },
    [circuit, commitCircuitEdit]
  );

  const handleAddElement = useCallback(
    (kind: string) => {
      if (!circuit) return;
      const { circuit: next, newId } = createElementInCircuit(circuit, kind);
      commitCircuitEdit(next);
      setLastAddedId(newId);
      setSelectedId(newId);
    },
    [circuit, commitCircuitEdit]
  );

  const handleGroundSelected = useCallback(() => {
    if (!circuit || !selectedId) return;
    const next = groundElementPin(circuit, selectedId);
    commitCircuitEdit(next);
  }, [circuit, selectedId, commitCircuitEdit]);

  const handleConnectPins = useCallback(
    (
      srcId: string,
      srcHandle: string | null | undefined,
      dstId: string,
      dstHandle: string | null | undefined
    ) => {
      if (!circuit) return;
      const next = connectElementPins(circuit, srcId, srcHandle, dstId, dstHandle);
      if (next) commitCircuitEdit(next);
    },
    [circuit, commitCircuitEdit]
  );

  const handleDisconnectEdge = useCallback(
    (targetId: string, netName: string) => {
      if (!circuit) return;
      const next = disconnectEdgeInCircuit(circuit, targetId, netName);
      commitCircuitEdit(next);
    },
    [circuit, commitCircuitEdit]
  );

  const handleRenameElement = useCallback(
    (oldId: string, newId: string) => {
      if (!circuit) return;
      const next = renameElementId(circuit, oldId, newId);
      if (!next) return;
      commitCircuitEdit(next);
      if (selectedId === oldId) setSelectedId(newId.trim());
    },
    [circuit, selectedId, commitCircuitEdit]
  );

  const handleRenameNetLabel = useCallback(
    (oldNet: string, newNet: string) => {
      if (!circuit) return;
      const next = renameNetLabel(circuit, oldNet, newNet);
      if (!next) return;
      commitCircuitEdit(next);
    },
    [circuit, commitCircuitEdit]
  );

  // M11 CAD Free-Drawing & Hierarchical Subcircuit Handlers
  const handleCommitPositions = useCallback(
    (positions: Record<string, { x: number; y: number }>) => {
      if (!circuit) return;
      const layout = { ...(circuit.layout ?? {}) };
      for (const [id, p] of Object.entries(positions)) {
        layout[id] = { ...(layout[id] ?? {}), x: p.x, y: p.y };
      }
      commitCircuitEdit({ ...circuit, layout });
    },
    [circuit, commitCircuitEdit]
  );

  const handleResetLayout = useCallback(() => {
    if (!circuit) return;
    commitCircuitEdit({ ...circuit, layout: {}, wireOffsets: {} });
  }, [circuit, commitCircuitEdit]);

  const handleRotateElements = useCallback(
    (ids: string[], deltaDeg = 90) => {
      if (!circuit) return;
      commitCircuitEdit(rotateElementsInCircuit(circuit, ids, deltaDeg));
    },
    [circuit, commitCircuitEdit]
  );

  const handleFlipElements = useCallback(
    (ids: string[], axis: "x" | "y") => {
      if (!circuit) return;
      commitCircuitEdit(flipElementsInCircuit(circuit, ids, axis));
    },
    [circuit, commitCircuitEdit]
  );

  const handleDeleteElements = useCallback(
    (ids: string[]) => {
      if (!circuit) return;
      commitCircuitEdit(deleteElementsFromCircuit(circuit, ids));
      if (selectedId && ids.includes(selectedId)) setSelectedId(null);
    },
    [circuit, selectedId, commitCircuitEdit]
  );

  const handleDuplicateElements = useCallback(
    (elements: CircuitElement[], layout: Record<string, ElementLayout>): string[] => {
      if (!circuit) return [];
      const res = duplicateElementsInCircuit(circuit, elements, layout, { x: 48, y: 48 });
      commitCircuitEdit(res.circuit);
      return res.newIds;
    },
    [circuit, commitCircuitEdit]
  );

  const wireOffsetBaseRef = useRef<CircuitIR | null>(null);
  const handleWireOffsetChange = useCallback(
    (edgeId: string, nextOffset: number) => {
      setCircuit((prev) => {
        if (!prev) return prev;
        if (!wireOffsetBaseRef.current) wireOffsetBaseRef.current = prev;
        return updateWireOffsetInCircuit(prev, edgeId, nextOffset);
      });
    },
    []
  );
  const handleWireOffsetCommit = useCallback(
    (edgeId: string, nextOffset: number) => {
      const base = wireOffsetBaseRef.current ?? circuit;
      wireOffsetBaseRef.current = null;
      if (!base) return;
      commitCircuitEdit(updateWireOffsetInCircuit(base, edgeId, nextOffset));
    },
    [circuit, commitCircuitEdit]
  );

  const handleGroupSubcircuit = useCallback(
    (memberIds: string[], name?: string) => {
      if (!circuit) return;
      const res = groupElementsIntoSubcircuit(circuit, memberIds, name);
      if (res) {
        commitCircuitEdit(res.circuit);
        setSelectedId(null);
      }
    },
    [circuit, commitCircuitEdit]
  );

  const handleToggleSubcircuit = useCallback(
    (groupId: string) => {
      if (!circuit) return;
      commitCircuitEdit(toggleSubcircuitCollapse(circuit, groupId));
    },
    [circuit, commitCircuitEdit]
  );

  const handleUngroupSubcircuit = useCallback(
    (groupId: string) => {
      if (!circuit) return;
      commitCircuitEdit(ungroupSubcircuit(circuit, groupId));
    },
    [circuit, commitCircuitEdit]
  );

  const handleSaveSubcircuitMacro = useCallback(
    (groupId: string) => {
      if (!circuit) return;
      const grp = (circuit.groups ?? []).find((g) => g.id === groupId);
      if (!grp) return;
      const macro = buildMacroFromGroup(circuit, grp.name, grp.members);
      setSavedMacros(saveSubcircuitMacro(macro));
      setViewSettings((s) => ({ ...s, showPalette: true }));
    },
    [circuit]
  );

  const handleInstantiateMacro = useCallback(
    (macro: SavedSubcircuitMacro) => {
      if (!circuit) return;
      const mergedParams = { ...(circuit.parameters ?? {}) };
      for (const [k, v] of Object.entries(macro.parameters ?? {})) {
        if (!(k in mergedParams)) mergedParams[k] = v;
      }
      const dup = duplicateElementsInCircuit(
        { ...circuit, parameters: mergedParams },
        macro.elements,
        macro.layout,
        { x: 64, y: 64 }
      );
      const grouped = groupElementsIntoSubcircuit(dup.circuit, dup.newIds, macro.name);
      commitCircuitEdit(grouped ? grouped.circuit : dup.circuit);
    },
    [circuit, commitCircuitEdit]
  );

  const handleDeleteMacro = useCallback((id: string) => {
    setSavedMacros(deleteSubcircuitMacro(id));
  }, []);

  const handleAlignElements = useCallback(
    (ids: string[], positions: Record<string, { x: number; y: number }>, mode: AlignMode) => {
      if (!circuit) return;
      commitCircuitEdit(alignElementsInCircuit(circuit, ids, positions, mode));
    },
    [circuit, commitCircuitEdit]
  );

  const handleExportExternalNetlist = useCallback(
    async (format: "spice" | "ltspice" | "sxsch" | "sxcmp" | "wxsch") => {
      if (!circuit) return;
      try {
        const res = await apiExportNetlist(circuit, format, overrides);
        const blob = new Blob([res.content], { type: "text/plain;charset=utf-8" });
        const url = URL.createObjectURL(blob);
        const a = document.createElement("a");
        a.href = url;
        a.download = res.filename;
        a.click();
        URL.revokeObjectURL(url);
      } catch (e: any) {
        setErr(String(e?.message ?? e));
      }
    },
    [circuit, overrides]
  );

  const handleCreateNewSchematic = async () => {
    const clean = newName.trim() || "new-schematic";
    const dupExists = savedProjects.some((p) => p.name === clean);
    if (dupExists && !newOverwriteConfirmed) {
      setNewProjectErr(`已存在同名工程「${clean}」，请更改名称或勾选下方「覆盖已有同名工程」。`);
      return;
    }
    const cir = createTemplateSchematic(newTpl, clean);
    try {
      const res = await saveProject({
        id: null,
        name: clean,
        circuit: cir,
        overwrite: newOverwriteConfirmed,
      });
      if (circuit) setUndoStack((s) => [...s.slice(-29), circuit]);
      setSavedProjects(res.projects);
      setActiveProjectId(res.project.id);
      activateCircuit("__custom__", res.project.circuit);
      setNewProjectErr(null);
      setNewOverwriteConfirmed(false);
      setShowNewModal(false);
    } catch (e) {
      setNewProjectErr(e instanceof Error ? e.message : String(e));
    }
  };

  const handleSaveSchematic = () => {
    if (!circuit) return;
    const base = (circuit.meta?.name || exId || "schematic").replace(/[^a-zA-Z0-9_-]+/g, "_");
    const blob = new Blob([JSON.stringify(circuit, null, 2) + "\n"], {
      type: "application/json;charset=utf-8",
    });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = `${base}.circuit.json`;
    a.click();
    URL.revokeObjectURL(url);
  };

  const handleSaveToLocalProjects = async () => {
    if (!circuit) return;
    const cleanName = circuit.meta?.name?.trim() || exId || `project-${Date.now()}`;
    const existingProj = activeProjectId
      ? savedProjects.find((p) => p.id === activeProjectId)
      : undefined;
    try {
      const res = await saveProject({
        id: activeProjectId,
        name: cleanName,
        circuit,
        overwrite: Boolean(activeProjectId),
        expectedVersion: existingProj?.version ?? null,
      });
      setSavedProjects(res.projects);
      setActiveProjectId(res.project.id);
      setExId("__custom__");
    } catch (e) {
      if (e instanceof ProjectStoreError && e.code === "DUPLICATE_NAME") {
        // Save as a distinct suffixed copy instead of silently clobbering an unrelated project
        const altName = `${cleanName} (${new Date().toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" })})`;
        const res = await saveProject({ id: null, name: altName, circuit, overwrite: false });
        setSavedProjects(res.projects);
        setActiveProjectId(res.project.id);
        setExId("__custom__");
        setGuideHint(`已另存为「${altName}」，避免覆盖同名工程「${cleanName}」`);
        window.setTimeout(() => setGuideHint(null), 4000);
      } else {
        setErr(e instanceof Error ? e.message : String(e));
      }
    }
  };

  const activateCircuit = (id: string, cir: CircuitIR) => {
    const trDef = defaultTracesFor(cir);
    const tcDef = defaultTransientCfgFor(cir);
    const hasLoop = cir.elements.some(
      (e) => e.kind === "compensator" || e.kind === "comparator" || e.kind === "sawtooth"
    );
    const nextAc = {
      mode: (hasLoop ? "loop_gain" : "auto") as AcMode,
      sourceId: defaultRefSource(cir),
      outputNode: cir.nodes.includes("vout")
        ? "vout"
        : cir.nodes.find((n) => n !== cir.ground) ?? "vout",
      fStart: 10,
      fStop: hasLoop ? 90000 : 50000,
      pointsPerDecade: 60,
    };
    setExId(id);
    setCircuit(cir);
    setLastAddedId(null);
    setUndoStack([]);
    setRedoStack([]);
    setOverrides({});
    setSelectedId(null);
    setTransient(null);
    setDiagnostics([]);
    setTraces(trDef.traces);
    setPaneCount(trDef.paneCount);
    setTransientCfg(tcDef);
    setAcOpts(nextAc);

    const pList = collectExtraProbes(trDef.traces);
    const hasPulse = cir.elements.some(
      (e) => e.waveform?.type === "pulse" || e.waveform?.type === "pwl"
    );
    if (hasPulse) {
      setScopeSource("transient");
      void runFullRest(cir, {}, nextAc, pList);
      setBusyTransient(true);
      void apiTransient(cir, {}, tcDef, pList)
        .then((tr) => setTransient(tr))
        .catch((e) => setErr(String(e?.message ?? e)))
        .finally(() => setBusyTransient(false));
    } else {
      setScopeSource("pop");
      void runFullRest(cir, {}, nextAc, pList);
    }
  };

  const handleSelectExample = (id: string) => {
    const found = examples.find((e) => e.id === id);
    if (!found) return;
    activateCircuit(id, found.circuit);
  };

  const handleLoadCircuit = (next: CircuitIR) => {
    activateCircuit("__custom__", next);
  };

  const handleAppendElements = (els: CircuitElement[]) => {
    if (!circuit) return;
    const existingIds = new Set(circuit.elements.map((e) => e.id));
    const nodes = new Set(circuit.nodes);
    const deduped = els.map((el) => {
      let id = el.id;
      let idx = 2;
      while (existingIds.has(id)) {
        id = `${el.id}_${idx++}`;
      }
      existingIds.add(id);
      for (const k of ["p", "n", "anode", "cathode"]) {
        if (typeof el[k] === "string" && el[k]) nodes.add(el[k]);
      }
      return { ...el, id };
    });
    const next: CircuitIR = {
      ...circuit,
      nodes: Array.from(nodes),
      elements: [...circuit.elements, ...deduped],
    };
    commitCircuitEdit(next);
  };

  // Probe click handler: toggle existing trace or add & fetch new probe immediately!
  const handleProbeTrigger = useCallback(
    (expr: string) => {
      if (!circuit) return;
      const existing = traces.find((t) => t.kind === "probe" && t.expr === expr);
      let nextTraces: TraceSpec[];
      let needsFetch = false;
      if (existing) {
        nextTraces = traces.map((t) =>
          t.id === existing.id ? { ...t, enabled: !t.enabled } : t
        );
      } else {
        const targetPane = expr.startsWith("v(") ? 0 : Math.min(1, paneCount - 1);
        nextTraces = [
          ...traces,
          { id: `probe:${expr}`, label: expr, kind: "probe", expr, pane: targetPane, enabled: true },
        ];
        needsFetch = true;
      }
      setTraces(nextTraces);
      setDockTab("scope");
      if (!dockOpen) setDockOpen(true);

      if (needsFetch) {
        const pList = collectExtraProbes(nextTraces);
        if (scopeSource === "transient") {
          void runTransientNow(transientCfg, pList);
        } else {
          void apiPop(circuit, overrides, pList)
            .then((p) => setPop(p))
            .catch((e) => setErr(String(e?.message ?? e)));
        }
      }
    },
    [circuit, traces, paneCount, dockOpen, scopeSource, overrides, transientCfg, runTransientNow]
  );

  const handleAddMathTrace = useCallback(
    (expr: string, label: string, pane: number) => {
      if (!circuit) return;
      const id = `math:${Date.now()}`;
      const nextTraces: TraceSpec[] = [
        ...traces,
        { id, label, kind: "math", expr, pane, enabled: true },
      ];
      setTraces(nextTraces);
      const pList = collectExtraProbes(nextTraces);
      if (scopeSource === "transient") {
        void runTransientNow(transientCfg, pList);
      } else {
        void apiPop(circuit, overrides, pList)
          .then((p) => setPop(p))
          .catch((e) => setErr(String(e?.message ?? e)));
      }
    },
    [circuit, traces, scopeSource, overrides, transientCfg, runTransientNow]
  );

  const handleToggleTrace = useCallback((id: string) => {
    setTraces((prev) => prev.map((t) => (t.id === id ? { ...t, enabled: !t.enabled } : t)));
  }, []);

  const handleRemoveTrace = useCallback((id: string) => {
    setTraces((prev) => prev.filter((t) => t.id !== id));
  }, []);

  const handleCycleTracePane = useCallback(
    (id: string) => {
      const mod = Math.max(2, paneCount);
      setTraces((prev) =>
        prev.map((t) => (t.id === id ? { ...t, pane: (t.pane + 1) % mod } : t))
      );
      if (paneCount < 2) setPaneCount(2);
    },
    [paneCount]
  );

  const handleSplitAllPanes = useCallback(() => {
    setTraces((prev) => {
      let p = 0;
      const next = prev.map((t) => (t.enabled ? { ...t, pane: p++ } : t));
      setPaneCount(Math.max(1, p));
      return next;
    });
  }, []);

  const handleMergeAllPanes = useCallback(() => {
    setTraces((prev) => prev.map((t) => ({ ...t, pane: 0 })));
    setPaneCount(1);
  }, []);

  const handleAddPane = useCallback(() => {
    setPaneCount((c) => Math.min(4, c + 1));
  }, []);

  const vsourceIds = useMemo(() => {
    const els = circuit?.elements ?? [];
    const acs = els.filter((e) => e.kind === "ac_source").map((e) => e.id);
    const vs = els.filter((e) => e.kind === "vsource").map((e) => e.id);
    return [...acs, ...vs];
  }, [circuit]);

  const bodeNodeOptions = useMemo(() => {
    if (!circuit) return [];
    const gnd = circuit.ground || "gnd";
    const list = circuit.nodes.filter((n) => n !== gnd);
    // Prioritize output node first and reference nodes last so Bode probe never defaults to v(vref)
    return list.sort((a, b) => {
      const score = (s: string) => {
        const low = s.toLowerCase();
        if (low === "vout" || low === "out") return 0;
        if (low.includes("ref")) return 2;
        return 1;
      };
      return score(a) - score(b);
    });
  }, [circuit]);

  const hasControlLoop = !!circuit?.elements.some(
    (e) => e.kind === "comparator" || e.kind === "sawtooth" || e.kind === "compensator"
  );

  const handleApplyCompensator = useCallback(
    (spec: CompDesignState) => {
      if (!circuit) return;
      const existing = circuit.elements.find((e) => e.kind === "compensator");
      let next: CircuitIR;
      let nextAcOpts = acOpts;
      if (existing) {
        next = {
          ...circuit,
          elements: circuit.elements.map((el) =>
            el.id === existing.id
              ? {
                  ...el,
                  comp_type: spec.compType,
                  f_ugf: spec.fUgf,
                  f_z1: spec.compType === "type1" ? undefined : spec.fZ1,
                  f_p1: spec.compType === "type1" ? undefined : spec.fP1,
                  f_z2: spec.compType === "type3" ? spec.fZ2 : undefined,
                  f_p2: spec.compType === "type3" ? spec.fP2 : undefined,
                  r1_ref: spec.r1Ohm,
                }
              : el
          ),
        };
      } else {
        // Convert open-loop circuit cleanly into closed-loop with a single unified COMP1 block
        const gnd = circuit.ground || "gnd";
        const voutTarget = Number((pop?.metrics?.vout_avg || 5.0).toFixed(3));
        const clkSw = circuit.elements.find(
          (e) => e.kind === "pwl_switch" && e.control?.type === "clock"
        );
        const fswExpr = clkSw?.control?.freq ?? 200000;
        const dutyInit =
          typeof clkSw?.control?.duty === "number"
            ? clkSw.control.duty
            : circuit.parameters?.D ?? 0.42;
        const nodes = Array.from(new Set([...circuit.nodes, "vref"]));
        const signals = Array.from(new Set([...(circuit.signals ?? []), "dctrl", "ramp", "gate"]));
        const elements = circuit.elements.map((el) =>
          clkSw && el.id === clkSw.id
            ? { ...el, control: { type: "signal", signal: "gate", vth: 0.5 } }
            : el
        );
        if (!elements.some((e) => e.id.toUpperCase() === "VREF")) {
          elements.push({
            id: "VREF",
            kind: "vsource",
            p: "vref",
            n: gnd,
            waveform: { type: "dc", value: voutTarget },
          });
        }
        elements.push(
          {
            id: "COMP1",
            kind: "compensator",
            comp_type: spec.compType,
            vref: "vref",
            vfb: "vout",
            out: "dctrl",
            f_ugf: spec.fUgf,
            ...(spec.compType !== "type1" ? { f_z1: spec.fZ1, f_p1: spec.fP1 } : {}),
            ...(spec.compType === "type3" ? { f_z2: spec.fZ2, f_p2: spec.fP2 } : {}),
            lo: 0.05,
            hi: 0.92,
            ic: dutyInit,
            r1_ref: spec.r1Ohm,
          },
          {
            id: "RAMP",
            kind: "sawtooth",
            out: "ramp",
            freq: fswExpr,
            amp: 1,
            offset: 0,
            phaseDeg: 0,
          },
          {
            id: "CMP1",
            kind: "comparator",
            inp: "dctrl",
            inn: "ramp",
            out: "gate",
            hyst: 0,
            voh: 1,
            vol: 0,
          }
        );
        next = { ...circuit, nodes, signals, elements };
        nextAcOpts = { ...acOpts, mode: "loop_gain", sourceId: "VREF" };
        setAcOpts(nextAcOpts);
      }

      setUndoStack((s) => [...s.slice(-29), circuit]);
      setCircuit(next);
      void apiCanvasSync(next).catch(() => {});
      void (async () => {
        try {
          const p = await apiPop(next, overrides, collectExtraProbes(traces));
          setPop(p);
          setDiagnostics(p.diagnostics ?? []);
          const a = await apiAc(next, overrides, nextAcOpts);
          setAc(a);
          const st = await apiStability(next, overrides);
          if (st.stability) setStability(st.stability);
          setErr(null);
        } catch (e: any) {
          setErr(String(e?.message ?? e));
        }
      })();
    },
    [circuit, acOpts, pop, overrides, traces]
  );

  const agentUiContext = useMemo<AgentUiContext>(
    () => ({
      viewLayout,
      dockTab,
      scopeSource,
      selectedId,
      acOpts: {
        mode: acOpts.mode,
        sourceId: acOpts.sourceId,
        outputNode: acOpts.outputNode,
        fStart: acOpts.fStart,
        fStop: acOpts.fStop,
      },
      transientCfg: {
        tStart: transientCfg.tStart,
        tEnd: transientCfg.tEnd,
        hMax: transientCfg.hMax,
        windowCycles: transientCfg.windowCycles,
      },
      popSummary: pop
        ? `converged=${pop.converged}, triggered=${Boolean(pop.triggered)}, fsw=${pop.switchingFreqHz ? `${(pop.switchingFreqHz / 1e3).toFixed(1)}kHz` : "n/a"}, vout=${pop.metrics?.vout_avg?.toFixed(4) ?? "n/a"}V, ripple=${pop.metrics?.vout_ripple_pp ? `${(pop.metrics.vout_ripple_pp * 1e3).toFixed(2)}mV` : "n/a"}`
        : "not run",
      acSummary: ac
        ? `converged=${ac.converged}, mode=${ac.mode}, ${ac.sourceLabel ?? ""}->v(${ac.outputNode ?? "vout"}), pts=${ac.points?.length ?? 0}, fc=${ac.fcHz ? `${(ac.fcHz / 1e3).toFixed(2)}kHz` : "n/a"}, PM=${ac.phaseMarginDeg !== null ? `${ac.phaseMarginDeg.toFixed(1)}deg` : "n/a"}${ac.diagnostics?.length ? `, diag=${ac.diagnostics.map((d) => d.message).join("; ")}` : ""}`
        : "not run",
      transientSummary: transient
        ? `converged=${transient.converged}, fsw=${transient.detectedFreqHz ? `${(transient.detectedFreqHz / 1e3).toFixed(1)}kHz` : "n/a"}, vout=${transient.metrics?.vout_avg?.toFixed(4) ?? "n/a"}V, ripple=${transient.metrics?.vout_ripple_pp ? `${(transient.metrics.vout_ripple_pp * 1e3).toFixed(2)}mV` : "n/a"}`
        : "not run",
      diagnosticsSummary:
        diagnostics.length > 0
          ? diagnostics
              .slice(0, 4)
              .map((d) => `${d.code}:${d.message}`)
              .join("; ")
          : "none",
    }),
    [viewLayout, dockTab, scopeSource, selectedId, acOpts, transientCfg, pop, ac, transient, diagnostics]
  );

  const effectiveAcVisual = useMemo(() => {
    if (!circuit) return null;
    const mode =
      acOpts.mode === "auto" ? (hasControlLoop ? "gvr" : "gvd") : acOpts.mode;
    return {
      mode,
      sourceId: acOpts.sourceId,
      outputNode: acOpts.outputNode || "vout",
    };
  }, [circuit, acOpts, hasControlLoop]);

  return (
    <div className="workbench">
      <header className="topbar">
        <span className="brand">
          <span className="brand-dot" /> VeloPWL
        </span>

        {updateInfo?.updateAvailable && (
          <button
            type="button"
            className="update-badge-pill"
            onClick={() => setShowUpdate(true)}
            title={`发现新版本 v${updateInfo.latestVersion}（当前 v${updateInfo.currentVersion}），点击查看并一键升级`}
          >
            <span className="update-badge-dot" aria-hidden="true" />
            有更新 v{updateInfo.latestVersion}
          </button>
        )}

        {/* Sculpted Document Switcher: My Projects first + Built-in Defaults tucked inside collapsible "默认" folder */}
        <div className="doc-menu-wrap">
          <button
            ref={docMenuBtnRef}
            type="button"
            className={`doc-pill ${showDocMenu ? "active" : ""}`}
            onClick={() => setShowDocMenu((v) => !v)}
            title="切换、管理或删除原理图（内置样例收纳于「默认」文件夹）"
            aria-label="切换原理图"
          >
            <FileText size={13} className="muted" />
            <span className="doc-pill-name">
              {circuit?.meta?.name || exId || "未命名原理图"}
            </span>
            {activeProjectId && <span className="doc-dot" title="已保存至我的工程" />}
            <ChevronDown size={12} className="muted" />
          </button>

          {showDocMenu &&
            createPortal(
            <div
              className="doc-popover is-portal"
              style={{ top: docMenuPos.top, left: docMenuPos.left }}
              onMouseLeave={() => setShowDocMenu(false)}
            >
              <div className="doc-pop-head">
                <span className="doc-pop-title">原理图</span>
                <div style={{ display: "flex", gap: 4 }}>
                  <button
                    type="button"
                    className="btn btn-xs"
                    onClick={() => {
                      void handleSaveToLocalProjects();
                    }}
                    title="保存当前原理图到我的工程"
                  >
                    <Save size={11} /> 保存
                  </button>
                  <button
                    type="button"
                    className="btn btn-xs primary"
                    onClick={() => {
                      setShowDocMenu(false);
                      setNewProjectErr(null);
                      setNewOverwriteConfirmed(false);
                      setShowNewModal(true);
                    }}
                    title="新建原理图"
                  >
                    <FilePlus2 size={11} /> 新建
                  </button>
                </div>
              </div>

              <div className="doc-section-label">我的工程 ({savedProjects.length})</div>
              {savedProjects.length === 0 ? (
                <div className="doc-empty muted">点击右上角「保存」或「新建」创建个人原理图</div>
              ) : (
                <div className="doc-list">
                  {savedProjects.map((proj) => {
                    const isCur = activeProjectId === proj.id;
                    return (
                      <div key={proj.id} className={`doc-row ${isCur ? "active" : ""}`}>
                        <button
                          type="button"
                          className="doc-row-main"
                          onClick={() => {
                            setActiveProjectId(proj.id);
                            setShowDocMenu(false);
                            activateCircuit("__custom__", proj.circuit);
                          }}
                        >
                          <FileText size={12} />
                          <span className="doc-row-name">{proj.name}</span>
                        </button>
                        <button
                          type="button"
                          className="doc-row-del"
                          title={`删除原理图「${proj.name}」`}
                          aria-label={`删除 ${proj.name}`}
                          onClick={(e) => {
                            e.stopPropagation();
                            void deleteProject(proj.id)
                              .then((remaining) => {
                                setSavedProjects(remaining);
                                if (activeProjectId === proj.id) {
                                  if (remaining[0]) {
                                    setActiveProjectId(remaining[0].id);
                                    activateCircuit("__custom__", remaining[0].circuit);
                                  } else {
                                    const blank = createTemplateSchematic("blank", "untitled");
                                    setActiveProjectId(null);
                                    activateCircuit("__custom__", blank);
                                  }
                                }
                              })
                              .catch((errObj) =>
                                setErr(errObj instanceof Error ? errObj.message : String(errObj))
                              );
                          }}
                        >
                          <Trash2 size={12} />
                        </button>
                      </div>
                    );
                  })}
                </div>
              )}

              <div className="doc-divider" />

              {/* Built-in default examples tucked quietly inside a collapsible "默认" folder */}
              <button
                type="button"
                className="doc-folder-toggle"
                onClick={() => setDefaultFolderOpen((o) => !o)}
                aria-expanded={defaultFolderOpen}
              >
                {defaultFolderOpen ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
                {defaultFolderOpen ? <FolderOpen size={13} /> : <Folder size={13} />}
                <span>默认</span>
                <span className="doc-folder-count numeric">{examples.length}</span>
              </button>

              {defaultFolderOpen && (
                <div className="doc-list doc-folder-items">
                  {examples.map((ex) => {
                    const isCur = !activeProjectId && exId === ex.id;
                    return (
                      <div key={ex.id} className={`doc-row ${isCur ? "active" : ""}`}>
                        <button
                          type="button"
                          className="doc-row-main"
                          onClick={() => {
                            setActiveProjectId(null);
                            handleSelectExample(ex.id);
                            setShowDocMenu(false);
                          }}
                        >
                          <FileText size={12} />
                          <span className="doc-row-name">{ex.name || ex.id}</span>
                        </button>
                      </div>
                    );
                  })}
                </div>
              )}

              <div className="doc-divider" />
              <button
                type="button"
                className="doc-clear-btn"
                onClick={() => {
                  const blank = createTemplateSchematic("blank", "untitled");
                  setActiveProjectId(null);
                  setExId("__custom__");
                  setCircuit(blank);
                  setOverrides({});
                  setPop(null);
                  setAc(null);
                  setStability(null);
                  setShowDocMenu(false);
                  void apiCanvasSync(blank);
                }}
              >
                <Trash2 size={12} /> 清空当前画布
              </button>
            </div>,
            document.body
          )}
        </div>

        <button
          type="button"
          className={`icon-btn ${viewSettings.showPalette ? "active" : ""}`}
          onClick={() =>
            setViewSettings((s) => ({ ...s, showPalette: !s.showPalette }))
          }
          title="元件库（展开/收起）"
          aria-label="元件库"
        >
          <PanelLeft size={15} />
        </button>

        <div className="seg" role="tablist" aria-label="画布工具模式">
          <button
            type="button"
            className={tool === "select" ? "active" : ""}
            onClick={() => setTool("select")}
            title="选择与编辑 (V)"
            aria-label="选择模式"
          >
            <MousePointer2 size={13} />
          </button>
          <button
            type="button"
            className={tool === "probe" ? "active" : ""}
            onClick={() => setTool("probe")}
            title="探针测波形 (P)"
            aria-label="探针模式"
          >
            <Crosshair size={13} />
          </button>
        </div>

        {tool === "probe" && (
          <select
            className="btn"
            style={{ padding: "0 6px" }}
            aria-label="探针类型"
            value={probeSubMode}
            onChange={(e) => setProbeSubMode(e.target.value as ProbeSubMode)}
          >
            <option value="auto">自动</option>
            <option value="voltage">V</option>
            <option value="current">I</option>
          </select>
        )}

        <button
          type="button"
          className="btn primary run-pill"
          onClick={run}
          disabled={busy || !circuit}
          title="运行 POP + AC 仿真 (R)"
          aria-label="运行仿真"
        >
          <Play size={13} /> {busy ? "…" : "运行"}
        </button>

        <div className="btn-group">
          <button
            type="button"
            className="icon-btn"
            onClick={handleUndo}
            disabled={undoStack.length === 0}
            title="撤销 (Ctrl+Z)"
            aria-label="撤销"
          >
            <Undo2 size={14} />
          </button>
          <button
            type="button"
            className="icon-btn"
            onClick={handleRedo}
            disabled={redoStack.length === 0}
            title="重做 (Ctrl+Y)"
            aria-label="重做"
          >
            <Redo2 size={14} />
          </button>
        </div>

        <div className="view-seg" role="tablist" aria-label="工作区视图分页">
          <button
            type="button"
            className={viewLayout === "schematic" ? "active" : ""}
            onClick={() => {
              setViewLayout("schematic");
              setDockOpen(false);
            }}
            title="原理图整页 (1)"
            aria-label="原理图整页"
          >
            <Square size={12} /> 图纸
          </button>
          <button
            type="button"
            className={viewLayout === "split" ? "active" : ""}
            onClick={() => {
              setViewLayout("split");
              setDockOpen(true);
            }}
            title="上下分屏 (2)"
            aria-label="分屏视图"
          >
            <Rows2 size={12} /> 分屏
          </button>
          <button
            type="button"
            className={viewLayout === "scope" ? "active" : ""}
            onClick={() => {
              setViewLayout("scope");
              setDockOpen(true);
            }}
            title="波形 / 波特图独立整页 (3)"
            aria-label="波形整页"
          >
            <Waves size={12} /> 波形
          </button>
        </div>

        <div className="spacer" />

        <div className="status-strip">
          {pop?.metrics && (
            <button
              type="button"
              className="telemetry-pill numeric"
              onClick={() => {
                setDockTab("stability");
                if (!dockOpen) setDockOpen(true);
              }}
              title={
                stability
                  ? `稳定性：${stability.overall_health} · |λ|max=${stability.max_floquet_mag.toFixed(4)}（点击查看详情）`
                  : "实时稳态读数"
              }
            >
              <span
                className={`health-dot ${stability?.overall_health ?? "NEUTRAL"}`}
                aria-hidden="true"
              />
              <span className="muted">{pop.metrics.mode}</span>
              <b>{pop.metrics.vout_avg.toFixed(3)} V</b>
            </button>
          )}
        </div>

        <div className="btn-group">
          {updateInfo?.updateAvailable && (
            <button
              type="button"
              className="btn primary"
              onClick={() => setShowUpdate(true)}
              title={`发现远端新版本 v${updateInfo.latestVersion}，点击一键升级`}
            >
              <CloudDownload size={13} /> v{updateInfo.latestVersion}
            </button>
          )}

          <button
            type="button"
            className="icon-btn"
            onClick={() => {
              setDesignInitTab("wizard");
              setShowDesignWizard(true);
            }}
            title="电源设计向导 & 工程评审报告"
            aria-label="设计向导"
          >
            <Wand2 size={15} />
          </button>

          <button
            type="button"
            className="icon-btn plugin-entry-btn"
            onClick={() => setShowPlugins(true)}
            title={`社区插件中心（已启用 ${pluginCount} 个插件）`}
            aria-label="插件中心"
          >
            <Puzzle size={15} />
            {pluginCount > 0 && <span className="micro-badge numeric">{pluginCount}</span>}
          </button>

          <button
            type="button"
            className={`icon-btn ${rightPane === "agent" ? "active" : ""}`}
            onClick={() => setRightPane((p) => (p === "agent" ? "inspector" : "agent"))}
            title="AI Agent 协同面板"
            aria-label="Agent"
          >
            <Bot size={15} />
          </button>

          <button
            type="button"
            className="icon-btn"
            onClick={() => setShowShortcuts(true)}
            title="快捷键速查 (?)"
            aria-label="快捷键"
          >
            <Keyboard size={15} />
          </button>

          <button
            type="button"
            className="icon-btn"
            onClick={() =>
              setTheme((m) => (m === "system" ? "light" : m === "light" ? "dark" : "system"))
            }
            title={`切换主题（当前：${theme === "system" ? "跟随系统" : theme === "light" ? "浅色" : "深色"}）`}
            aria-label="切换外观主题"
          >
            {theme === "system" ? <SunMoon size={15} /> : theme === "light" ? <Sun size={15} /> : <Moon size={15} />}
          </button>

          <div className="more-menu-wrap">
            <button
              ref={moreMenuBtnRef}
              type="button"
              className={`icon-btn ${showMoreMenu ? "active" : ""}`}
              onClick={() => setShowMoreMenu((v) => !v)}
              title="更多工具（参数扫描 / 导入网表 / JSON / 显示设置）"
              aria-label="更多工具"
            >
              <MoreHorizontal size={15} />
            </button>
            {showMoreMenu &&
              createPortal(
              <div
                className="more-menu is-portal"
                style={{ top: moreMenuPos.top, left: moreMenuPos.left }}
                onMouseLeave={() => setShowMoreMenu(false)}
              >
                <button
                  type="button"
                  onClick={() => {
                    setShowMoreMenu(false);
                    setShowSweep(true);
                  }}
                >
                  <SlidersHorizontal size={13} /> 扫描 / 蒙特卡洛
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setShowMoreMenu(false);
                    handleSaveToLocalProjects();
                  }}
                >
                  <Save size={13} /> 存至本地工程库
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setShowMoreMenu(false);
                    handleSaveSchematic();
                  }}
                >
                  <Download size={13} /> 下载原理图 (.json)
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setShowMoreMenu(false);
                    setDesignInitTab("report");
                    setShowDesignWizard(true);
                  }}
                >
                  <FileText size={13} /> 导出工程评审报告 (MD/PDF)
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setShowMoreMenu(false);
                    void handleExportExternalNetlist("sxsch");
                  }}
                >
                  <FileCode2 size={13} /> 导出 SIMetrix/SIMPLIS (.sxsch)
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setShowMoreMenu(false);
                    void handleExportExternalNetlist("sxcmp");
                  }}
                >
                  <FileCode2 size={13} /> 导出 SIMPLIS 组件 (.sxcmp)
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setShowMoreMenu(false);
                    void handleExportExternalNetlist("wxsch");
                  }}
                >
                  <FileCode2 size={13} /> 导出 SIMPLIS 图纸 (.wxsch)
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setShowMoreMenu(false);
                    void handleExportExternalNetlist("spice");
                  }}
                >
                  <FileCode2 size={13} /> 导出 SPICE 网表 (.cir)
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setShowMoreMenu(false);
                    void handleExportExternalNetlist("ltspice");
                  }}
                >
                  <FileCode2 size={13} /> 导出 LTspice 原理图 (.asc)
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setShowMoreMenu(false);
                    exportSchematicSvg(circuit?.meta?.name || exId || "schematic");
                  }}
                >
                  <ImageDown size={13} /> 导出原理图 (.svg)
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setShowMoreMenu(false);
                    setShowImport(true);
                  }}
                >
                  <Download size={13} /> 导入 SPICE / 器件
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setShowMoreMenu(false);
                    setShowJson(true);
                  }}
                >
                  <Braces size={13} /> 编辑 CircuitIR JSON
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setShowMoreMenu(false);
                    setShowSettings(true);
                  }}
                >
                  <Settings2 size={13} /> 显示设置
                </button>
                <button
                  type="button"
                  onClick={() => {
                    setShowMoreMenu(false);
                    setShowUpdate(true);
                  }}
                >
                  <CloudDownload size={13} /> 远程更新 (v{updateInfo?.currentVersion ?? "0.5.0"})
                </button>
                {lastLatencyMs !== null && (
                  <div className="more-menu-foot muted numeric">
                    上次求解 {lastLatencyMs.toFixed(1)} ms
                  </div>
                )}
              </div>,
              document.body
            )}
          </div>
        </div>
      </header>

      <main className="workspace">
        {viewLayout !== "scope" && (
          <div
            className="stage-area"
            style={{
              paddingBottom:
                viewLayout === "schematic" ? 0 : dockOpen ? dockH : 38,
            }}
          >
          {viewSettings.showPalette && (
            <ComponentPalette
              selectedId={selectedId}
              macros={savedMacros}
              onAddElement={handleAddElement}
              onGroundSelected={handleGroundSelected}
              onInstantiateMacro={handleInstantiateMacro}
              onDeleteMacro={handleDeleteMacro}
            />
          )}

          <div className="canvas-region">
            <SchematicCanvas
              circuit={circuit}
              overrides={overrides}
              selectedId={selectedId}
              lastAddedId={lastAddedId}
              toolMode={tool}
              probeSubMode={probeSubMode}
              probedExprs={probedExprs}
              metrics={pop?.metrics}
              viewSettings={viewSettings}
              acVisual={effectiveAcVisual}
              onSelectElement={setSelectedId}
              onProbeTrigger={handleProbeTrigger}
              onConnectPins={handleConnectPins}
              onDisconnectEdge={handleDisconnectEdge}
              onRenameNetLabel={handleRenameNetLabel}
              onCommitPositions={handleCommitPositions}
              onResetLayout={handleResetLayout}
              onRotateElements={handleRotateElements}
              onFlipElements={handleFlipElements}
              onDeleteElements={handleDeleteElements}
              onDuplicateElements={handleDuplicateElements}
              onWireOffsetChange={handleWireOffsetChange}
              onWireOffsetCommit={handleWireOffsetCommit}
              onGroupSubcircuit={handleGroupSubcircuit}
              onToggleSubcircuit={handleToggleSubcircuit}
              onUngroupSubcircuit={handleUngroupSubcircuit}
              onSaveSubcircuitMacro={handleSaveSubcircuitMacro}
              onAlignElements={handleAlignElements}
            />
            {guideHint && (
              <div className="toast-guide" role="status">
                <span>🧭 {guideHint}</span>
                <button
                  type="button"
                  className="icon-btn"
                  onClick={() => setGuideHint(null)}
                  aria-label="关闭向导提示"
                >
                  ×
                </button>
              </div>
            )}
            {err && (
              <div className="toast-err" role="alert">
                <span>{err}</span>
                <button
                  type="button"
                  className="icon-btn"
                  onClick={() => setErr(null)}
                  aria-label="关闭错误提示"
                >
                  ×
                </button>
              </div>
            )}
          </div>

          {rightPane === "inspector" ? (
            <InspectorPanel
              circuit={circuit}
              overrides={overrides}
              selectedId={selectedId}
              diagnostics={diagnostics}
              liveWs={liveWs}
              wsStatus={wsStatus}
              onOverrideChange={handleOverrideChange}
              onResetOverride={handleResetOverride}
              onResetAllOverrides={handleResetAllOverrides}
              onToggleLiveWs={setLiveWs}
              onUpdateElementField={handleUpdateElementField}
              onUpdateElementPin={handleUpdateElementPin}
              onRenameElement={handleRenameElement}
              onDeleteElement={handleDeleteElement}
              onRotateElement={(id) => handleRotateElements([id], 90)}
              onFlipElement={(id, axis) => handleFlipElements([id], axis)}
              onValidate={() => void validateNow()}
              onSelectElement={setSelectedId}
              onOpenCompDesigner={() => {
                setDockTab("bode");
                setDockOpen(true);
                setCompDesignerOpen(true);
                if (dockH < 430) setDockH(430);
              }}
            />
          ) : (
            <AgentPanel
              circuit={circuit}
              stability={stability}
              uiContext={agentUiContext}
              pendingPrompt={pendingAgentPrompt}
              onPendingPromptConsumed={() => setPendingAgentPrompt(null)}
              onClose={() => setRightPane("inspector")}
            />
          )}
        </div>
        )}

        {viewLayout !== "schematic" && (
          <WaveformDock
            open={viewLayout === "scope" ? true : dockOpen}
            fullPage={viewLayout === "scope"}
            onToggleFullPage={() =>
              setViewLayout((v) => (v === "scope" ? "split" : "scope"))
            }
            onPopoutWindow={() => {
              window.open(
                `${window.location.origin}/?view=scope&session=${encodeURIComponent(scopeSessionId)}`,
                `velopwl-scope-${scopeSessionId}`,
                "width=1280,height=780"
              );
            }}
            height={dockH}
          tab={dockTab}
          scopeSource={scopeSource}
          pop={pop}
          transient={transient}
          ac={ac}
          stability={stability}
          busyStability={busyStability}
          traces={traces}
          paneCount={paneCount}
          themeKey={resolvedTheme}
          busyTransient={busyTransient}
          showMetricsSidebar={viewSettings.showMetricsSidebar}
          popCycles={viewSettings.popCycles}
          circuitName={circuit?.meta?.name || exId}
          transientCfg={transientCfg}
          acOpts={acOpts}
          vsourceIds={vsourceIds}
          bodeNodeOptions={bodeNodeOptions}
          hasControlLoop={hasControlLoop}
          circuit={circuit}
          overrides={overrides}
          compDesignerOpen={compDesignerOpen}
          onCompDesignerOpenChange={(nextOpen) => {
            setCompDesignerOpen(nextOpen);
            if (nextOpen && dockH < 430) setDockH(430);
          }}
          onApplyCompensator={handleApplyCompensator}
          onInsertBodeKit={() => {
            if (!circuit) return;
            const { circuit: nextCir, acId } = insertLoopBodeKit(circuit);
            const nextAc = { ...acOpts, mode: "loop_gain" as AcMode, sourceId: acId };
            setAcOpts(nextAc);
            commitCircuitEdit(nextCir);
            void apiAc(nextCir, overrides, nextAc).then((a) => setAc(a)).catch(() => {});
            setGuideHint(`已串联物理 AC 扰动源 (${acId}) 与双端 Bode 探针，已切换至 Middlebrook T(s) 环路扫频`);
            window.setTimeout(() => setGuideHint(null), 4500);
          }}
          onOpenStepTest={() => {
            setSweepInitMode("step");
            setShowSweep(true);
          }}
          onAskGuide={askWorkbenchGuide}
          onToggleOpen={() => setDockOpen((v) => !v)}
          onResize={setDockH}
          onTabChange={(t) => {
            setDockTab(t);
            if (t === "stability" && !stability && !busyStability) {
              void runStabilityNow();
            }
          }}
          onRefreshStability={() => void runStabilityNow()}
          onScopeSourceChange={setScopeSource}
          onToggleTrace={handleToggleTrace}
          onRemoveTrace={handleRemoveTrace}
          onCycleTracePane={handleCycleTracePane}
          onAddMathTrace={handleAddMathTrace}
          onSplitAllPanes={handleSplitAllPanes}
          onMergeAllPanes={handleMergeAllPanes}
          onAddPane={handleAddPane}
          onTransientCfgChange={setTransientCfg}
          onRunTransient={(cfg) => void runTransientNow(cfg)}
          onAcOptsChange={setAcOpts}
          onRunAc={(opts) => void runAcOnly(opts)}
        />
        )}
      </main>

      <DesignWizardDialog
        open={showDesignWizard}
        initialTab={designInitTab}
        circuit={circuit}
        overrides={overrides}
        onLoadCircuit={handleLoadCircuit}
        onClose={() => setShowDesignWizard(false)}
      />

      <SweepDialog
        open={showSweep}
        initialMode={sweepInitMode}
        circuit={circuit}
        overrides={overrides}
        themeKey={resolvedTheme}
        onApplyCircuit={(optCir) => {
          if (circuit) setUndoStack((s) => [...s.slice(-29), circuit]);
          setCircuit(optCir);
          setOverrides({});
          void apiCanvasSync(optCir).catch(() => {});
          void runFullRest(optCir, {}, acOpts, collectExtraProbes(traces));
        }}
        onClose={() => setShowSweep(false)}
      />

      <ImportDialog
        open={showImport}
        onClose={() => setShowImport(false)}
        onLoadCircuit={handleLoadCircuit}
        onAppendElements={handleAppendElements}
        onImportFailed={() => {
          setPop(null);
          setAc(null);
          setStability(null);
          setTransient(null);
        }}
      />

      <JsonEditorDialog
        open={showJson}
        circuit={circuit}
        onClose={() => setShowJson(false)}
        onApply={handleLoadCircuit}
      />

      <ModalDialog
        open={showNewModal}
        onClose={() => setShowNewModal(false)}
        title="新建 / 打开工程"
        subtitle="从模板起步、加载本地工程库，或打开 Agent 用自然语言实时搭建"
      >
        <div className="param-list">
          <label className="field">
            <span>原理图名称</span>
            <input
              type="text"
              className="input"
              value={newName}
              onChange={(e) => {
                setNewName(e.target.value);
                setNewOverwriteConfirmed(false);
                setNewProjectErr(null);
              }}
              placeholder="例如 buck-24v-to-12v"
            />
          </label>
          {savedProjects.some((p) => p.name === (newName.trim() || "new-schematic")) && (
            <div className="dup-warn-box">
              <div>
                已存在同名工程「{newName.trim() || "new-schematic"}」，不会自动覆盖。
              </div>
              <label style={{ display: "inline-flex", alignItems: "center", gap: 6, marginTop: 4, cursor: "pointer" }}>
                <input
                  type="checkbox"
                  checked={newOverwriteConfirmed}
                  onChange={(e) => {
                    setNewOverwriteConfirmed(e.target.checked);
                    setNewProjectErr(null);
                  }}
                />
                <span>确认覆盖已有同名工程</span>
              </label>
            </div>
          )}
          {newProjectErr && <div className="c3" style={{ fontSize: 12 }}>{newProjectErr}</div>}
          <div className="tpl-grid">
            {[
              { id: "blank", title: "空白电路", desc: "最简电源+分压骨架，适合从零搭建" },
              { id: "buck_ol", title: "Buck 模板 (12V→5V)", desc: "含电感 DCR 与电容 ESR 的骨架" },
              { id: "boost_ol", title: "Boost 模板 (12V→24V)", desc: "升压拓扑，含电感/二极管/输出电容" },
            ].map((t) => (
              <button
                key={t.id}
                type="button"
                className={`tpl-card ${newTpl === t.id ? "active" : ""}`}
                onClick={() => setNewTpl(t.id as "blank" | "buck_ol" | "boost_ol")}
              >
                <strong>{t.title}</strong>
                <span className="muted">{t.desc}</span>
              </button>
            ))}
          </div>
          <div className="row" style={{ justifyContent: "flex-end", marginTop: 6 }}>
            <button type="button" className="btn" onClick={() => setShowNewModal(false)}>
              取消
            </button>
            <button type="button" className="btn primary" onClick={handleCreateNewSchematic}>
              创建并打开
            </button>
          </div>

          {savedProjects.length > 0 && (
            <div className="el-section">
              <div className="section-label">本地工程库 ({savedProjects.length})</div>
              <div className="param-list">
                {savedProjects.map((p) => (
                  <div key={p.id} className="param-card row" style={{ padding: "6px 9px" }}>
                    <div>
                      <strong style={{ fontSize: 12 }}>{p.name}</strong>
                      <div className="muted">
                        {p.circuit.elements.length} 元件 ·{" "}
                        {new Date(p.updatedAt).toLocaleString()}
                      </div>
                    </div>
                    <div className="btn-group">
                      <button
                        type="button"
                        className="btn btn-xs primary"
                        onClick={() => {
                          if (circuit) setUndoStack((s) => [...s.slice(-29), circuit]);
                          activateCircuit("__custom__", p.circuit);
                          setShowNewModal(false);
                        }}
                      >
                        <FolderOpen size={11} /> 打开
                      </button>
                      <button
                        type="button"
                        className="icon-btn danger"
                        onClick={() => {
                          void deleteProject(p.id)
                            .then((list) => setSavedProjects(list))
                            .catch((errObj) =>
                              setErr(errObj instanceof Error ? errObj.message : String(errObj))
                            );
                        }}
                        aria-label={`删除工程 ${p.name}`}
                      >
                        <Trash2 size={12} />
                      </button>
                    </div>
                  </div>
                ))}
              </div>
            </div>
          )}
        </div>
      </ModalDialog>

      <ModalDialog
        open={showSettings}
        onClose={() => setShowSettings(false)}
        title="原理图与波形显示设置"
        subtitle="自由开关各类覆盖框、缩略图与指标栏，保持画面简洁透明"
      >
        <div className="settings-list">
          <div className="setting-row">
            <div>
              <strong>POP 稳态显示周期数</strong>
              <div className="muted">设置 POP 示波器平铺展示的稳态开关周期数（默认 5 个，范围 1–20）</div>
            </div>
            <input
              type="number"
              min={1}
              max={20}
              step={1}
              className="input-sm numeric"
              style={{ width: 68 }}
              aria-label="POP 稳态显示周期数"
              value={viewSettings.popCycles}
              onChange={(e) => {
                const v = Math.max(1, Math.min(20, Math.round(Number(e.target.value) || 1)));
                try {
                  localStorage.setItem("velopwl.popCycles", String(v));
                } catch {
                  // ignore
                }
                setViewSettings((s) => ({ ...s, popCycles: v }));
              }}
            />
          </div>
          <label className="setting-row">
            <div>
              <strong>纯电路符号模式（推荐 · 无黑盒卡片）</strong>
              <div className="muted">关闭厚重矩形外框，直接在画布上渲染矢量电路符号</div>
            </div>
            <input
              type="checkbox"
              checked={viewSettings.cleanSchematic}
              onChange={(e) =>
                setViewSettings((s) => ({ ...s, cleanSchematic: e.target.checked }))
              }
            />
          </label>
          <label className="setting-row">
            <div>
              <strong>显示缩略图 MiniMap</strong>
              <div className="muted">默认关闭，避免在角落出现遮挡元件的暗色小方块</div>
            </div>
            <input
              type="checkbox"
              checked={viewSettings.showMinimap}
              onChange={(e) =>
                setViewSettings((s) => ({ ...s, showMinimap: e.target.checked }))
              }
            />
          </label>
          <label className="setting-row">
            <div>
              <strong>显示原理图 ~AC 激励点与 BODE 探针标注</strong>
              <div className="muted">直接在电路图上标出小信号 AC 注入位置与 Bode 观测节点</div>
            </div>
            <input
              type="checkbox"
              checked={viewSettings.showAcMarkers}
              onChange={(e) =>
                setViewSettings((s) => ({ ...s, showAcMarkers: e.target.checked }))
              }
            />
          </label>
          <label className="setting-row">
            <div>
              <strong>显示元件探针读数气泡</strong>
              <div className="muted">在电感/输出电容上方显示 Vout / IL 实时摘要标签</div>
            </div>
            <input
              type="checkbox"
              checked={viewSettings.showProbeBadges}
              onChange={(e) =>
                setViewSettings((s) => ({ ...s, showProbeBadges: e.target.checked }))
              }
            />
          </label>
          <label className="setting-row">
            <div>
              <strong>显示画布功率/控制图例</strong>
              <div className="muted">在画布右上角显示颜色图例与重置布局按钮</div>
            </div>
            <input
              type="checkbox"
              checked={viewSettings.showLegend}
              onChange={(e) =>
                setViewSettings((s) => ({ ...s, showLegend: e.target.checked }))
              }
            />
          </label>
          <label className="setting-row">
            <div>
              <strong>显示波形/波特图右侧指标侧栏</strong>
              <div className="muted">关闭后波形与波特图将铺满整个底部 Dock 宽度</div>
            </div>
            <input
              type="checkbox"
              checked={viewSettings.showMetricsSidebar}
              onChange={(e) =>
                setViewSettings((s) => ({ ...s, showMetricsSidebar: e.target.checked }))
              }
            />
          </label>
        </div>
      </ModalDialog>

      <PluginManagerDialog
        open={showPlugins}
        onClose={() => setShowPlugins(false)}
        circuit={circuit}
        metrics={pop?.metrics}
        stability={stability}
        onLoadCircuit={(ir) => {
          setActiveProjectId(null);
          activateCircuit("__custom__", ir);
        }}
        onCircuitMutated={() => {
          void run();
        }}
        onTriggerRun={(mode) => {
          if (!circuit) return;
          if (mode === "transient") {
            setScopeSource("transient");
            setDockTab("scope");
            void runTransientNow(transientCfg, collectExtraProbes(traces));
          } else {
            void run();
          }
        }}
        onPluginCountChange={setPluginCount}
      />

      <ShortcutsDialog
        open={showShortcuts}
        onClose={() => setShowShortcuts(false)}
      />

      <UpdateDialog
        open={showUpdate}
        onClose={() => setShowUpdate(false)}
        initialInfo={updateInfo}
        onInfoUpdated={setUpdateInfo}
      />
    </div>
  );
}
