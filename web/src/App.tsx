import { useEffect, useMemo, useRef, useState } from "react";
import { ReactFlow, Background, Controls } from "@xyflow/react";
import "@xyflow/react/dist/style.css";
import uPlot from "uplot";
import "uplot/dist/uPlot.min.css";
import { applyTheme, readTheme, watchSystemTheme, type ThemeMode } from "./theme";
import { apiAc, apiPop, getExamples } from "./api";

function UplotView({ data, height = 190 }: { data: any[] | null; height?: number }) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!ref.current || !data) return;
    const u = new uPlot(
      (() => { const cs = getComputedStyle(document.documentElement); const c1 = cs.getPropertyValue("--ch1").trim() || "#facc15"; const c2 = cs.getPropertyValue("--ch2").trim() || "#22d3ee"; return { width: ref.current!.clientWidth || 800, height, legend: { show: false }, scales: { x: { time: false } }, axes: [{ stroke: cs.getPropertyValue("--muted").trim() || "#888" }, { stroke: cs.getPropertyValue("--muted").trim() || "#888" }], series: [{}, ...data.slice(1).map((_, i) => ({ stroke: i === 0 ? c1 : c2, width: 1.5 }))] }; })() as any,
      data as any, ref.current);
    return () => u.destroy();
  }, [data, height]);
  return <div ref={ref} style={{ width: "100%", height }} />;
}

