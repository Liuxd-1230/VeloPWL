import { useEffect, useMemo, useRef, useState } from "react";
import { Check, Play, Shuffle, SlidersHorizontal, Sparkles, Zap } from "lucide-react";
import type uPlot from "uplot";
import { apiCanvasTool, apiMonteCarlo, apiSweep } from "../api";
import type {
  CircuitIR,
  MonteCarloResponse,
  ParamTolerance,
  SweepResponse,
} from "../types";
import { formatFreq, formatSI, formatTime, paramUnitHint, parseSIInput } from "../lib/format";
import { calculate } from "../lib/wave";
import { ModalDialog } from "./ModalDialog";
import { UplotChart, type ChartAxisSpec, type ChartSeriesSpec } from "./UplotChart";

export type AnalysisDialogMode = "sweep" | "mc" | "step" | "optimize";

function downloadTable(name: string, rows: unknown[][]) {
  const text = rows.map(row => row.map(value => {
    const raw = String(value ?? "");
    const safe = typeof value === "string" && /^[=+@-]/.test(raw) ? "'" + raw : raw;
    return '"' + safe.replaceAll('"', '""') + '"';
  }).join(",")).join("\r\n");
  const link = document.createElement("a");
  link.href = URL.createObjectURL(new Blob(["\uFEFF", text], { type: "text/csv;charset=utf-8" }));
  link.download = name;
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 1000);
}

interface SweepDialogProps {
  open: boolean;
  initialMode?: AnalysisDialogMode;
  circuit: CircuitIR | null;
  overrides?: Record<string, number>;
  themeKey: string;
  onApplyCircuit?: (next: CircuitIR) => void;
  onClose: () => void;
}

function settlingLabel(time: number | null) {
  if (time === null) return "观测期内未稳定";
  return time === 0 ? "始终在容差带内" : formatTime(time);
}

interface StepResData {
  converged: boolean;
  step_kind: string;
  step_delta: number;
  target_name: string;
  elapsed_ms: number;
  vout_pre_v: number;
  vout_settled_step_v: number;
  undershoot_v: number;
  undershoot_pct: number;
  overshoot_v: number;
  overshoot_pct: number;
  settle_time_s: number | null;
  recovery_overshoot_v: number;
  recovery_undershoot_v: number;
  recovery_settle_time_s: number | null;
  il_peak_a: number;
  il_min_a: number;
  waveform: { t: number[]; vout: number[]; il: number[] };
}

interface OptParamRow {
  name: string;
  enabled: boolean;
  min: string;
  max: string;
  logScale: boolean;
}

interface OptResData {
  converged: boolean;
  evaluations: number;
  elapsed_ms: number;
  best_params: [string, number][];
  before: {
    vout_avg: number;
    vout_ripple_pp: number;
    efficiency_pct: number;
    max_eig_mag: number;
    phase_margin_deg: number | null;
    cost: number;
  };
  after: {
    vout_avg: number;
    vout_ripple_pp: number;
    efficiency_pct: number;
    max_eig_mag: number;
    phase_margin_deg: number | null;
    cost: number;
  };
  optimized_circuit?: CircuitIR;
}

