import { useEffect, useMemo, useState } from "react";
import { Play } from "lucide-react";
import type uPlot from "uplot";
import { apiSweep } from "../api";
import type { CircuitIR, SweepResponse } from "../types";
import { formatFreq, formatSI, paramUnitHint, parseSIInput } from "../lib/format";
import { ModalDialog } from "./ModalDialog";
import { UplotChart, type ChartAxisSpec, type ChartSeriesSpec } from "./UplotChart";

interface SweepDialogProps {
  open: boolean;
  circuit: CircuitIR | null;
  themeKey: string;
  onClose: () => void;
}

export function SweepDialog({ open, circuit, themeKey, onClose }: SweepDialogProps) {
  const paramNames = useMemo(() => Object.keys(circuit?.parameters ?? {}), [circuit]);
  const [param, setParam] = useState<string>("Rload");
  const [valuesText, setValuesText] = useState<string>("5, 10, 20, 35, 50, 80");
  const [analysis, setAnalysis] = useState<"pop" | "ac">("pop");
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const [result, setResult] = useState<SweepResponse | null>(null);

  useEffect(() => {
    if (paramNames.length > 0 && !paramNames.includes(param)) {
      const def = paramNames.includes("Rload") ? "Rload" : paramNames[0];
      setParam(def);
    }
  }, [paramNames, param]);

  function fillPresetForParam(p: string) {
    setParam(p);
    const base = circuit?.parameters?.[p];
    if (typeof base !== "number" || base <= 0) return;
    if (p.toLowerCase() === "rload") {
      setValuesText("5, 10, 20, 35, 50, 80");
    } else if (p.toLowerCase() === "d") {
      setValuesText("0.25, 0.35, 0.4167, 0.5, 0.65");
    } else {
      const mults = [0.4, 0.7, 1.0, 1.5, 2.5];
      setValuesText(mults.map((m) => Number((base * m).toPrecision(4))).join(", "));
    }
  }

  async function runSweep() {
    if (!circuit || !param) return;
    const vals = valuesText
      .split(/[\s,;]+/)
      .map((s) => parseSIInput(s))
      .filter((n): n is number => n !== null && Number.isFinite(n));
    if (vals.length === 0) {
      setErr("请提供至少一个有效数值（支持逗号分隔与 SI 后缀如 10u、47u、50）");
      return;
    }
    setBusy(true);
    setErr(null);
    try {
      const res = await apiSweep(circuit, param, vals, analysis);
      setResult(res);
    } catch (e: any) {
      setErr(String(e?.message ?? e));
    } finally {
      setBusy(false);
    }
  }

  const unit = paramUnitHint(param);

  const chartData = useMemo<uPlot.AlignedData | null>(() => {
    if (!result?.results?.length) return null;
    const valid = result.results.filter((r) => r.converged && typeof r.voutAvg === "number");
    if (valid.length < 2) return null;
    return [
      valid.map((r) => r.value),
      valid.map((r) => r.voutAvg ?? 0),
      valid.map((r) => (r.voutRipplePp ?? 0) * 1000),
    ];
  }, [result]);

  const chartSeries = useMemo<ChartSeriesSpec[]>(
    () => [
      { label: "Vout_avg (V)", colorVar: "--ch1", fallbackColor: "#facc15", scale: "V" },
      { label: "Ripple (mV)", colorVar: "--ch2", fallbackColor: "#22d3ee", scale: "mV" },
    ],
    []
  );

  const chartAxes = useMemo<ChartAxisSpec[]>(
    () => [
      { scale: "x", side: 2, size: 26, values: (_u, s) => s.map((v) => formatSI(v, unit, 2)) },
      {
        scale: "V",
        side: 3,
        size: 64,
        values: (_u, splits) => {
          let step = Infinity;
          for (let i = 1; i < splits.length; i++) {
            const d = Math.abs(splits[i] - splits[i - 1]);
            if (d > 0 && d < step) step = d;
          }
          const digits =
            Number.isFinite(step) && step > 0
              ? Math.min(6, Math.max(2, Math.ceil(-Math.log10(step)) + 1))
              : 2;
          return splits.map((v) => `${v.toFixed(digits)}V`);
        },
      },
      { scale: "mV", side: 1, size: 54, values: (_u, s) => s.map((v) => `${v.toFixed(2)}mV`) },
    ],
    [unit]
  );

  return (
    <ModalDialog
      open={open}
      onClose={onClose}
      title="并行参数扫描 (Sweep)"
      subtitle="POST /api/sweep · 后端 rayon 并行计算 · 严格保持输入顺序"
      wide
    >
      <div className="form-grid">
        <label className="field">
          <span>扫描参数</span>
          <select
            className="input"
            value={param}
            onChange={(e) => fillPresetForParam(e.target.value)}
            disabled={paramNames.length === 0}
          >
            {paramNames.map((p) => (
              <option key={p} value={p}>
                ${p} (默认 {formatSI(circuit?.parameters?.[p], paramUnitHint(p))})
              </option>
            ))}
          </select>
        </label>

        <label className="field">
          <span>分析类型</span>
          <select
            className="input"
            value={analysis}
            onChange={(e) => setAnalysis(e.target.value as "pop" | "ac")}
          >
            <option value="pop">POP 周期稳态</option>
            <option value="ac">POP + AC 小信号</option>
          </select>
        </label>

        <label className="field field-wide">
          <span>扫描取值列表（逗号/空格分隔，支持 u/m/k 等 SI 后缀）</span>
          <input
            type="text"
            className="input numeric"
            value={valuesText}
            onChange={(e) => setValuesText(e.target.value)}
          />
        </label>

        <div className="field-action">
          <button
            type="button"
            className="btn primary"
            onClick={() => void runSweep()}
            disabled={busy || !circuit || paramNames.length === 0}
          >
            <Play size={14} /> {busy ? "并行计算中…" : "运行扫描"}
          </button>
        </div>
      </div>

      {err && <div className="alert-err">{err}</div>}

      {result && (
        <div className="sweep-results">
          <div className="row">
            <span className="muted">
              参数 <b>${result.param}</b> · 共 {result.results.length} 点 · 总耗时{" "}
              <b className="numeric">{result.elapsedMs.toFixed(2)} ms</b>
            </span>
            <span className="muted">
              <span className="c1">■</span> Vout_avg (V) &nbsp;
              <span className="c2">■</span> Ripple (mV)
            </span>
          </div>

          {chartData && (
            <div className="sweep-chart-box">
              <UplotChart
                data={chartData}
                series={chartSeries}
                axes={chartAxes}
                themeKey={themeKey}
              />
            </div>
          )}

          <div className="table-wrap">
            <table className="data-table numeric">
              <thead>
                <tr>
                  <th>{result.param}</th>
                  <th>状态</th>
                  <th>模式</th>
                  <th>Vout_avg (V)</th>
                  <th>Ripple (mV)</th>
                  <th>IL_peak (A)</th>
                  <th>IL_valley (A)</th>
                  {result.analysis === "ac" && (
                    <>
                      <th>DC Gain</th>
                      <th>fc</th>
                      <th>PM</th>
                    </>
                  )}
                </tr>
              </thead>
              <tbody>
                {result.results.map((r, i) => (
                  <tr key={i}>
                    <td>{formatSI(r.value, unit, 4)}</td>
                    <td>
                      <span className={`pill-sm ${r.converged ? "ok" : "err"}`}>
                        {r.converged ? "OK" : "FAIL"}
                      </span>
                    </td>
                    <td>
                      <span className={`pill-sm ${r.mode === "CCM" ? "ccm" : "dcm"}`}>
                        {r.mode || "—"}
                      </span>
                    </td>
                    <td>{r.voutAvg !== undefined ? r.voutAvg.toFixed(5) : "—"}</td>
                    <td>
                      {r.voutRipplePp !== undefined ? (r.voutRipplePp * 1000).toFixed(3) : "—"}
                    </td>
                    <td>{r.ilPeak !== undefined ? r.ilPeak.toFixed(4) : "—"}</td>
                    <td>{r.ilValley !== undefined ? r.ilValley.toFixed(4) : "—"}</td>
                    {result.analysis === "ac" && (
                      <>
                        <td>{r.dcGainDb !== undefined ? `${r.dcGainDb.toFixed(2)} dB` : "—"}</td>
                        <td>{formatFreq(r.fcHz)}</td>
                        <td>
                          {r.phaseMarginDeg !== null && r.phaseMarginDeg !== undefined
                            ? `${r.phaseMarginDeg.toFixed(1)}°`
                            : "—"}
                        </td>
                      </>
                    )}
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </div>
      )}
    </ModalDialog>
  );
}