export default function App() {
  const [theme, setTheme] = useState<ThemeMode>(readTheme());
  const [examples, setExamples] = useState<any[]>([]);
  const [exIdx, setExIdx] = useState(0);
  const [circuit, setCircuit] = useState<any>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [tool, setTool] = useState<"select" | "probe">("select");
  const [dockOpen, setDockOpen] = useState(true);
  const [dockH, setDockH] = useState(330);
  const [tab, setTab] = useState<"scope" | "bode">("scope");
  const [pop, setPop] = useState<any>(null);
  const [ac, setAc] = useState<any>(null);
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const [showSweep, setShowSweep] = useState(false);
  const [sweepOut, setSweepOut] = useState<any>(null);
  const [showImport, setShowImport] = useState(false);

  useEffect(() => {
    applyTheme(theme);
    return watchSystemTheme(theme, () => applyTheme(theme));
  }, [theme]);
  useEffect(() => { getExamples().then((e) => { setExamples(e); if (e[0]) setCircuit(e[0].circuit); }).catch((e) => setErr(String(e))); }, []);
  useEffect(() => {
    const h = (ev: KeyboardEvent) => {
      if (ev.key === "v" || ev.key === "V") setTool("select");
      if (ev.key === "p" || ev.key === "P") setTool("probe");
      if (ev.key === "r" || ev.key === "R") void run();
      if (ev.key === "Escape") { setSelected(null); setShowSweep(false); setShowImport(false); }
    };
    window.addEventListener("keydown", h);
    return () => window.removeEventListener("keydown", h);
  });

  const nodes = useMemo(() => {
    if (!circuit) return [] as any[];
    const els = circuit.elements ?? [];
    return els.map((e: any, i: number) => ({
      id: e.id, position: { x: 70 + (i % 4) * 235, y: 70 + Math.floor(i / 4) * 130 },
      data: { label: e.id + " · " + e.kind }, className: "node " + (selected === e.id ? "selected" : "")
    })) as any[];
  }, [circuit, selected]);
  const edges = useMemo(() => {
    if (!circuit) return [] as any[];
    const ids = (circuit.elements ?? []).map((e: any) => e.id);
    return ids.slice(0, -1).map((id: string, i: number) => ({ id: "e" + i, source: id, target: ids[i + 1] })) as any[];
  }, [circuit]);

  async function run() {
    if (!circuit) return;
    setBusy(true); setErr(null);
    try { const p = await apiPop(circuit); setPop(p); const a = await apiAc(circuit); setAc(a); }
    catch (e: any) { setErr(String(e)); }
    setBusy(false);
  }
  const waveData = useMemo(() => {
    const w = pop?.waveform; if (!w?.t) return null;
    return [w.t.map((x: number) => x * 1e6), w.vout, w.il] as any[];
  }, [pop]);
  const bodeData = useMemo(() => {
    if (!ac?.points?.length) return null;
    return [ac.points.map((p: any) => Math.log10(p.freqHz)), ac.points.map((p: any) => p.magDb)] as any[];
  }, [ac]);

  return (
    <div>
      <header className="topbar">
        <span className="brand">◉ VeloPWL</span>
        <select className="btn" value={exIdx} onChange={(e) => { const i = Number(e.target.value); setExIdx(i); setCircuit(examples[i]?.circuit ?? null); setPop(null); setAc(null); }}>
          {examples.map((e, i) => <option key={e.id} value={i}>{e.id}</option>)}
        </select>
        <div className="spacer" />
        <div className="seg" role="tablist" aria-label="tool mode">
          <button className={tool === "select" ? "active" : ""} onClick={() => setTool("select")}>选择 V</button>
          <button className={tool === "probe" ? "active" : ""} onClick={() => setTool("probe")}>探针 P</button>
        </div>
        <button className="btn primary" onClick={() => void run()} disabled={busy}>{busy ? "运行中…" : "运行 R"}</button>
        <div className="spacer" />
        <span className={"status-badge " + (pop?.converged ? "ok" : "")}>{pop?.metrics?.mode ?? "—"}</span>
        <span className="numeric muted">{pop ? pop.metrics.vout_avg.toFixed(4) + " V" : ""}</span>
        <button className="btn" onClick={() => setShowSweep(true)}>参数扫描</button>
        <button className="btn" onClick={() => setShowImport(true)}>导入模型</button>
        <div className="seg" aria-label="theme">
          {(["system", "light", "dark"] as ThemeMode[]).map((m) => (
            <button key={m} className={theme === m ? "active" : ""} onClick={() => setTheme(m)}>{m === "system" ? "System" : m === "light" ? "Light" : "Dark"}</button>
          ))}
        </div>
      </header>
      <main className="main">
        <div className="canvas-wrap">
          <ReactFlow nodes={nodes} edges={edges} fitView onNodeClick={(_: any, n: any) => setSelected(n.id)} onPaneClick={() => setSelected(null)}>
            <Background gap={24} size={1} color="var(--dot)" />
            <Controls />
          </ReactFlow>
        </div>
        {selected && (
          <div className="popover">
            <div className="row"><b>{selected}</b><button className="btn" onClick={() => setSelected(null)}>×</button></div>
            <div className="muted">就地参数 Popover · 数值 scrub / 快速重置</div>
            <div className="row"><span>参数</span><span className="numeric">{(circuit?.parameters ?? {}) ? Object.keys(circuit.parameters).length + " params" : ""}</span></div>
          </div>
        )}
        {showSweep && (
          <div className="panel">
            <div className="row"><b>参数扫描 Sweep</b><button className="btn" onClick={() => setShowSweep(false)}>×</button></div>
            <div className="muted">POST /api/sweep · rayon 并行 · 严格保序</div>
            <pre style={{ fontSize: 11 }}>{sweepOut ? JSON.stringify(sweepOut.results?.map((r: any) => [r.value, r.mode, r.voutAvg]), null, 1) : "点击运行示例：Rload [5,10,20,50]"}</pre>
            <button className="btn primary" onClick={async () => { if (!circuit) return; setSweepOut(await (await fetch("/api/sweep", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ circuit, param: "Rload", values: [5, 10, 20, 50], analysis: "pop" }) })).json()); }}>运行并列扫描</button>
          </div>
        )}
        {showImport && (
          <div className="panel">
            <div className="row"><b>SPICE / Datasheet 模型导入</b><button className="btn" onClick={() => setShowImport(false)}>×</button></div>
            <div className="muted">POST /api/import · mode: spice | datasheet · IMP-E001 加密拦截保留</div>
            <textarea rows={4} style={{ width: "100%" }} defaultValue={".param Vin=12\nV1 vin 0 DC $Vin"} />
          </div>
        )}
        {err && <div className="panel"><span style={{ color: "var(--ch3)" }}>{err}</span></div>}
        <section className="dock" style={{ height: dockOpen ? dockH : 34 }}>
          <div className="dock-handle" onMouseDown={(e) => { const y0 = e.clientY; const h0 = dockH; const mm = (ev: MouseEvent) => setDockH(Math.max(120, Math.min(600, h0 + y0 - ev.clientY))); const mu = () => { window.removeEventListener("mousemove", mm); window.removeEventListener("mouseup", mu); }; window.addEventListener("mousemove", mm); window.addEventListener("mouseup", mu); }} />
          <div className="dock-head">
            <b>Dock</b>
            <div className="seg">
              <button className={tab === "scope" ? "active" : ""} onClick={() => setTab("scope")}>示波器（POP / 瞬态）</button>
              <button className={tab === "bode" ? "active" : ""} onClick={() => setTab("bode")}>波特图（AC）</button>
            </div>
            <span className="spacer" />
            {pop?.metrics && <span className="numeric muted">vout {pop.metrics.vout_avg?.toFixed(4)} V · ripple {(pop.metrics.vout_ripple_pp * 1000).toFixed(3)} mV</span>}
            <button className="btn" onClick={() => setDockOpen(!dockOpen)}>{dockOpen ? "折叠" : "展开"}</button>
          </div>
          <div className="dock-body">
            <div className="dock-pane">{tab === "scope" ? (waveData ? <UplotView data={waveData} /> : <div className="get-started muted">点击 运行 R · POST /api/pop + /api/ac</div>) : (bodeData ? <UplotView data={bodeData} /> : <div className="get-started muted">点击 运行 R · 波特图</div>)}</div>
            {tab === "bode" && <div className="dock-pane">{ac?.points ? <span className="numeric">fc={ac.fcHz?.toFixed(0)} Hz · PM={ac.phaseMarginDeg?.toFixed(1)}° · GM={ac.gainMarginDb ?? "—"} dB · f0={ac.resonantPeakHz?.toFixed(0)} Hz</span> : null}</div>}
          </div>
        </section>
      </main>
    </div>
  );
}
