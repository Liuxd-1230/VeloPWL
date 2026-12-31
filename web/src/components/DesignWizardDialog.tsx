import { useEffect, useRef, useState } from "react";
import { CheckCircle2, Download, FileText, Printer, Wand2, AlertTriangle } from "lucide-react";
import { apiDesignReport, apiDesignSynthesize, type AnyObj } from "../api";
import { captureSchematicSvgString } from "../lib/exportSvg";
import { formatSI } from "../lib/format";
import type { CircuitIR } from "../types";
import { ModalDialog } from "./ModalDialog";

export type DesignDialogTab = "wizard" | "report";

interface DesignWizardDialogProps {
  open: boolean;
  initialTab?: DesignDialogTab;
  circuit: CircuitIR | null;
  overrides: Record<string, number>;
  onLoadCircuit: (cir: CircuitIR) => boolean;
  onClose: () => void;
}

function downloadTextFile(filename: string, content: string, mime: string) {
  const blob = new Blob([content], { type: mime });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  a.click();
  URL.revokeObjectURL(url);
}

export function DesignWizardDialog({
  open,
  initialTab = "wizard",
  circuit,
  overrides,
  onLoadCircuit,
  onClose,
}: DesignWizardDialogProps) {
  const [tab, setTab] = useState<DesignDialogTab>(initialTab);

  // Spec-to-Circuit Wizard form state
  const [topology, setTopology] = useState<"auto" | "buck" | "boost" | "flyback">("auto");
  const [vin, setVin] = useState(24);
  const [vout, setVout] = useState(5);
  const [iout, setIout] = useState(3);
  const [fswKhz, setFswKhz] = useState(200);
  const [maxRipplePct, setMaxRipplePct] = useState(1.0);
  const [targetPmDeg, setTargetPmDeg] = useState(55);
  const [loadStepPct, setLoadStepPct] = useState(50);
  const [preferredSeries, setPreferredSeries] = useState("");
  const [runMc, setRunMc] = useState(true);

  const [busySynth, setBusySynth] = useState(false);
  const [synthErr, setSynthErr] = useState<string | null>(null);
  const [synthRes, setSynthRes] = useState<AnyObj | null>(null);

  // Engineering Design Report state
  const [busyRep, setBusyRep] = useState(false);
  const [repErr, setRepErr] = useState<string | null>(null);
  const [repRes, setRepRes] = useState<{
    title: string;
    elapsedMs: number;
    markdown: string;
    html: string;
    bom: Array<{ id: string; kind: string; value: string; notes: string }>;
    rcBom: AnyObj | null;
    checks: Array<{ id: string; label: string; target: string; actual: string; passed: boolean }>;
    allPassed: boolean;
  } | null>(null);

  useEffect(() => {
    if (open) {
      setTab(initialTab);
      setSynthErr(null);
      setRepErr(null);
    }
  }, [open, initialTab]);

  const reportRequest = useRef<AbortController | null>(null);
  const synthRequest = useRef<AbortController | null>(null);
  const runReportFor = async (targetCir: CircuitIR | null, ov: Record<string, number>) => {
    if (!targetCir) return;
    reportRequest.current?.abort();
    const request = new AbortController();
    reportRequest.current = request;
    setRepRes(null);
    setBusyRep(true);
    setRepErr(null);
    try {
      const svg = captureSchematicSvgString();
      const doc = await apiDesignReport(targetCir, ov, svg, request.signal);
      if (!request.signal.aborted) setRepRes(doc);
    } catch (e: any) {
      if (!request.signal.aborted) setRepErr(String(e?.message ?? e));
    } finally {
      if (reportRequest.current === request) setBusyRep(false);
    }
  };

  useEffect(() => {
    setRepRes(null);
    if (!open || tab !== "report" || !circuit) return;
    // Capture only after the new schematic has committed its layout.
    const timer = window.setTimeout(() => void runReportFor(circuit, overrides), 180);
    return () => {
      window.clearTimeout(timer);
      reportRequest.current?.abort();
    };
  }, [open, tab, circuit, overrides]);

  useEffect(() => {
    setSynthRes(null);
    setSynthErr(null);
    return () => synthRequest.current?.abort();
  }, [vin, vout, iout, fswKhz, maxRipplePct, targetPmDeg, loadStepPct, topology, preferredSeries, runMc]);

  const handleSynthesize = async () => {
    const request = new AbortController();
    synthRequest.current = request;
    setSynthRes(null);
    setBusySynth(true);
    setSynthErr(null);
    try {
      const res = await apiDesignSynthesize({
        topology,
        vin: Number(vin),
        vout: Number(vout),
        iout: Number(iout),
        fswHz: Number(fswKhz) * 1000,
        maxRipplePct: Number(maxRipplePct),
        targetPmDeg: Number(targetPmDeg),
        loadStepPct: Number(loadStepPct),
        preferredSeries,
        runMonteCarlo: runMc,
        mcSamples: 20,
      }, request.signal);
      if (!request.signal.aborted) setSynthRes(res);
    } catch (e: any) {
      if (!request.signal.aborted) setSynthErr(String(e?.message ?? e));
    } finally {
      setBusySynth(false);
    }
  };

  const handleOpenPrintHtml = () => {
    if (!repRes) return;
    // The desktop shell only opens external HTTP(S) links. Print inside
    // this WebView while keeping scripts in imported SVG disabled.
    const frame = document.createElement("iframe");
    frame.setAttribute("sandbox", "allow-same-origin allow-modals");
    frame.style.cssText = "position:fixed;width:1px;height:1px;left:-10px;border:0";
    frame.onload = () => {
      const viewer = frame.contentWindow;
      if (!viewer) { frame.remove(); return; }
      viewer.addEventListener("afterprint", () => frame.remove(), { once: true });
      viewer.print();
      window.setTimeout(() => frame.remove(), 120000);
    };
    frame.srcdoc = repRes.html;
    document.body.append(frame);
  };

  return (
    <ModalDialog
      open={open}
      onClose={onClose}
      title="电源设计向导 & 工程评审报告"
      subtitle="按规格生成闭环电路，检查稳态、稳定性与负载阶跃。"
      wide
    >
      <div className="seg" style={{ marginBottom: 12 }}>
        <button
          type="button"
          className={tab === "wizard" ? "active" : ""}
          onClick={() => setTab("wizard")}
        >
          <Wand2 size={13} /> 电源设计
        </button>
        <button
          type="button"
          className={tab === "report" ? "active" : ""}
          onClick={() => {
            setTab("report");
          }}
        >
          <FileText size={13} /> 工程评审报告导出
        </button>
      </div>

      {tab === "wizard" ? (
        <div className="param-list">
          <div className="form-grid">
            <label className="field">
              <span>拓扑选择</span>
              <select
                className="input"
                value={topology}
                onChange={(e) => setTopology(e.target.value as any)}
              >
                <option value="auto">自动选择 (按升降压)</option>
                <option value="buck">Buck 降压 (Type III)</option>
                <option value="boost">Boost 升压 (Type III)</option>
                <option value="flyback">Flyback 隔离反激 (Type III)</option>
              </select>
            </label>
            <label className="field">
              <span>输入电压 Vin (V)</span>
              <input
                type="number"
                step="0.5"
                className="input numeric"
                value={vin}
                onChange={(e) => setVin(Number(e.target.value))}
              />
            </label>
            <label className="field">
              <span>输出电压 Vout (V)</span>
              <input
                type="number"
                step="0.1"
                className="input numeric"
                value={vout}
                onChange={(e) => setVout(Number(e.target.value))}
              />
            </label>
            <label className="field">
              <span>额定电流 Iout (A)</span>
              <input
                type="number"
                step="0.1"
                className="input numeric"
                value={iout}
                onChange={(e) => setIout(Number(e.target.value))}
              />
            </label>
            <label className="field">
              <span>开关频率 fsw (kHz)</span>
              <input
                type="number"
                step="10"
                className="input numeric"
                value={fswKhz}
                onChange={(e) => setFswKhz(Number(e.target.value))}
              />
            </label>
            <label className="field">
              <span>最大纹波 (% Vout)</span>
              <input
                type="number"
                step="0.1"
                className="input numeric"
                value={maxRipplePct}
                onChange={(e) => setMaxRipplePct(Number(e.target.value))}
              />
            </label>
            <label className="field">
              <span>目标相位裕度 PM (°)</span>
              <input
                type="number"
                step="1"
                className="input numeric"
                value={targetPmDeg}
                onChange={(e) => setTargetPmDeg(Number(e.target.value))}
              />
            </label>
            <label className="field">
              <span>电感与电容标称系列</span>
              <select className="input" value={preferredSeries} onChange={e => {setPreferredSeries(e.target.value); setSynthRes(null);}}>
                <option value="">工程值</option><option>E24</option><option>E96</option>
              </select>
            </label>
            <label className="field">
              <span>签核负载阶跃 (% Iout)</span>
              <input
                type="number"
                step="5"
                className="input numeric"
                value={loadStepPct}
                onChange={(e) => setLoadStepPct(Number(e.target.value))}
              />
            </label>
          </div>

          <div className="row" style={{ marginTop: 4 }}>
            <label className="check-row" style={{ fontSize: 12 }}>
              <input
                type="checkbox"
                checked={runMc}
                onChange={(e) => setRunMc(e.target.checked)}
              />
              <span>同步执行蒙特卡洛公差良率签核 (L±10%, C±10%, R±5%)</span>
            </label>
            <button
              type="button"
              className="btn primary"
              disabled={busySynth}
              onClick={() => void handleSynthesize()}
            >
              <Wand2 size={13} /> {busySynth ? "正在计算并校验…" : "生成电路并校验"}
            </button>
          </div>

          {synthErr && <div className="alert-err">{synthErr}</div>}

          {synthRes && (
            <div className="sweep-results">
              <div className="row" style={{ flexWrap: "wrap" }}>
                <div style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
                  {synthRes.allPassed ? (
                    <CheckCircle2 size={16} className="c4" />
                  ) : (
                    <AlertTriangle size={16} className="c3" />
                  )}
                  <strong>
                    {String(synthRes.topology).toUpperCase()} 方案已生成 ·{" "}
                    {synthRes.allPassed ? "全部签核达标" : "部分项需微调"}
                  </strong>
                  <span className="muted numeric">({Number(synthRes.elapsedMs).toFixed(0)} ms)</span>
                </div>
                <div className="btn-group">
                  <button
                    type="button"
                    className="btn primary"
                    onClick={() => {
                      if (onLoadCircuit(synthRes.circuit)) onClose();
                    }}
                  >
                    载入到原理图画布
                  </button>
                  <button
                    type="button"
                    className="btn"
                    onClick={() => {
                      if (onLoadCircuit(synthRes.circuit)) setTab("report");
                    }}
                  >
                    <FileText size={13} /> 生成评审报告
                  </button>
                </div>
              </div>

              <div className="stab-summary-grid">
                <div className="metric-card">
                  <div className="metric-label">稳态输出 / 模式</div>
                  <div className="metric-val numeric">
                    {Number(synthRes.metrics?.vout_avg ?? 0).toFixed(4)} V · {synthRes.metrics?.mode}
                  </div>
                </div>
                <div className="metric-card">
                  <div className="metric-label">输出纹波 Vpp</div>
                  <div className="metric-val numeric">
                    {formatSI(synthRes.metrics?.vout_ripple_pp, "V", 3)}
                  </div>
                </div>
                <div className="metric-card">
                  <div className="metric-label">整机效率 η</div>
                  <div className="metric-val numeric">
                    {Number(synthRes.metrics?.efficiency_pct ?? 0).toFixed(2)}%
                  </div>
                </div>
                <div className="metric-card">
                  <div className="metric-label">相位裕度 PM / fc</div>
                  <div className="metric-val numeric">
                    {synthRes.ac?.phaseMarginDeg != null
                      ? `${Number(synthRes.ac.phaseMarginDeg).toFixed(1)}° @ ${formatSI(synthRes.ac.fcHz, "Hz", 2)}`
                      : "—"}
                  </div>
                </div>
              </div>

              {Array.isArray(synthRes.sizingNotes) && synthRes.sizingNotes.length > 0 && (
                <div className="stab-rec-box">
                  {synthRes.sizingNotes.map((n: string, i: number) => (
                    <div key={i} style={{ fontSize: 11.5 }}>
                      • {n}
                    </div>
                  ))}
                  {synthRes.compensator?.bom && (
                    <div className="muted numeric" style={{ marginTop: 4 }}>
                      运放 RC 补偿 BOM ({String(synthRes.compensator.bom.comp_type).toUpperCase()}): R1=
                      {formatSI(synthRes.compensator.bom.r1_ohm, "Ω", 3)}
                      {synthRes.compensator.bom.r2_ohm ? ` · R2=${formatSI(synthRes.compensator.bom.r2_ohm, "Ω", 3)}` : ""}
                      {synthRes.compensator.bom.r3_ohm ? ` · R3=${formatSI(synthRes.compensator.bom.r3_ohm, "Ω", 3)}` : ""}
                      {" · "}C1={formatSI(synthRes.compensator.bom.c1_f, "F", 3)}
                      {synthRes.compensator.bom.c2_f ? ` · C2=${formatSI(synthRes.compensator.bom.c2_f, "F", 3)}` : ""}
                      {synthRes.compensator.bom.c3_f ? ` · C3=${formatSI(synthRes.compensator.bom.c3_f, "F", 3)}` : ""}
                    </div>
                  )}
                </div>
              )}

              <div className="table-wrap">
                <table className="data-table">
                  <thead>
                    <tr>
                      <th>签核项目</th>
                      <th>目标规格</th>
                      <th>实测结果</th>
                      <th>状态</th>
                    </tr>
                  </thead>
                  <tbody>
                    {(synthRes.checks ?? []).map((c: any) => (
                      <tr key={c.id}>
                        <td>{c.label}</td>
                        <td className="numeric">{c.target}</td>
                        <td className="numeric">{c.actual}</td>
                        <td>
                          <span className={`pill-sm ${c.passed ? "ok" : "err"}`}>
                            {c.passed ? "PASS" : "WARN"}
                          </span>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            </div>
          )}
        </div>
      ) : (
        <div className="param-list">
          <div className="row" style={{ flexWrap: "wrap" }}>
            <span className="muted">
              当前电路：<b>{circuit?.meta?.name || "未加载"}</b>（自动嵌入画布矢量原理图、POP/Bode/阶跃签核与主功率/运放 RC BOM）
            </span>
            <div className="btn-group">
              <button
                type="button"
                className="btn btn-xs"
                disabled={busyRep || !circuit}
                onClick={() => void runReportFor(circuit, overrides)}
              >
                {busyRep ? "生成中…" : "重新生成报告"}
              </button>
              <button
                type="button"
                className="btn btn-xs primary"
                disabled={!repRes}
                onClick={handleOpenPrintHtml}
              >
                <Printer size={12} /> 打印 / 保存 PDF
              </button>
              <button
                type="button"
                className="btn btn-xs"
                disabled={!repRes}
                onClick={() =>
                  repRes &&
                  downloadTextFile(`${repRes.title}_report.html`, repRes.html, "text/html;charset=utf-8")
                }
              >
                <Download size={12} /> 下载 HTML
              </button>
              <button
                type="button"
                className="btn btn-xs"
                disabled={!repRes}
                onClick={() =>
                  repRes &&
                  downloadTextFile(`${repRes.title}_report.md`, repRes.markdown, "text/markdown;charset=utf-8")
                }
              >
                <Download size={12} /> 下载 Markdown
              </button>
            </div>
          </div>

          {repErr && <div className="alert-err">{repErr}</div>}

          {repRes && (
            <>
              <div className="table-wrap">
                <table className="data-table">
                  <thead>
                    <tr>
                      <th>签核项目</th>
                      <th>目标</th>
                      <th>实测</th>
                      <th>结论</th>
                    </tr>
                  </thead>
                  <tbody>
                    {repRes.checks.map((c) => (
                      <tr key={c.id}>
                        <td>{c.label}</td>
                        <td className="numeric">{c.target}</td>
                        <td className="numeric">{c.actual}</td>
                        <td>
                          <span className={`pill-sm ${c.passed ? "ok" : "err"}`}>
                            {c.passed ? "PASS" : "WARN"}
                          </span>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>

              <div className="section-label">Markdown 报告预览</div>
              <pre className="json-mini" style={{ maxHeight: 260, whiteSpace: "pre-wrap" }}>
                {repRes.markdown}
              </pre>
            </>
          )}
        </div>
      )}
    </ModalDialog>
  );
}