export function SweepDialog({
  open,
  initialMode,
  circuit,
  overrides,
  themeKey,
  onApplyCircuit,
  onClose,
}: SweepDialogProps) {
  const [mode, setMode] = useState<AnalysisDialogMode>(initialMode ?? "sweep");
  useEffect(() => {
    if (open && initialMode) setMode(initialMode);
  }, [open, initialMode]);
  // Expose literal parasitics as parameters only in the Monte Carlo request.
  const parasitics = useMemo(() => {
    const fields: { index: number; key: string; name: string; label: string; value: number }[] = [];
    const used = new Set(Object.keys(circuit?.parameters ?? {}));
    circuit?.elements.forEach((el, index) => {
      const keys = el.kind === "capacitor" ? ["esr", "esl"] : el.kind === "inductor" ? ["dcr"] : [];
      for (const key of keys) {
        const value = el[key];
        if (typeof value !== "number" || !Number.isFinite(value) || value <= 0) continue;
        let name = (el.id + "_" + key.toUpperCase()).replace(/[^a-zA-Z0-9_]/g, "_");
        while (used.has(name)) name += "_";
        used.add(name);
        fields.push({index, key, name, label: el.id + " · " + key.toUpperCase(), value});
      }
    });
    return fields;
  }, [circuit]);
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

  // ── 3. Dynamic Step Response state (Load / Line Step) ──
  const [stepKind, setStepKind] = useState<"load" | "line">("load");
  const [stepDelta, setStepDelta] = useState<string>("1.0");
  const [stepWidth, setStepWidth] = useState<string>("300u");
  const [stepEdge, setStepEdge] = useState<string>("1u");
  const [stepBandPct, setStepBandPct] = useState<string>("1.0");
  const [stepBusy, setStepBusy] = useState(false);
  const [stepErr, setStepErr] = useState<string | null>(null);
  const [stepRes, setStepRes] = useState<StepResData | null>(null);

  // ── 4. Parallel Design Optimizer state ──
  const [optParams, setOptParams] = useState<OptParamRow[]>([]);
  const [optTargetVout, setOptTargetVout] = useState<string>("");
  const [optMaxRippleMv, setOptMaxRippleMv] = useState<string>("5");
  const [optMinPm, setOptMinPm] = useState<string>("55");
  const [optMinEff, setOptMinEff] = useState<string>("");
  const [optBusy, setOptBusy] = useState(false);
  const [optErr, setOptErr] = useState<string | null>(null);
  const [optRes, setOptRes] = useState<OptResData | null>(null);

  useEffect(() => {
    if (paramNames.length > 0 && !paramNames.includes(param)) {
      const def = paramNames.includes("Rload") ? "Rload" : paramNames[0];
      fillPresetForParam(def);
    }
    const defaultActive = new Set(["L", "C", "Rload", "Resr", "Rdcr", "Lm"]);
    setMcTols(
      [...paramNames, ...parasitics.map(f => f.name)].map((p, idx) => ({
        param: p,
        tolerancePct: p === "C" || p === "Resr" ? 20 : 10,
        distribution: "gaussian" as const,
        enabled: idx < paramNames.length && (defaultActive.has(p) || idx < 2),
      }))
    );
    setMcRes(null);
    setStepRes(null);
    setOptRes(null);

    // Populate tunable optimizer rows (circuit $Params + COMP fields if present)
    const rows: OptParamRow[] = [];
    for (const p of paramNames) {
      if (["Vin", "Vref", "fsw", "Tsw"].includes(p)) continue;
      const base = circuit?.parameters?.[p] ?? 1;
      if (!(base > 0)) continue;
      rows.push({
        name: p,
        enabled: p === "L" || p === "C",
        min: formatSI(base * 0.3, "", 3),
        max: formatSI(base * 3.0, "", 3),
        logScale: true,
      });
    }
    const comp = circuit?.elements.find((e) => e.kind === "compensator");
    if (comp) {
      const fUgf = typeof comp.f_ugf === "number" ? comp.f_ugf : 1200;
      rows.push({
        name: `${comp.id}.f_ugf`,
        enabled: true,
        min: formatSI(Math.max(50, fUgf * 0.25), "", 3),
        max: formatSI(fUgf * 4.0, "", 3),
        logScale: true,
      });
      if (typeof comp.f_z1 === "number") {
        rows.push({
          name: `${comp.id}.f_z1`,
          enabled: false,
          min: formatSI(Math.max(50, comp.f_z1 * 0.3), "", 3),
          max: formatSI(comp.f_z1 * 3.0, "", 3),
          logScale: true,
        });
      }
    }
    setOptParams(rows);
  }, [circuit, paramNames, parasitics]);

  function fillPresetForParam(p: string) {
    setParam(p);
    const base = overrides?.[p] ?? circuit?.parameters?.[p];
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

  const pending = useRef<AbortController | null>(null);
  const running = busy || stepBusy || mcBusy || optBusy;
  const [elapsed, setElapsed] = useState(0);
  function begin() {
    pending.current?.abort();
    const task = new AbortController();
    pending.current = task;
    setElapsed(0);
    return task.signal;
  }
  useEffect(() => {
    if (!running) return;
    const timer = window.setInterval(() => setElapsed(s => s + 1), 1000);
    return () => window.clearInterval(timer);
  }, [running]);
  useEffect(() => {
    pending.current?.abort();
    setResult(null);
    setMcRes(null);
    setStepRes(null);
    setOptRes(null);
    return () => pending.current?.abort();
  }, [circuit, overrides]);
  // Never offer stale curves or exports under newly edited analysis settings.
  useEffect(() => {
    pending.current?.abort();
    setResult(null); setErr(null);
  }, [param, valuesText, analysis]);
  useEffect(() => {
    pending.current?.abort();
    setMcRes(null); setMcErr(null);
  }, [mcTols, mcSamples, mcSeed, mcIncludeStab, mcVoutMin, mcVoutMax]);
  useEffect(() => {
    pending.current?.abort();
    setStepRes(null); setStepErr(null);
  }, [stepKind, stepDelta, stepWidth, stepEdge, stepBandPct]);
  useEffect(() => {
    pending.current?.abort();
    setOptRes(null); setOptErr(null);
  }, [optParams, optTargetVout, optMaxRippleMv, optMinPm, optMinEff]);

  const histogram = useMemo(() => {
    if (!mcRes) return [];
    const values = mcRes.samples.filter(s => s.converged).map(s => s.voutAvg);
    try {
      return calculate<{ low: number; high: number; count: number }[]>({
        op: "histogram", values, bins: Math.ceil(Math.sqrt(values.length)),
      });
    } catch { return []; }
  }, [mcRes]);

  async function runSweep() {
    if (!circuit || !param) return;
    const vals = valuesText
      .split(/[\s,;]+/)
      .filter(Boolean)
      .map((s) => parseSIInput(s))
      .filter((n): n is number => n !== null && Number.isFinite(n));
    if (vals.length === 0 || vals.length !== valuesText.trim().split(/[\s,;]+/).length) {
      setErr("请提供至少一个有效数值（支持逗号分隔与 SI 后缀如 10u、47u、50）");
      return;
    }
    setResult(null);
    setBusy(true);
    setErr(null);
    try {
      const res = await apiSweep({ ...circuit, parameters: { ...circuit.parameters, ...overrides } }, param, vals, analysis, begin());
      setResult(res);
    } catch (e: any) {
      setErr(e?.name === "AbortError" ? null : String(e?.message ?? e));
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
    setMcRes(null);
    setMcBusy(true);
    setMcErr(null);
    try {
      const vmin = mcVoutMin.trim() ? Number(mcVoutMin) : undefined;
      const vmax = mcVoutMax.trim() ? Number(mcVoutMax) : undefined;
      if ((vmin !== undefined && !Number.isFinite(vmin)) || (vmax !== undefined && !Number.isFinite(vmax)) ||
          (vmin !== undefined && vmax !== undefined && vmin > vmax)) throw new Error("请检查输出电压上下限");
      const parameters = { ...circuit.parameters, ...overrides };
      const elements = circuit.elements.slice();
      for (const {index,key,name,value} of parasitics) {
        if (!activeTols.some(t => t.param === name)) continue;
        parameters[name] = value;
        elements[index] = {...elements[index], [key]: "$" + name};
      }
      const res = await apiMonteCarlo({ ...circuit, parameters, elements }, activeTols, mcSamples, mcSeed, mcIncludeStab, {
        voutMin: Number.isFinite(vmin) ? vmin : undefined,
        voutMax: Number.isFinite(vmax) ? vmax : undefined,
        requireStable: mcIncludeStab,
      }, begin());
      setMcRes(res);
    } catch (e: any) {
      setMcErr(e?.name === "AbortError" ? null : String(e?.message ?? e));
    } finally {
      setMcBusy(false);
    }
  }

  async function runStep() {
    if (!circuit) return;
    const delta = parseSIInput(stepDelta);
    setStepRes(null);
    const width = parseSIInput(stepWidth);
    const edge = parseSIInput(stepEdge);
    const band = Number(stepBandPct);
    if (width === null || width < 20e-6 || width > 0.05 || edge === null ||
        edge < 1e-9 || edge > width * 0.25 || !(band >= 0.1 && band <= 10)) {
      setStepErr("脉宽需为 20 µs 至 50 ms，边沿需为 1 ns 至脉宽的 1/4，容差带需为 0.1% 至 10%");
      return;
    }
    if (delta === null || delta === 0) {
      setStepErr("请输入非零阶跃幅值（例如负载 +1.0 A 或输入 +3.0 V）");
      return;
    }
    setStepBusy(true);
    setStepErr(null);
    try {
      const res = await apiCanvasTool("run_step_response", {
        circuit,
        overrides,
        step_kind: stepKind,
        step_delta: delta,
        pre_time_s: Math.min(80e-6, width * 0.25),
        pulse_width_s: width,
        post_time_s: width,
        edge_time_s: edge,
        settle_band_pct: band,
      }, begin());
      setStepRes(res as StepResData);
    } catch (e: any) {
      setStepErr(e?.name === "AbortError" ? null : String(e?.message ?? e));
    } finally {
      setStepBusy(false);
    }
  }

  async function runOpt() {
    if (!circuit) return;
    const active = optParams
      .filter((r) => r.enabled)
      .map((r) => {
        const min = parseSIInput(r.min);
        const max = parseSIInput(r.max);
        return min !== null && max !== null && max > min
          ? { name: r.name, min, max, log_scale: r.logScale }
          : null;
      })
      .filter((x): x is { name: string; min: number; max: number; log_scale: boolean } => x !== null);
    if (active.length === 0 || active.length !== optParams.filter(row => row.enabled).length || active.some(row => row.log_scale && row.min <= 0)) {
      setOptErr("请检查所有已选范围，最小值需低于最大值，对数范围须为正数");
      return;
    }
    setOptBusy(true);
    setOptErr(null);
    try {
      const tv = optTargetVout.trim() ? Number(optTargetVout) : undefined;
      const mr = optMaxRippleMv.trim() ? Number(optMaxRippleMv) / 1000 : undefined;
      const pm = optMinPm.trim() ? Number(optMinPm) : undefined;
      const ef = optMinEff.trim() ? Number(optMinEff) : undefined;
      if ([tv, mr, pm, ef].some(v => v !== undefined && (!Number.isFinite(v) || v <= 0)) ||
          (ef !== undefined && ef > 100)) throw new Error("目标值须为正数，效率不能大于 100%");
      const res = await apiCanvasTool("optimize_design", {
        circuit,
        overrides,
        params: active,
        target_vout: Number.isFinite(tv) ? tv : undefined,
        max_ripple_v: Number.isFinite(mr) && (mr as number) > 0 ? mr : undefined,
        min_phase_margin_deg: Number.isFinite(pm) && (pm as number) > 0 ? pm : undefined,
        min_efficiency_pct: Number.isFinite(ef) && (ef as number) > 0 ? ef : undefined,
        max_iterations: 8,
        apply: false,
      }, begin());
      setOptRes(res as OptResData);
    } catch (e: any) {
      setOptErr(e?.name === "AbortError" ? null : String(e?.message ?? e));
    } finally {
      setOptBusy(false);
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

  const stepChartData = useMemo<uPlot.AlignedData | null>(() => {
    if (!stepRes?.waveform?.t?.length) return null;
    return [stepRes.waveform.t, stepRes.waveform.vout, stepRes.waveform.il];
  }, [stepRes]);

  const stepSeries = useMemo<ChartSeriesSpec[]>(
    () => [
      { label: "Vout (V)", colorVar: "--ch1", fallbackColor: "#facc15", scale: "V" },
      { label: "IL (A)", colorVar: "--ch2", fallbackColor: "#22d3ee", scale: "A" },
    ],
    []
  );

  const stepAxes = useMemo<ChartAxisSpec[]>(
    () => [
      { scale: "x", side: 2, size: 24, values: (_u, s) => s.map((v) => formatTime(v)) },
      { scale: "V", side: 3, size: 66, values: (_u, s) => s.map((v) => `${v.toFixed(3)}V`) },
      { scale: "A", side: 1, size: 54, values: (_u, s) => s.map((v) => `${v.toFixed(2)}A`) },
    ],
    []
  );

  return (
    <ModalDialog
      open={open}
      onClose={onClose}
      title="高级分析与设计优化"
      subtitle="选择分析方式，当前画布的参数调整也会参与计算。"
      wide
    >
      <div className="seg" style={{ marginBottom: 12, flexWrap: "wrap" }}>
        <button
          type="button"
          className={mode === "sweep" ? "active" : ""}
          disabled={running} onClick={() => setMode("sweep")}
        >
          <SlidersHorizontal size={13} /> 参数扫描
        </button>
        <button
          type="button"
          className={mode === "mc" ? "active" : ""}
          disabled={running} onClick={() => setMode("mc")}
        >
          <Shuffle size={13} /> 蒙特卡洛
        </button>
        <button
          type="button"
          className={mode === "step" ? "active" : ""}
          disabled={running} onClick={() => setMode("step")}
        >
          <Zap size={13} /> 动态阶跃 (Load/Line)
        </button>
        <button
          type="button"
          className={mode === "optimize" ? "active" : ""}
          disabled={running} onClick={() => setMode("optimize")}
        >
          <Sparkles size={13} /> 自动优化
        </button>
      </div>

      {running && <div className="analysis-progress" role="status">
        <progress /> 计算中 · {elapsed} s
        <button type="button" className="btn" onClick={() => pending.current?.abort()}>取消计算</button>
      </div>}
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
                    <button className="btn" onClick={() => downloadTable("sweep.csv", [
                      [result.param + " [" + paramUnitHint(result.param) + "]", "converged", "Vout [V]", "Ripple [V]", "IL peak [A]", "IL valley [A]", "Gain [dB]", "fc [Hz]", "PM [deg]", "error"],
                      ...result.results.map(r => [r.value,r.converged,r.voutAvg,r.voutRipplePp,r.ilPeak,r.ilValley,r.dcGainDb,r.fcHz,r.phaseMarginDeg,r.error])
                    ])}>导出扫描 CSV</button>{" "}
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
      ) : mode === "mc" ? (
        <>
          <div className="form-grid" style={{ marginBottom: 10 }}>
            <label className="field">
              <span>样本数 (N)</span>
              <select
                className="input numeric"
                value={mcSamples}
                onChange={(e) => setMcSamples(Number(e.target.value))}
              >
                <option value={16}>16 次</option>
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
              disabled={mcBusy || !circuit || mcTols.length === 0}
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
                    {parasitics.find(f => f.name === t.param)?.label ?? "$" + t.param}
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
              <button className="btn" onClick={() => {
                const keys = Array.from(new Set(mcRes.samples.flatMap(s => Object.keys(s.params))));
                downloadTable("monte-carlo.csv", [
                  ["index","converged","passed","Vout [V]","Ripple [V]","Efficiency [%]","PM [deg]","failure",...keys],
                  ...mcRes.samples.map(s => [s.index+1,s.converged,s.passed,s.voutAvg,s.voutRipplePp,s.efficiencyPct,s.worstPhaseMarginDeg,s.failReasons.join(" / "),...keys.map(k => s.params[k])])
                ]);
              }}>导出样本 CSV</button>
              {histogram.length > 0 && <figure className="mc-histogram">
                <figcaption>输出电压分布 · 已收敛样本数</figcaption>
                <div>{histogram.map((b,i) => <span key={i}
                  title={b.low.toFixed(5) + " – " + b.high.toFixed(5) + " V · " + b.count + " 个"}
                  style={{ height: (b.count / Math.max(...histogram.map(h => h.count))) * 100 + "%" }}>{b.count}</span>)}</div>
                <figcaption>{histogram[0].low.toFixed(4)} V<span>{histogram[histogram.length - 1].high.toFixed(4)} V</span></figcaption>
              </figure>}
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

              {mcRes.samples.some(s => !s.passed) && (
                <details className="mc-failures" open>
                  <summary>未通过的样本（{mcRes.samples.filter(s => !s.passed).length}）</summary>
                  <ol>{mcRes.samples.filter(s => !s.passed).map(s =>
                    <li key={s.index} value={s.index + 1}>{s.failReasons.join(" · ") || (s.converged ? "超出设计规格" : "稳态未收敛")}</li>
                  )}</ol>
                </details>
              )}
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
      ) : mode === "step" ? (
        <>
          <div className="form-grid" style={{ marginBottom: 10 }}>
            <label className="field">
              <span>阶跃类型</span>
              <select
                className="input"
                value={stepKind}
                onChange={(e) => {
                  const k = e.target.value as "load" | "line";
                  setStepKind(k);
                  setStepDelta(k === "load" ? "1.0" : "3.0");
                }}
              >
                <option value="load">负载电流阶跃 (Load Step)</option>
                <option value="line">输入电压阶跃 (Line Step)</option>
              </select>
            </label>
            <label className="field">
              <span>{stepKind === "load" ? "突加电流 ΔI (A)" : "输入阶跃 ΔVin (V)"}</span>
              <input
                type="text"
                className="input numeric"
                value={stepDelta}
                onChange={(e) => setStepDelta(e.target.value)}
                placeholder={stepKind === "load" ? "1.0" : "3.0"}
              />
            </label>
            <label className="field">
              <span>脉宽 / 恢复窗</span>
              <input
                type="text"
                className="input numeric"
                value={stepWidth}
                onChange={(e) => setStepWidth(e.target.value)}
                placeholder="300u"
              />
            </label>
            <label className="field">
              <span>边沿时间 / 恢复容差 (%)</span>
              <div className="btn-group">
                <input
                  type="text"
                  className="input numeric"
                  style={{ width: 70 }}
                  aria-label="边沿时间"
                  value={stepEdge}
                  onChange={(e) => setStepEdge(e.target.value)}
                />
                <input
                  type="number"
                  step="0.1"
                  min={0.1}
                  max={10}
                  className="input numeric"
                  style={{ width: 64 }}
                  aria-label="恢复容差 (%)"
                  value={stepBandPct}
                  onChange={(e) => setStepBandPct(e.target.value)}
                />
              </div>
            </label>
          </div>

          <div className="row" style={{ marginBottom: 8 }}>
            <span className="muted">
              从 POP 稳态开始。恢复时间按最后一次回到容差带计算，需持续至少一个开关周期至观测结束。
            </span>
            <button
              type="button"
              className="btn primary"
              onClick={() => void runStep()}
              disabled={stepBusy || !circuit}
            >
              <Play size={14} /> {stepBusy ? "动态阶跃仿真中…" : "运行阶跃测试"}
            </button>
          </div>

          {stepErr && <div className="alert-err">{stepErr}</div>}

          {stepRes && (
            <div className="sweep-results">
              <div className="stab-summary-grid">
                <div className="metric-card">
                  <span className="m-label">最大下冲 ΔV_dip</span>
                  <strong className={`m-val numeric ${stepRes.undershoot_pct < 3 ? "c4" : "c3"}`}>
                    {formatSI(stepRes.undershoot_v, "V", 3)} ({stepRes.undershoot_pct.toFixed(2)}%)
                  </strong>
                  <span className="muted numeric">基准 {stepRes.vout_pre_v.toFixed(4)} V</span>
                </div>
                <div className="metric-card">
                  <span className="m-label">突加过冲 / 卸荷回弹</span>
                  <strong className="m-val numeric">
                    {formatSI(stepRes.overshoot_v, "V", 3)} / {formatSI(stepRes.recovery_overshoot_v, "V", 3)}
                  </strong>
                  <span className="muted numeric">
                    耗时 {stepRes.elapsed_ms.toFixed(1)} ms
                  </span>
                </div>
                <div className="metric-card">
                  <span className="m-label">恢复时间 t_settle ({stepBandPct}%)</span>
                  <strong className="m-val numeric c2">
                    {settlingLabel(stepRes.settle_time_s)}
                  </strong>
                  <span className="muted numeric">
                    卸荷恢复{" "}
                    {settlingLabel(stepRes.recovery_settle_time_s)}
                  </span>
                </div>
                <div className="metric-card">
                  <span className="m-label">电感电流谷 ~ 峰</span>
                  <strong className="m-val numeric">
                    {stepRes.il_min_a.toFixed(2)} ~ {stepRes.il_peak_a.toFixed(2)} A
                  </strong>
                  <span className="muted numeric">{stepRes.target_name}</span>
                </div>
              </div>

              {stepChartData && (
                <div className="sweep-chart-box" style={{ height: 220 }}>
                  <UplotChart
                    data={stepChartData}
                    series={stepSeries}
                    axes={stepAxes}
                    themeKey={themeKey}
                  />
                </div>
              )}
            </div>
          )}
        </>
      ) : (
        <>
          <div className="form-grid" style={{ marginBottom: 10 }}>
            <label className="field">
              <span>目标 Vout (V, 可选)</span>
              <input
                type="number"
                step="0.1"
                className="input numeric"
                value={optTargetVout}
                onChange={(e) => setOptTargetVout(e.target.value)}
                placeholder="保持现状"
              />
            </label>
            <label className="field">
              <span>最大纹波目标 (mV)</span>
              <input
                type="number"
                step="0.5"
                className="input numeric"
                value={optMaxRippleMv}
                onChange={(e) => setOptMaxRippleMv(e.target.value)}
                placeholder="5"
              />
            </label>
            <label className="field">
              <span>最低相位裕度 PM (°)</span>
              <input
                type="number"
                step="5"
                className="input numeric"
                value={optMinPm}
                onChange={(e) => setOptMinPm(e.target.value)}
                placeholder="55"
              />
            </label>
            <label className="field">
              <span>最低效率 η (%, 可选)</span>
              <input
                type="number"
                step="1"
                className="input numeric"
                value={optMinEff}
                onChange={(e) => setOptMinEff(e.target.value)}
                placeholder="不限"
              />
            </label>
          </div>

          <div className="mc-tol-grid" style={{ marginBottom: 10 }}>
            {optParams.map((r, idx) => (
              <div key={r.name} className={`mc-tol-item ${r.enabled ? "on" : ""}`}>
                <label className="check-row">
                  <input
                    type="checkbox"
                    checked={r.enabled}
                    onChange={(e) =>
                      setOptParams((prev) =>
                        prev.map((x, i) => (i === idx ? { ...x, enabled: e.target.checked } : x))
                      )
                    }
                  />
                  <span className="numeric" style={{ fontWeight: 600 }}>
                    {r.name}
                  </span>
                </label>
                <div className="btn-group">
                  <input
                    type="text"
                    className="input-xs numeric"
                    style={{ width: 58 }}
                    value={r.min}
                    onChange={(e) =>
                      setOptParams((prev) =>
                        prev.map((x, i) => (i === idx ? { ...x, min: e.target.value } : x))
                      )
                    }
                  />
                  <span className="muted">~</span>
                  <input
                    type="text"
                    className="input-xs numeric"
                    style={{ width: 58 }}
                    value={r.max}
                    onChange={(e) =>
                      setOptParams((prev) =>
                        prev.map((x, i) => (i === idx ? { ...x, max: e.target.value } : x))
                      )
                    }
                  />
                </div>
              </div>
            ))}
          </div>

          <div className="row" style={{ marginBottom: 8 }}>
            <span className="muted">与 AI/MCP 共享同一后端 rayon 并行多参数坐标寻优引擎</span>
            <button
              type="button"
              className="btn primary"
              onClick={() => void runOpt()}
              disabled={optBusy || !circuit}
            >
              <Sparkles size={14} /> {optBusy ? "并行寻优中…" : "开始并行优化"}
            </button>
          </div>

          {optErr && <div className="alert-err">{optErr}</div>}

          {optRes && (
            <div className="sweep-results">
              <div className="stab-summary-grid">
                <div className="metric-card">
                  <span className="m-label">纹波 Vpp (优化前 → 后)</span>
                  <strong className="m-val numeric c4">
                    {formatSI(optRes.before.vout_ripple_pp, "V", 3)} →{" "}
                    {formatSI(optRes.after.vout_ripple_pp, "V", 3)}
                  </strong>
                  <span className="muted numeric">
                    {optRes.evaluations} 次评估 · {optRes.elapsed_ms.toFixed(1)} ms
                  </span>
                </div>
                <div className="metric-card">
                  <span className="m-label">Vout / 效率</span>
                  <strong className="m-val numeric">
                    {optRes.after.vout_avg.toFixed(4)} V · {optRes.after.efficiency_pct.toFixed(2)}%
                  </strong>
                  <span className="muted numeric">
                    原 {optRes.before.vout_avg.toFixed(4)} V · {optRes.before.efficiency_pct.toFixed(2)}%
                  </span>
                </div>
                <div className="metric-card">
                  <span className="m-label">相位裕度 PM / |λ|max</span>
                  <strong className="m-val numeric">
                    {optRes.after.phase_margin_deg !== null
                      ? `${optRes.after.phase_margin_deg.toFixed(1)}°`
                      : "—"}{" "}
                    / {optRes.after.max_eig_mag.toFixed(3)}
                  </strong>
                  <span className="muted numeric">
                    原{" "}
                    {optRes.before.phase_margin_deg !== null
                      ? `${optRes.before.phase_margin_deg.toFixed(1)}°`
                      : "—"}
                  </span>
                </div>
              </div>

              <div className="row" style={{ flexWrap: "wrap", gap: 8 }}>
                <div className="muted numeric">
                  最优参数：
                  {optRes.best_params
                    .map(([k, v]) => `${k}=${formatSI(v, paramUnitHint(k), 4)}`)
                    .join(" · ")}
                </div>
                {optRes.optimized_circuit && onApplyCircuit && (
                  <button
                    type="button"
                    className="btn primary"
                    onClick={() => {
                      onApplyCircuit(optRes.optimized_circuit!);
                      onClose();
                    }}
                  >
                    <Check size={13} /> 一键应用最优参数到原理图
                  </button>
                )}
              </div>
            </div>
          )}
        </>
      )}
    </ModalDialog>
  );
}
