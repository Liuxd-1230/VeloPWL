import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Bot,
  Braces,
  CloudDownload,
  Crosshair,
  Download,
  FileCode2,
  FilePlus2,
  FileText,
  FolderOpen,
  ImageDown,
  Moon,
  MoreHorizontal,
  MousePointer2,
  PanelLeft,
  Play,
  Redo2,
  Save,
  Settings2,
  SlidersHorizontal,
  Sun,
  SunMoon,
  Trash2,
  Undo2,
  Wand2,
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
import { AgentPanel } from "./components/AgentPanel";
import { ComponentPalette } from "./components/ComponentPalette";
import { DesignWizardDialog, type DesignDialogTab } from "./components/DesignWizardDialog";
import { ImportDialog } from "./components/ImportDialog";
import { InspectorPanel } from "./components/InspectorPanel";
import { JsonEditorDialog } from "./components/JsonEditorDialog";
import { ModalDialog } from "./components/ModalDialog";
import { SchematicCanvas } from "./components/SchematicCanvas";
import { SweepDialog, type AnalysisDialogMode } from "./components/SweepDialog";
import { UpdateDialog } from "./components/UpdateDialog";
import { WaveformDock } from "./components/WaveformDock";
import { exportSchematicSvg } from "./lib/exportSvg";
import { deleteLocalProject, listLocalProjects, saveLocalProject, type SavedProject } from "./lib/projects";
import {
  alignElementsInCircuit,
  connectElementPins,
  createElementInCircuit,
  createTemplateSchematic,
  deleteElementFromCircuit,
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
  const [showUpdate, setShowUpdate] = useState(false);
  const [updateInfo, setUpdateInfo] = useState<RemoteUpdateInfo | null>(null);
  const [showNewModal, setShowNewModal] = useState(false);
  const [showMoreMenu, setShowMoreMenu] = useState(false);
  const [compDesignerOpen, setCompDesignerOpen] = useState(false);
  const [savedProjects, setSavedProjects] = useState<SavedProject[]>(() => listLocalProjects());
  const [savedMacros, setSavedMacros] = useState<SavedSubcircuitMacro[]>(() =>
    listSubcircuitLibrary()
  );
  const [newTpl, setNewTpl] = useState<"blank" | "buck_ol" | "boost_ol">("buck_ol");
  const [newName, setNewName] = useState("my-converter");
  const [rightPane, setRightPane] = useState<"inspector" | "agent">("inspector");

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
      (msg) => setErr(msg),
      (syncEv) => {
        if (syncEv.circuit) {
          setCircuit(syncEv.circuit);
          setExId("__custom__");
          const trDef = defaultTracesFor(syncEv.circuit);
          setTraces(trDef.traces);
          setPaneCount(trDef.paneCount);
        }
        if (syncEv.simulation?.pop) setPop(syncEv.simulation.pop);
        if (syncEv.simulation?.ac) setAc(syncEv.simulation.ac);
        if (syncEv.simulation?.transient) setTransient(syncEv.simulation.transient);
        if (syncEv.simulation?.stability) setStability(syncEv.simulation.stability);
        setErr(null);
      }
    );
    wsRef.current = client;
    return () => {
      client.dispose();
      wsRef.current = null;
    };
  }, []);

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
        setErr(String(e?.message ?? e));
      } finally {
        setBusy(false);
      }
    },
    []
  );

  // Load built-in examples ONCE on mount (fixes bug where changing acOpts reset the selected example!)
  useEffect(() => {
    let active = true;
    getExamples()
      .then((list) => {
        if (!active) return;
        setExamples(list);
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
  }, [runFullRest]);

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
      if (ev.key === "v" || ev.key === "V") setTool("select");
      if (ev.key === "p" || ev.key === "P") setTool("probe");
      if ((ev.key === "r" || ev.key === "R") && !selectedId) run();
      if (ev.key === "Escape") setSelectedId(null);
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
      setCircuit({ ...circuit, layout });
    },
    [circuit]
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

  const handleWireOffsetChange = useCallback(
    (edgeId: string, nextOffset: number) => {
      setCircuit((prev) => (prev ? updateWireOffsetInCircuit(prev, edgeId, nextOffset) : prev));
    },
    []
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

  const handleCreateNewSchematic = () => {
    const cir = createTemplateSchematic(newTpl, newName.trim() || "new-schematic");
    if (circuit) setUndoStack((s) => [...s.slice(-29), circuit]);
    activateCircuit("__custom__", cir);
    setShowNewModal(false);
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

  const handleSaveToLocalProjects = () => {
    if (!circuit) return;
    const projName = circuit.meta?.name || exId || `project-${Date.now()}`;
    setSavedProjects(saveLocalProject(projName, circuit));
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

  const vsourceIds = useMemo(
    () => (circuit?.elements ?? []).filter((e) => e.kind === "vsource").map((e) => e.id),
    [circuit]
  );

  const bodeNodeOptions = useMemo(() => {
    if (!circuit) return [];
    const gnd = circuit.ground || "gnd";
    return circuit.nodes.filter((n) => n !== gnd);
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

        <select
          className="btn select-example"
          aria-label="选择示例电路"
          value={exId}
          onChange={(e) => handleSelectExample(e.target.value)}
        >
          {examples.map((e) => (
            <option key={e.id} value={e.id}>
              {e.name || e.id}
            </option>
          ))}
          {exId === "__custom__" && (
            <option value="__custom__">{circuit?.meta?.name || "自定义电路"}</option>
          )}
        </select>

        <button
          type="button"
          className="btn"
          onClick={() => setShowNewModal(true)}
          title="新建空白或模板原理图"
        >
          <FilePlus2 size={13} /> 新建
        </button>

        <button
          type="button"
          className={`btn ${viewSettings.showPalette ? "primary" : ""}`}
          onClick={() =>
            setViewSettings((s) => ({ ...s, showPalette: !s.showPalette }))
          }
          title="展开/收起左侧元件库（放置新器件）"
        >
          <PanelLeft size={13} /> 器件库
        </button>

        <div className="seg" role="tablist" aria-label="画布工具模式">
          <button
            type="button"
            className={tool === "select" ? "active" : ""}
            onClick={() => setTool("select")}
            title="选择、拖拽与编辑元件 (V)"
          >
            <MousePointer2 size={13} /> 选择 V
          </button>
          <button
            type="button"
            className={tool === "probe" ? "active" : ""}
            onClick={() => setTool("probe")}
            title="探针模式：点连线测电压、点器件测电流、点控制块测信号 (P)"
          >
            <Crosshair size={13} /> 探针 P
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
            <option value="auto">自动 (线V/件I)</option>
            <option value="voltage">仅电压 V</option>
            <option value="current">仅电流 I</option>
          </select>
        )}

        <button
          type="button"
          className="btn primary"
          onClick={run}
          disabled={busy || !circuit}
          title="执行 POP 周期稳态 + AC 直接扫频 (R)"
        >
          <Play size={13} /> {busy ? "仿真中…" : "运行 R"}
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

        <div className="spacer" />

        <div className="status-strip">
          {pop?.metrics && (
            <span className="numeric status-readout">
              <span className={pop.metrics.mode === "CCM" ? "c4" : "c1"}>{pop.metrics.mode}</span>
              {" · "}
              <b>{pop.metrics.vout_avg.toFixed(3)} V</b>
            </span>
          )}
          {stability && (
            <button
              type="button"
              className={`stab-inline-pill ${stability.overall_health}`}
              onClick={() => {
                setDockTab("stability");
                if (!dockOpen) setDockOpen(true);
              }}
              title="点击查看完整稳定性分析（Floquet / 阻尼 / 次谐波 / 多跳 / AC 裕度）"
            >
              {stability.overall_health === "HEALTHY"
                ? "稳定"
                : stability.overall_health === "MARGINAL"
                  ? "裕度偏低"
                  : "失稳风险"}
            </button>
          )}
        </div>

        <div className="btn-group">
          {updateInfo?.updateAvailable && (
            <button
              type="button"
              className="btn primary"
              onClick={() => setShowUpdate(true)}
              title={`发现远端新版本 v${updateInfo.latestVersion}，点击查看更新日志并一键升级`}
            >
              <CloudDownload size={13} /> 升级 v{updateInfo.latestVersion}
            </button>
          )}

          <button
            type="button"
            className="btn"
            onClick={() => {
              setDesignInitTab("wizard");
              setShowDesignWizard(true);
            }}
            title="一键电源设计向导（输规格自动综合闭环电路 + 签核）与工程评审报告导出"
          >
            <Wand2 size={13} /> 设计向导
          </button>

          <button
            type="button"
            className={`btn ${rightPane === "agent" ? "primary" : ""}`}
            onClick={() => setRightPane((p) => (p === "agent" ? "inspector" : "agent"))}
            title="切换右侧面板到实时 AI Agent（支持直接绘电路、加端口与运行仿真）"
          >
            <Bot size={13} /> Agent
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
              type="button"
              className={`icon-btn ${showMoreMenu ? "active" : ""}`}
              onClick={() => setShowMoreMenu((v) => !v)}
              title="更多工具（参数扫描 / 导入网表 / JSON / 显示设置）"
              aria-label="更多工具"
            >
              <MoreHorizontal size={15} />
            </button>
            {showMoreMenu && (
              <div className="more-menu" onMouseLeave={() => setShowMoreMenu(false)}>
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
                  <CloudDownload size={13} /> 远程更新 (v{updateInfo?.currentVersion ?? "0.2.2"})
                </button>
                {lastLatencyMs !== null && (
                  <div className="more-menu-foot muted numeric">
                    上次求解 {lastLatencyMs.toFixed(1)} ms
                  </div>
                )}
              </div>
            )}
          </div>
        </div>
      </header>

      <main className="workspace">
        <div
          className="stage-area"
          style={{ paddingBottom: dockOpen ? dockH : 38 }}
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
              onGroupSubcircuit={handleGroupSubcircuit}
              onToggleSubcircuit={handleToggleSubcircuit}
              onUngroupSubcircuit={handleUngroupSubcircuit}
              onSaveSubcircuitMacro={handleSaveSubcircuitMacro}
              onAlignElements={handleAlignElements}
            />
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
              onClose={() => setRightPane("inspector")}
            />
          )}
        </div>

        <WaveformDock
          open={dockOpen}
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
          onOpenStepTest={() => {
            setSweepInitMode("step");
            setShowSweep(true);
          }}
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
              onChange={(e) => setNewName(e.target.value)}
              placeholder="例如 buck-24v-to-12v"
            />
          </label>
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
                        onClick={() => setSavedProjects(deleteLocalProject(p.id))}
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

      <UpdateDialog
        open={showUpdate}
        onClose={() => setShowUpdate(false)}
        initialInfo={updateInfo}
        onInfoUpdated={setUpdateInfo}
      />
    </div>
  );
}
