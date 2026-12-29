import { useCallback, useEffect, useRef, useState } from "react";
import {
  Braces,
  Crosshair,
  Download,
  MousePointer2,
  Play,
  SlidersHorizontal,
} from "lucide-react";
import { apiAc, apiPop, apiTransient, apiValidate, getExamples } from "./api";
import { ImportDialog } from "./components/ImportDialog";
import { InspectorPanel } from "./components/InspectorPanel";
import { JsonEditorDialog } from "./components/JsonEditorDialog";
import { SchematicCanvas } from "./components/SchematicCanvas";
import { SweepDialog } from "./components/SweepDialog";
import { WaveformDock } from "./components/WaveformDock";
import { SimWsClient, type WsStatus } from "./lib/ws";
import { applyTheme, effectiveTheme, readTheme, watchSystemTheme, type ThemeMode } from "./theme";
import type {
  AcResponse,
  CircuitElement,
  CircuitIR,
  Diagnostic,
  ExampleEntry,
  PopResponse,
  ProbeChannel,
  TransientResponse,
} from "./types";

export default function App() {
  const [theme, setTheme] = useState<ThemeMode>(readTheme());
  const [resolvedTheme, setResolvedTheme] = useState<"light" | "dark">(() =>
    effectiveTheme(readTheme())
  );

  const [examples, setExamples] = useState<ExampleEntry[]>([]);
  const [exId, setExId] = useState<string>("");
  const [circuit, setCircuit] = useState<CircuitIR | null>(null);
  const [overrides, setOverrides] = useState<Record<string, number>>({});
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [tool, setTool] = useState<"select" | "probe">("select");

  const [dockOpen, setDockOpen] = useState(true);
  const [dockH, setDockH] = useState(295);
  const [dockTab, setDockTab] = useState<"scope" | "bode">("scope");
  const [scopeSource, setScopeSource] = useState<"pop" | "transient">("pop");
  const [activeChannels, setActiveChannels] = useState<Set<ProbeChannel>>(
    () => new Set<ProbeChannel>(["vout", "il"])
  );

  const [pop, setPop] = useState<PopResponse | null>(null);
  const [transient, setTransient] = useState<TransientResponse | null>(null);
  const [ac, setAc] = useState<AcResponse | null>(null);
  const [acOpts, setAcOpts] = useState({ fStart: 10, fStop: 50000, pointsPerDecade: 60 });
  const [diagnostics, setDiagnostics] = useState<Diagnostic[]>([]);

  const [busy, setBusy] = useState(false);
  const [busyTransient, setBusyTransient] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const [lastLatencyMs, setLastLatencyMs] = useState<number | null>(null);

  const [liveWs, setLiveWs] = useState(true);
  const [wsStatus, setWsStatus] = useState<WsStatus>("connecting");
  const wsRef = useRef<SimWsClient | null>(null);

  const [showSweep, setShowSweep] = useState(false);
  const [showImport, setShowImport] = useState(false);
  const [showJson, setShowJson] = useState(false);

  // Theme lifecycle
  useEffect(() => {
    applyTheme(theme);
    setResolvedTheme(effectiveTheme(theme));
    return watchSystemTheme(theme, () => {
      applyTheme(theme);
      setResolvedTheme(effectiveTheme(theme));
    });
  }, [theme]);

  // Persistent WebSocket connection for sub-millisecond live tuning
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
      (msg) => setErr(msg)
    );
    wsRef.current = client;
    return () => {
      client.dispose();
      wsRef.current = null;
    };
  }, []);

  const runFullRest = useCallback(
    async (cir: CircuitIR, ov: Record<string, number>, customAc = acOpts) => {
      setBusy(true);
      setErr(null);
      const t0 = performance.now();
      try {
        const [p, a] = await Promise.all([apiPop(cir, ov), apiAc(cir, ov, customAc)]);
        setPop(p);
        setAc(a);
        setDiagnostics([...(p.diagnostics ?? []), ...(a.diagnostics ?? [])]);
        setLastLatencyMs(performance.now() - t0);
      } catch (e: any) {
        setErr(String(e?.message ?? e));
      } finally {
        setBusy(false);
      }
    },
    [acOpts]
  );

  // Load built-in examples on mount and auto-run first example
  useEffect(() => {
    let active = true;
    getExamples()
      .then((list) => {
        if (!active) return;
        setExamples(list);
        if (list[0]) {
          setExId(list[0].id);
          setCircuit(list[0].circuit);
          void runFullRest(list[0].circuit, {});
        }
      })
      .catch((e) => {
        if (active) setErr(String(e?.message ?? e));
      });
    return () => {
      active = false;
    };
  }, [runFullRest]);

  const run = useCallback(() => {
    if (!circuit) return;
    setTransient(null);
    void runFullRest(circuit, overrides, acOpts);
  }, [circuit, overrides, acOpts, runFullRest]);

  const runAcOnly = useCallback(async () => {
    if (!circuit) return;
    setBusy(true);
    setErr(null);
    try {
      const a = await apiAc(circuit, overrides, acOpts);
      setAc(a);
    } catch (e: any) {
      setErr(String(e?.message ?? e));
    } finally {
      setBusy(false);
    }
  }, [circuit, overrides, acOpts]);

  const runTransientNow = useCallback(async () => {
    if (!circuit) return;
    setBusyTransient(true);
    setErr(null);
    try {
      const tr = await apiTransient(circuit, overrides, 2400);
      setTransient(tr);
      setScopeSource("transient");
    } catch (e: any) {
      setErr(String(e?.message ?? e));
    } finally {
      setBusyTransient(false);
    }
  }, [circuit, overrides]);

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

  // Keyboard shortcuts (guarded so typing inside inputs/textareas is never hijacked)
  useEffect(() => {
    const onKey = (ev: KeyboardEvent) => {
      const tag = (ev.target as HTMLElement | null)?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
      if (ev.metaKey || ev.ctrlKey || ev.altKey) return;
      if (ev.key === "v" || ev.key === "V") setTool("select");
      if (ev.key === "p" || ev.key === "P") setTool("probe");
      if (ev.key === "r" || ev.key === "R") run();
      if (ev.key === "Escape") setSelectedId(null);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [run]);

  const triggerLiveSim = useCallback(
    (cir: CircuitIR, nextOv: Record<string, number>) => {
      setTransient(null);
      if (!liveWs) return;
      const sent = wsRef.current?.run(cir, nextOv, true, true);
      if (!sent) {
        void runFullRest(cir, nextOv, acOpts);
      }
    },
    [liveWs, runFullRest, acOpts]
  );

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
      setCircuit(next);
      triggerLiveSim(next, overrides);
    },
    [circuit, overrides, triggerLiveSim]
  );

  const handleSelectExample = (id: string) => {
    const found = examples.find((e) => e.id === id);
    if (!found) return;
    setExId(id);
    setCircuit(found.circuit);
    setOverrides({});
    setSelectedId(null);
    setTransient(null);
    setDiagnostics([]);
    void runFullRest(found.circuit, {});
  };

  const handleLoadCircuit = (next: CircuitIR) => {
    setExId("__custom__");
    setCircuit(next);
    setOverrides({});
    setSelectedId(null);
    setTransient(null);
    setDiagnostics([]);
    void runFullRest(next, {});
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
    setCircuit(next);
    void apiValidate(next).then((v) => setDiagnostics(v.diagnostics ?? []));
  };

  const toggleProbeChannel = useCallback((ch: ProbeChannel) => {
    setActiveChannels((prev) => {
      const next = new Set(prev);
      if (next.has(ch) && next.size > 1) next.delete(ch);
      else next.add(ch);
      return next;
    });
  }, []);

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

        <div className="seg" role="tablist" aria-label="画布工具模式">
          <button
            type="button"
            className={tool === "select" ? "active" : ""}
            onClick={() => setTool("select")}
            title="选择并编辑元件 (V)"
          >
            <MousePointer2 size={13} /> 选择 V
          </button>
          <button
            type="button"
            className={tool === "probe" ? "active" : ""}
            onClick={() => setTool("probe")}
            title="点击电感/输出电容/电源切换示波器探针通道 (P)"
          >
            <Crosshair size={13} /> 探针 P
          </button>
        </div>

        <button
          type="button"
          className="btn primary"
          onClick={run}
          disabled={busy || !circuit}
          title="执行 POP 周期稳态 + AC 直接扫频 (R)"
        >
          <Play size={13} /> {busy ? "仿真中…" : "运行 R"}
        </button>

        <div className="spacer" />

        <div className="status-strip">
          <span
            className={`status-badge ${pop?.converged ? "ok" : pop ? "warn" : ""}`}
            title="当前稳态工作模式"
          >
            {pop?.metrics?.mode ?? "就绪"}
          </span>
          {pop?.metrics && (
            <span className="numeric status-readout">
              Vout <b>{pop.metrics.vout_avg.toFixed(4)} V</b>
            </span>
          )}
          {lastLatencyMs !== null && (
            <span className="numeric muted status-ms">{lastLatencyMs.toFixed(1)} ms</span>
          )}
        </div>

        <div className="btn-group">
          <button type="button" className="btn" onClick={() => setShowSweep(true)}>
            <SlidersHorizontal size={13} /> 参数扫描
          </button>
          <button type="button" className="btn" onClick={() => setShowImport(true)}>
            <Download size={13} /> 导入模型
          </button>
          <button
            type="button"
            className="btn"
            onClick={() => setShowJson(true)}
            title="查看或编辑 CircuitIR JSON"
          >
            <Braces size={13} /> IR JSON
          </button>
        </div>

        <div className="seg seg-theme" role="group" aria-label="外观主题">
          {(["system", "light", "dark"] as ThemeMode[]).map((m) => (
            <button
              key={m}
              type="button"
              className={theme === m ? "active" : ""}
              onClick={() => setTheme(m)}
            >
              {m === "system" ? "System" : m === "light" ? "Light" : "Dark"}
            </button>
          ))}
        </div>
      </header>

      <main className="workspace">
        <div
          className="stage-area"
          style={{ paddingBottom: dockOpen ? dockH : 38 }}
        >
          <div className="canvas-region">
            <SchematicCanvas
              circuit={circuit}
              overrides={overrides}
              selectedId={selectedId}
              toolMode={tool}
              activeChannels={activeChannels}
              metrics={pop?.metrics}
              onSelectElement={setSelectedId}
              onToggleProbeChannel={toggleProbeChannel}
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
            onValidate={() => void validateNow()}
            onSelectElement={setSelectedId}
          />
        </div>

        <WaveformDock
          open={dockOpen}
          height={dockH}
          tab={dockTab}
          scopeSource={scopeSource}
          pop={pop}
          transient={transient}
          ac={ac}
          activeChannels={activeChannels}
          themeKey={resolvedTheme}
          busyTransient={busyTransient}
          acOpts={acOpts}
          onToggleOpen={() => setDockOpen((v) => !v)}
          onResize={setDockH}
          onTabChange={setDockTab}
          onScopeSourceChange={setScopeSource}
          onToggleChannel={toggleProbeChannel}
          onRunTransient={() => void runTransientNow()}
          onAcOptsChange={setAcOpts}
          onRunAc={() => void runAcOnly()}
        />
      </main>

      <SweepDialog
        open={showSweep}
        circuit={circuit}
        themeKey={resolvedTheme}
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
    </div>
  );
}
