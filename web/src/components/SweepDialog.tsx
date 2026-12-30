import { useEffect, useMemo, useState } from "react";
import { Play, Shuffle, SlidersHorizontal } from "lucide-react";
import type uPlot from "uplot";
import { apiMonteCarlo, apiSweep } from "../api";
import type {
  CircuitIR,
  MonteCarloResponse,
  ParamTolerance,
  SweepResponse,
} from "../types";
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
  const [mode, setMode] = useState<"sweep" | "mc">("sweep");
  const paramNames = useMemo(() => Object.keys(circuit?.parameters ?? {}), [circuit]);

  // ── 1. Sweep state ──
  const [param, setParam] = useState<string>("Rload");
  const [valuesText, setValuesText] = useState<string>("5, 10, 20, 35, 50, 80");
  const [analysis, setAnalysis] = useState<"pop" | "ac">("pop");
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);
  const [result, setResult] = useState<SweepResponse | null>(null);

  // ── 2. Monte Carlo state ──
  const [mcTols, setMcTols] = useState<Array<ParamTolerance & { enabled: boolean }>>([]);
  const [mcSamples, setMcSamples] = useState<number>(40);
  const [mcSeed, setMcSeed] = useState<number>(20260101);
  const [mcIncludeStab, setMcIncludeStab] = useState<boolean>(false);
  const [mcVoutMin, setMcVoutMin] = useState<string>("");
  const [mcVoutMax, setMcVoutMax] = useState<string>("");
  const [mcBusy, setMcBusy] = useState(false);
  const [mcErr, setMcErr] = useState<string | null>(null);
  const [mcRes, setMcRes] = useState<MonteCarloResponse | null>(null);

  useEffect(() => {
    if (paramNames.length > 0 && !paramNames.includes(param)) {
      const def = paramNames.includes("Rload") ? "Rload" : paramNames[0];
      setParam(def);
    }
    const defaultActive = new Set(["L", "C", "Rload", "Resr", "Rdcr", "Lm"]);
    setMcTols(
      paramNames.map((p, idx) => ({
        param: p,
        tolerancePct: p === "C" || p === "Resr" ? 20 : 10,
        distribution: "gaussian" as const,
        enabled: defaultActive.has(p) || idx < 2,
      }))
    );
    setMcRes(null);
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

  async function runMc() {
    if (!circuit) return;
    const activeTols: ParamTolerance[] = mcTols
      .filter((t) => t.enabled && t.tolerancePct > 0)
      .map(({ param: p, tolerancePct, distribution }) => ({
        param: p,
        tolerancePct,
        distribution,
      }));
    if (activeTols.length === 0) {
      setMcErr("请至少勾选一个带容差的参数");
      return;
    }
    setMcBusy(true);
    setMcErr(null);
    try {
      const vmin = mcVoutMin.trim() ? Number(mcVoutMin) : undefined;
      const vmax = mcVoutMax.trim() ? Number(mcVoutMax) : undefined;
      const res = await apiMonteCarlo(circuit, activeTols, mcSamples, mcSeed, mcIncludeStab, {
        voutMin: Number.isFinite(vmin) ? vmin : undefined,
        voutMax: Number.isFinite(vmax) ? vmax : undefined,
        requireStable: mcIncludeStab,
      });
      setMcRes(res);
    } catch (e: any) {
      setMcErr(String(e?.message ?? e));
    } finally {
      setMcBusy(false);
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

  const mcChartData = useMemo<uPlot.AlignedData | null>(() => {
    if (!mcRes?.samples?.length) return null;
    const conv = mcRes.samples.filter((s) => s.converged);
    if (conv.length < 2) return null;
    return [
      conv.map((s) => s.index + 1),
      conv.map((s) => s.voutAvg),
      conv.map((s) => s.voutRipplePp * 1000),
    ];
  }, [mcRes]);

  const mcAxes = useMemo<ChartAxisSpec[]>(
    () => [
      { scale: "x", side: 2, size: 24, values: (_u, s) => s.map((v) => `#${Math.round(v)}`) },
      { scale: "V", side: 3, size: 64, values: (_u, s) => s.map((v) => `${v.toFixed(3)}V`) },
      { scale: "mV", side: 1, size: 54, values: (_u, s) => s.map((v) => `${v.toFixed(1)}mV`) },
    ],
    []
  );

  return (
    <ModalDialog
      open={open}
      onClose={onClose}
      title="参数扫描 & 蒙特卡洛容差分析"
      subtitle="后端 rayon 并行求解 · 支持单参扫描、随机容差分布与最坏情况检验"
      wide
    >
      <div className="seg" style={{ marginBottom: 12 }}>
        <button
          type="button"
          className={mode === "sweep" ? "active" : ""}
          onClick={() => setMode("sweep")}
        >
          <SlidersHorizontal size={13} /> 参数扫描 (Sweep)
        </button>
        <button
          type="button"
          className={mode === "mc" ? "active" : ""}
          onClick={() => setMode("mc")}
        >
          <Shuffle size={13} /> 蒙特卡洛容差 (Monte Carlo)
        </button>
      </div>

      {mode === "sweep" ? (
        <>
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
        </>
      ) : (
        <>
          <div className="form-grid" style={{ marginBottom: 10 }}>
            <label className="field">
              <span>样本数 (N)</span>
              <select
                className="input numeric"
                value={mcSamples}
                onChange={(e) => setMcSamples(Number(e.target.value))}
              >
                <option value={20}>20 次</option>
                <option value={40}>40 次</option>
                <option value={100}>100 次</option>
                <option value={200}>200 次</option>
              </select>
            </label>
            <label className="field">
              <span>随机种子 (可复现)</span>
              <input
                type="number"
                className="input numeric"
                value={mcSeed}
                onChange={(e) => setMcSeed(Number(e.target.value) || 1)}
              />
            </label>
            <label className="field">
              <span>Vout 规格下限 (V, 可选)</span>
              <input
                type="number"
                step="0.05"
                className="input numeric"
                value={mcVoutMin}
                onChange={(e) => setMcVoutMin(e.target.value)}
                placeholder="不限"
              />
            </label>
            <label className="field">
              <span>Vout 规格上限 (V, 可选)</span>
              <input
                type="number"
                step="0.05"
                className="input numeric"
                value={mcVoutMax}
                onChange={(e) => setMcVoutMax(e.target.value)}
                placeholder="不限"
              />
            </label>
          </div>

          <div className="row" style={{ marginBottom: 8 }}>
            <label className="check-row">
              <input
                type="checkbox"
                checked={mcIncludeStab}
                onChange={(e) => setMcIncludeStab(e.target.checked)}
              />
              <span>逐样本检查 Floquet 稳定性与 AC 相位裕度</span>
            </label>
            <button
              type="button"
              className="btn primary"
              onClick={() => void runMc()}
              disabled={mcBusy || !circuit || paramNames.length === 0}
            >
              <Play size={14} /> {mcBusy ? "并行容差计算中…" : "运行蒙特卡洛"}
            </button>
          </div>

          <div className="mc-tol-grid">
            {mcTols.map((t, idx) => (
              <div key={t.param} className={`mc-tol-item ${t.enabled ? "on" : ""}`}>
                <label className="check-row">
                  <input
                    type="checkbox"
                    checked={t.enabled}
                    onChange={(e) =>
                      setMcTols((prev) =>
                        prev.map((x, i) => (i === idx ? { ...x, enabled: e.target.checked } : x))
                      )
                    }
                  />
                  <span className="numeric" style={{ fontWeight: 600 }}>
                    ${t.param}
                  </span>
                </label>
                <div className="btn-group">
                  <span className="muted">±</span>
                  <input
                    type="number"
                    min={0}
                    max={80}
                    step={1}
                    className="input-xs numeric"
                    style={{ width: 48 }}
                    value={t.tolerancePct}
                    onChange={(e) =>
                      setMcTols((prev) =>
                        prev.map((x, i) =>
                          i === idx ? { ...x, tolerancePct: Number(e.target.value) || 0 } : x
                        )
                      )
                    }
                  />
                  <span className="muted">%</span>
                  <select
                    className="input-xs"
                    style={{ width: 66 }}
                    value={t.distribution}
                    onChange={(e) =>
                      setMcTols((prev) =>
                        prev.map((x, i) =>
                          i === idx
                            ? { ...x, distribution: e.target.value as "gaussian" | "uniform" }
                            : x
                        )
                      )
                    }
                  >
                    <option value="gaussian">正态</option>
                    <option value="uniform">均匀</option>
                  </select>
                </div>
              </div>
            ))}
          </div>

          {mcErr && <div className="alert-err">{mcErr}</div>}

          {mcRes && (
            <div className="sweep-results">
              <div className="stab-summary-grid">
                <div className="metric-card">
                  <span className="m-label">良率 Yield / 耗时</span>
                  <strong className={`m-val numeric ${mcRes.yieldPct >= 95 ? "c4" : "c1"}`}>
                    {mcRes.yieldPct.toFixed(1)}% ({mcRes.passCount}/{mcRes.totalSamples})
                  </strong>
                  <span className="muted numeric">{mcRes.elapsedMs.toFixed(1)} ms</span>
                </div>
                {mcRes.voutStats && (
                  <div className="metric-card">
                    <span className="m-label">Vout 均值 ± σ (P05~P95)</span>
                    <strong className="m-val numeric">
                      {mcRes.voutStats.mean.toFixed(4)} ± {mcRes.voutStats.std.toFixed(4)} V
                    </strong>
                    <span className="muted numeric">
                      [{mcRes.voutStats.p05.toFixed(3)}, {mcRes.voutStats.p95.toFixed(3)}] V
                    </span>
                  </div>
                )}
                {mcRes.rippleStats && (
                  <div className="metric-card">
                    <span className="m-label">纹波 Vpp (均值 / 最差)</span>
                    <strong className="m-val numeric">
                      {formatSI(mcRes.rippleStats.mean, "V", 3)} / {formatSI(mcRes.rippleStats.max, "V", 3)}
                    </strong>
                    <span className="muted numeric">P95 = {formatSI(mcRes.rippleStats.p95, "V", 3)}</span>
                  </div>
                )}
                {mcRes.phaseMarginStats && (
                  <div className="metric-card">
                    <span className="m-label">相裕度 PM (最差 / 均值)</span>
                    <strong className="m-val numeric">
                      {mcRes.phaseMarginStats.min.toFixed(1)}° / {mcRes.phaseMarginStats.mean.toFixed(1)}°
                    </strong>
                    <span className="muted">P05 = {mcRes.phaseMarginStats.p05.toFixed(1)}°</span>
                  </div>
                )}
              </div>

              {mcChartData && (
                <div className="sweep-chart-box">
                  <UplotChart
                    data={mcChartData}
                    series={chartSeries}
                    axes={mcAxes}
                    themeKey={themeKey}
                  />
                </div>
              )}

              {mcRes.worstRippleSample && (
                <div className="muted numeric">
                  最差纹波角点 (#{mcRes.worstRippleSample.index + 1}): Vout=
                  {mcRes.worstRippleSample.voutAvg.toFixed(4)}V, Vpp=
                  {formatSI(mcRes.worstRippleSample.voutRipplePp, "V", 3)} ·{" "}
                  {Object.entries(mcRes.worstRippleSample.params)
                    .map(([k, v]) => `${k}=${formatSI(v, paramUnitHint(k), 3)}`)
                    .join(", ")}
                </div>
              )}
            </div>
          )}
        </>
      )}
    </ModalDialog>
  );
}
