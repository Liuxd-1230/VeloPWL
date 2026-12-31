import { waveReady } from "../lib/wave";
import { useLayoutEffect, useRef, useMemo, useState } from "react";
import {
  Activity,
  BarChart3,
  Calculator,
  ChevronDown,
  ChevronUp,
  ChevronLeft,
  ChevronRight,
  Columns2,
  Download,
  ExternalLink,
  Layers,
  Maximize2,
  Minimize2,
  Plus,
  RefreshCw,
  Rows2,
  Ruler,
  ShieldCheck,
  SlidersHorizontal,
  Waves,
  X,
  Zap,
} from "lucide-react";
import type uPlot from "uplot";
import type {
  AcMode,
  AcResponse,
  CircuitIR,
  PopResponse,
  StabilityReport,
  TraceSpec,
  TransientConfig,
  TransientResponse,
} from "../types";
import {
  extractCompStateFromElement,
  predictLoopClient,
  recoverPlantPoints,
  type CompDesignState,
} from "../lib/compensator";
import { acPhaseHeaderSummary } from "../lib/acPhaseSummary";
import { computeFftSpectrum } from "../lib/fft";
import { formatFreq, formatSI, formatTime, parseSIInput } from "../lib/format";
import { evalMathExpression, inferExprUnit } from "../lib/mathExpr";
import { CompensatorDesigner, type CompPickTarget } from "./CompensatorDesigner";
import { UplotChart, type ChartAxisSpec, type ChartSeriesSpec } from "./UplotChart";

interface WaveformDockProps {
  open: boolean;
  height: number;
  tab: "scope" | "bode" | "stability";
  scopeSource: "pop" | "transient";
  pop: PopResponse | null;
  transient: TransientResponse | null;
  ac: AcResponse | null;
  stability: StabilityReport | null;
  busyStability: boolean;
  traces: TraceSpec[];
  paneCount: number;
  themeKey: string;
  busyTransient: boolean;
  showMetricsSidebar: boolean;
  popCycles: number;
  circuitName?: string;
  transientCfg: TransientConfig;
  acOpts: {
    mode: AcMode;
    sourceId: string;
    outputNode: string;
    fStart: number;
    fStop: number;
    pointsPerDecade: number;
  };
  vsourceIds: string[];
  bodeNodeOptions: string[];
  hasControlLoop: boolean;
  circuit: CircuitIR | null;
  overrides: Record<string, number>;
  compDesignerOpen: boolean;
  onCompDesignerOpenChange: (open: boolean) => void;
  onApplyCompensator: (state: CompDesignState) => void;
  onInsertBodeKit?: () => void;
  onOpenStepTest?: () => void;
  onAskGuide?: (prompt: string) => void;
  fullPage?: boolean;
  onToggleFullPage?: () => void;
  onPopoutWindow?: () => void;
  onToggleOpen: () => void;
  onResize: (h: number) => void;
  onTabChange: (t: "scope" | "bode" | "stability") => void;
  onRefreshStability: () => void;
  onScopeSourceChange: (src: "pop" | "transient") => void;
  onToggleTrace: (id: string) => void;
  onRemoveTrace: (id: string) => void;
  onCycleTracePane: (id: string) => void;
  onAddMathTrace: (expr: string, label: string, pane: number) => void;
  onSplitAllPanes: () => void;
  onMergeAllPanes: () => void;
  onAddPane: () => void;
  onTransientCfgChange: (next: TransientConfig) => void;
  onRunTransient: (cfgOverride?: TransientConfig) => void;
  onAcOptsChange: (next: {
    mode: AcMode;
    sourceId: string;
    outputNode: string;
    fStart: number;
    fStop: number;
    pointsPerDecade: number;
  }) => void;
  onRunAc: (optsOverride?: {
    mode: AcMode;
    sourceId: string;
    outputNode: string;
    fStart: number;
    fStop: number;
    pointsPerDecade: number;
  }) => void;
}

function adaptiveAxisLabels(splits: number[], unit: string, minDigits = 2): string[] {
  let step = Infinity;
  for (let i = 1; i < splits.length; i++) {
    const d = Math.abs(splits[i] - splits[i - 1]);
    if (d > 0 && d < step) step = d;
  }
  const digits =
    Number.isFinite(step) && step > 0
      ? Math.min(6, Math.max(minDigits, Math.ceil(-Math.log10(step)) + 1))
      : minDigits;
  return splits.map((v) => (unit ? `${v.toFixed(digits)} ${unit}` : v.toFixed(digits)));
}

function adaptiveTimeLabels(splits: number[]): string[] {
  if (splits.length === 0) return [];
  let step = Infinity;
  for (let i = 1; i < splits.length; i++) {
    const d = Math.abs(splits[i] - splits[i - 1]);
    if (d > 0 && d < step) step = d;
  }
  const maxAbs = splits.reduce((m, v) => Math.max(m, Math.abs(v)), 0);
  // Choose a single consistent SI unit for the axis based on maxAbs
  const unitSpec =
    maxAbs >= 1
      ? { scale: 1, sym: "s" }
      : maxAbs >= 1e-3
        ? { scale: 1e-3, sym: "ms" }
        : maxAbs >= 1e-6
          ? { scale: 1e-6, sym: "µs" }
          : { scale: 1e-9, sym: "ns" };
  const stepScaled = Number.isFinite(step) ? step / unitSpec.scale : 1;
  const digits =
    stepScaled > 0 ? Math.min(5, Math.max(1, Math.ceil(-Math.log10(stepScaled)) + 1)) : 2;
  return splits.map((v) => `${(v / unitSpec.scale).toFixed(digits)} ${unitSpec.sym}`);
}

const LOG_FREQ_AXIS: ChartAxisSpec = {
  scale: "x",
  side: 2,
  size: 26,
  values: (_u, splits) =>
    splits.map((v) => {
      const hz = Math.pow(10, v);
      if (hz >= 1e6) return `${(hz / 1e6).toFixed(1).replace(/\.0$/, "")}M`;
      if (hz >= 1e3) return `${(hz / 1e3).toFixed(1).replace(/\.0$/, "")}k`;
      return `${Math.round(hz)}`;
    }),
};

const TRACE_COLORS = [
  { css: "--ch1", fb: "#facc15" },
  { css: "--ch2", fb: "#22d3ee" },
  { css: "--ch4", fb: "#34d399" },
  { css: "--ch3", fb: "#f472b6" },
];

function unitOfTrace(tr: TraceSpec): string {
  if (tr.kind === "math") return inferExprUnit(tr.expr);
  if (tr.expr.startsWith("v(")) return "V";
  if (tr.expr.startsWith("i(")) return "A";
  return "";
}

export function WaveformDock({
  open,
  height,
  tab,
  scopeSource,
  pop,
  transient,
  ac,
  stability,
  busyStability,
  traces,
  paneCount,
  themeKey,
  busyTransient,
  showMetricsSidebar,
  popCycles,
  circuitName,
  transientCfg,
  acOpts,
  vsourceIds,
  bodeNodeOptions,
  hasControlLoop,
  circuit,
  overrides,
  compDesignerOpen,
  onCompDesignerOpenChange,
  onApplyCompensator,
  onInsertBodeKit,
  onOpenStepTest,
  onAskGuide,
  fullPage = false,
  onToggleFullPage,
  onPopoutWindow,
  onToggleOpen,
  onResize,
  onTabChange,
  onRefreshStability,
  onScopeSourceChange,
  onToggleTrace,
  onRemoveTrace,
  onCycleTracePane,
  onAddMathTrace,
  onSplitAllPanes,
  onMergeAllPanes,
  onAddPane,
  onTransientCfgChange,
  onRunTransient,
  onAcOptsChange,
  onRunAc,
}: WaveformDockProps) {
  const [scopeIdx, setScopeIdx] = useState<number | null>(null);
  const [lastScopeIdx, setLastScopeIdx] = useState<number | null>(null);
  const [bodeIdx, setBodeIdx] = useState<number | null>(null);
  const [lastBodeIdx, setLastBodeIdx] = useState<number | null>(null);
  const [compPickTarget, setCompPickTarget] = useState<CompPickTarget>("fZ1");
  const existingCompEl = useMemo(
    () => circuit?.elements.find((e) => e.kind === "compensator") ?? null,
    [circuit]
  );
  const effectiveParamsMap = useMemo(
    () => ({ ...(circuit?.parameters ?? {}), ...overrides }),
    [circuit, overrides]
  );
  const existingCompState = useMemo(
    () => (existingCompEl ? extractCompStateFromElement(existingCompEl, effectiveParamsMap) : null),
    [existingCompEl, effectiveParamsMap]
  );
  const [compDraft, setCompDraft] = useState<CompDesignState>(() =>
    extractCompStateFromElement(existingCompEl, effectiveParamsMap)
  );
  const [syncedCompKey, setSyncedCompKey] = useState<string>("");
  const currentCompKey = `${circuit?.meta?.name ?? ""}:${existingCompEl?.id ?? ""}:${JSON.stringify(existingCompState)}`;
  if (currentCompKey !== syncedCompKey) {
    setSyncedCompKey(currentCompKey);
    if (existingCompState) setCompDraft(existingCompState);
  }

  const handleBodeCursor = (idx: number | null) => {
    setBodeIdx(idx);
    if (idx !== null) setLastBodeIdx(idx);
  };

  const handleBodeClickForComp = () => {
    if (!compDesignerOpen || !compPickTarget || !ac?.points?.length || lastBodeIdx === null) return;
    const pt = ac.points[Math.min(ac.points.length - 1, Math.max(0, lastBodeIdx))];
    if (!pt) return;
    const f = Number(pt.freqHz.toPrecision(4));
    setCompDraft((prev) => {
      if (compPickTarget === "fUgf") return { ...prev, fUgf: f };
      if (compPickTarget === "fZ1") return { ...prev, fZ1: f, fP1: Math.max(prev.fP1, f * 1.1) };
      if (compPickTarget === "fP1") return { ...prev, fP1: Math.max(f, prev.fZ1 * 1.05) };
      if (compPickTarget === "fZ2") return { ...prev, fZ2: f, fP2: Math.max(prev.fP2, f * 1.1) };
      if (compPickTarget === "fP2") return { ...prev, fP2: Math.max(f, prev.fZ2 * 1.05) };
      return prev;
    });
  };
  const [showRuler, setShowRuler] = useState(false);
  const [showFft, setShowFft] = useState(false);
  const [fftTraceId, setFftTraceId] = useState<string>("");
  const [fftIdx, setFftIdx] = useState<number | null>(null);
  const [cursorA, setCursorA] = useState<number | null>(null);
  const [cursorB, setCursorB] = useState<number | null>(null);
  const [nextCursorSlot, setNextCursorSlot] = useState<"A" | "B">("A");
  const [showCalc, setShowCalc] = useState(false);

  const handleScopeCursor = (idx: number | null) => {
    setScopeIdx(idx);
    if (idx !== null) setLastScopeIdx(idx);
  };

  const handlePlotClickForRuler = () => {
    if (!showRuler || lastScopeIdx === null) return;
    if (nextCursorSlot === "A") {
      setCursorA(lastScopeIdx);
      setNextCursorSlot("B");
    } else {
      setCursorB(lastScopeIdx);
      setNextCursorSlot("A");
    }
  };
  const [mathExpr, setMathExpr] = useState("v(sw) * i(S1)");
  const [mathLabel, setMathLabel] = useState("");
  const [mathErr, setMathErr] = useState<string | null>(null);
  const [bodeLayout, setBodeLayout] = useState<"side" | "stack">("side");

  // Local text drafts for SI transient inputs
  const [tStartText, setTStartText] = useState(formatSI(transientCfg.tStart, "", 3));
  const [tEndText, setTEndText] = useState(formatSI(transientCfg.tEnd, "", 3));
  const [hMaxText, setHMaxText] = useState(formatSI(transientCfg.hMax, "", 3));

  // Sync draft text when switching example changes transientCfg
  useMemo(() => {
    setTStartText(transientCfg.tStart === 0 ? "0" : formatSI(transientCfg.tStart, "", 3));
    setTEndText(formatSI(transientCfg.tEnd, "", 3));
    setHMaxText(formatSI(transientCfg.hMax, "", 3));
  }, [transientCfg.tStart, transientCfg.tEnd, transientCfg.hMax]);

  const tiledPopWave = useMemo(() => {
    const wf = pop?.waveform;
    if (!wf?.t?.length) return wf;
    const nCycles = Math.max(1, Math.min(20, Math.round(popCycles || 5)));
    if (nCycles === 1 || wf.t.length < 2) return wf;
    const t0 = wf.t[0];
    const period = wf.t[wf.t.length - 1] - t0;
    if (!(period > 0)) return wf;

    const len = wf.t.length;
    const tOut: number[] = [];
    const voutOut: number[] = [];
    const ilOut: number[] = [];
    const iinOut: number[] = [];
    const probeEntries = Object.entries(wf.probes ?? {}).filter(
      ([, arr]) => Array.isArray(arr) && arr.length === len
    );
    const probesOut: Record<string, number[]> = {};
    for (const [k] of probeEntries) probesOut[k] = [];

    for (let c = 0; c < nCycles; c++) {
      const start = c === 0 ? 0 : 1;
      const offset = c * period;
      for (let i = start; i < len; i++) {
        tOut.push(wf.t[i] - t0 + offset);
        voutOut.push(wf.vout[i]);
        ilOut.push(wf.il[i]);
        iinOut.push(wf.iin[i]);
        for (const [k, arr] of probeEntries) {
          probesOut[k].push(arr[i]);
        }
      }
    }
    return {
      ...wf,
      t: tOut,
      vout: voutOut,
      il: ilOut,
      iin: iinOut,
      probes: probesOut,
    };
  }, [pop?.waveform, popCycles]);

  const activeWave = scopeSource === "pop" ? tiledPopWave : transient?.waveform;
  const activeMetrics = scopeSource === "pop" ? pop?.metrics : transient?.metrics;

  // Build unified map of all raw probe series available in activeWave
  const seriesMap = useMemo<Record<string, number[]>>(() => {
    const m: Record<string, number[]> = {};
    if (!activeWave?.t?.length) return m;
    m["v(vout)"] = activeWave.vout;
    m["i(L1)"] = activeWave.il;
    m["i(V1)"] = activeWave.iin;
    if (activeWave.probes) {
      for (const [k, v] of Object.entries(activeWave.probes)) {
        if (Array.isArray(v) && v.length === activeWave.t.length) {
          m[k] = v;
        }
      }
    }
    return m;
  }, [activeWave]);

  // Resolve each trace into numeric arrays
  const resolvedTraces = useMemo(() => {
    const len = activeWave?.t?.length ?? 0;
    return traces.map((tr, idx) => {
      const color = TRACE_COLORS[idx % TRACE_COLORS.length];
      if (!len) return { trace: tr, color, values: null as number[] | null, error: null as string | null };
      if (tr.kind === "probe") {
        const arr = seriesMap[tr.expr] ?? null;
        return {
          trace: tr,
          color,
          values: arr,
          error: arr ? null : `等待采样 ${tr.expr}`,
        };
      }
      const ev = evalMathExpression(tr.expr, seriesMap, activeWave!.t);
      return { trace: tr, color, values: ev.values, error: ev.error };
    });
  }, [traces, seriesMap, activeWave]);

  // Group traces by pane index (0..paneCount-1)
  const panes = useMemo(() => {
    const tArr = activeWave?.t ?? [];
    const list: Array<{
      paneIdx: number;
      items: typeof resolvedTraces;
      data: uPlot.AlignedData | null;
      series: ChartSeriesSpec[];
      axes: ChartAxisSpec[];
    }> = [];

    for (let p = 0; p < paneCount; p++) {
      const items = resolvedTraces.filter((r) => r.trace.pane === p && r.trace.enabled);
      const ready = items.filter((r) => r.values && r.values.length === tArr.length);

      if (tArr.length === 0 || ready.length === 0) {
        list.push({ paneIdx: p, items, data: null, series: [], axes: [] });
        continue;
      }

      // Collect distinct physical units in this pane (up to 2 Y axes: left & right)
      const units: string[] = [];
      for (const r of ready) {
        const u = unitOfTrace(r.trace);
        if (!units.includes(u)) units.push(u);
      }
      const primaryUnit = units[0] ?? "";
      const secondaryUnit = units[1];

      const cols: number[][] = [tArr];
      const series: ChartSeriesSpec[] = [];
      for (const r of ready) {
        cols.push(r.values!);
        const u = unitOfTrace(r.trace);
        const scaleKey = secondaryUnit !== undefined && u === secondaryUnit ? "y2" : "y1";
        series.push({
          label: r.trace.label,
          colorVar: r.color.css,
          fallbackColor: r.color.fb,
          scale: scaleKey,
          width: 1.55,
          dash: r.trace.expr.startsWith("s(") ? [5, 3] : undefined,
        });
      }

      const axes: ChartAxisSpec[] = [
        {
          scale: "x",
          side: 2,
          size: p === paneCount - 1 ? 26 : 18,
          values: (_u, splits) =>
            p === paneCount - 1 ? adaptiveTimeLabels(splits) : splits.map(() => ""),
        },
        {
          scale: "y1",
          side: 3,
          size: 82,
          values: (_u, splits) => adaptiveAxisLabels(splits, primaryUnit, 2),
        },
      ];
      if (secondaryUnit !== undefined) {
        axes.push({
          scale: "y2",
          side: 1,
          size: 60,
          values: (_u, splits) => adaptiveAxisLabels(splits, secondaryUnit, 2),
        });
      }

      list.push({
        paneIdx: p,
        items,
        data: cols as unknown as uPlot.AlignedData,
        series,
        axes,
      });
    }
    return list;
  }, [resolvedTraces, paneCount, activeWave]);

  const plantPointsForComp = useMemo(
    () => recoverPlantPoints(ac?.points ?? [], ac?.mode, existingCompState),
    [ac?.points, ac?.mode, existingCompState]
  );

  const predictedLoop = useMemo(
    () => predictLoopClient(compDraft, plantPointsForComp),
    [compDraft, plantPointsForComp]
  );

  const bodeMagData = useMemo<uPlot.AlignedData | null>(() => {
    if (!ac?.points?.length) return null;
    const xs = ac.points.map((p) => Math.log10(p.freqHz));
    const cur = ac.points.map((p) => p.magDb);
    if (compDesignerOpen && predictedLoop.loopMagDb.length === ac.points.length) {
      return [xs, cur, predictedLoop.loopMagDb];
    }
    return [xs, cur];
  }, [ac, compDesignerOpen, predictedLoop]);

  const bodePhaseData = useMemo<uPlot.AlignedData | null>(() => {
    if (!ac?.points?.length) return null;
    const xs = ac.points.map((p) => Math.log10(p.freqHz));
    const cur = ac.points.map((p) => p.phaseDeg);
    if (compDesignerOpen && predictedLoop.loopPhaseDeg.length === ac.points.length) {
      return [xs, cur, predictedLoop.loopPhaseDeg];
    }
    return [xs, cur];
  }, [ac, compDesignerOpen, predictedLoop]);

  const acModeNow = ac?.mode ?? acOpts.mode;
  const isZoutMode = acModeNow === "zout";
  const isGvgMode = acModeNow === "gvg";
  const magUnit = isZoutMode ? "dBΩ" : "dB";
  const peakPoint = ac?.points?.length
    ? ac.points.reduce((best, p) => (p.magDb > best.magDb ? p : best), ac.points[0])
    : null;
  const dbToLin = (db: number) => Math.pow(10, db / 20);

  const bodeMagSeries = useMemo<ChartSeriesSpec[]>(
    () =>
      compDesignerOpen
        ? [
            { label: `当前 |G| (${magUnit})`, colorVar: "--ch1", fallbackColor: "#facc15", scale: "dB" },
            {
              label: "预测补偿 |T_new| (dB)",
              colorVar: "--ch4",
              fallbackColor: "#34d399",
              scale: "dB",
              dash: [5, 3],
            },
          ]
        : [{ label: `Mag (${magUnit})`, colorVar: "--ch1", fallbackColor: "#facc15", scale: "dB" }],
    [compDesignerOpen, magUnit]
  );

  const bodePhaseSeries = useMemo<ChartSeriesSpec[]>(
    () =>
      compDesignerOpen
        ? [
            { label: "当前 ∠G (°)", colorVar: "--ch2", fallbackColor: "#22d3ee", scale: "deg" },
            {
              label: "预测补偿 ∠T_new (°)",
              colorVar: "--ch4",
              fallbackColor: "#34d399",
              scale: "deg",
              dash: [5, 3],
            },
          ]
        : [{ label: "Phase (°)", colorVar: "--ch2", fallbackColor: "#22d3ee", scale: "deg" }],
    [compDesignerOpen]
  );

  const bodeMagAxes = useMemo<ChartAxisSpec[]>(
    () => [
      LOG_FREQ_AXIS,
      { scale: "dB", side: 3, size: 58, values: (_u, s) => s.map((v) => `${v.toFixed(0)} ${magUnit}`) },
    ],
    [magUnit]
  );

  const bodePhaseAxes = useMemo<ChartAxisSpec[]>(
    () => [
      LOG_FREQ_AXIS,
      { scale: "deg", side: 3, size: 54, values: (_u, s) => s.map((v) => `${v.toFixed(0)}°`) },
    ],
    []
  );

  const activeFftTrace = useMemo(() => {
    const ready = resolvedTraces.filter((r) => r.trace.enabled && r.values && r.values.length >= 8);
    if (ready.length === 0) return null;
    return ready.find((r) => r.trace.id === fftTraceId) ?? ready[0];
  }, [resolvedTraces, fftTraceId]);

  const fftResult = useMemo(() => {
    if (!showFft || !activeWave?.t?.length || !activeFftTrace?.values) return null;
    return computeFftSpectrum(activeWave.t, activeFftTrace.values, 2048);
  }, [showFft, activeWave, activeFftTrace]);

  const fftData = useMemo<uPlot.AlignedData | null>(() => {
    if (!fftResult) return null;
    // Focus up to 12x fundamental (or full Nyquist if no fundamental) for crystal-clear harmonic reading
    const fMax = fftResult.fundamentalHz ? Math.min(fftResult.fsHz / 2, fftResult.fundamentalHz * 10) : fftResult.fsHz / 2;
    const xs: number[] = [];
    const ys: number[] = [];
    for (let i = 0; i < fftResult.freqHz.length; i++) {
      if (fftResult.freqHz[i] > fMax) break;
      xs.push(fftResult.freqHz[i]);
      ys.push(fftResult.magDb[i]);
    }
    return xs.length >= 2 ? [xs, ys] : null;
  }, [fftResult]);

  const fftSeries = useMemo<ChartSeriesSpec[]>(
    () => [
      {
        label: activeFftTrace ? `|FFT(${activeFftTrace.trace.label})| (dB)` : "FFT (dB)",
        colorVar: activeFftTrace?.color.css ?? "--ch2",
        fallbackColor: activeFftTrace?.color.fb ?? "#22d3ee",
        scale: "dB",
      },
    ],
    [activeFftTrace]
  );

  const fftAxes = useMemo<ChartAxisSpec[]>(
    () => [
      { scale: "x", side: 2, size: 26, values: (_u, s) => s.map((v) => formatFreq(v)) },
      { scale: "dB", side: 3, size: 58, values: (_u, s) => s.map((v) => `${v.toFixed(0)} dB`) },
    ],
    []
  );

  const bodeEmptyText = useMemo(() => {
    if (!ac) return "点击「运行 (R)」或「扫频」获取开关电路直接 AC 波特图";
    if (ac.points.length > 0) return "等待 AC 扫频数据";
    const codes = (ac.diagnostics ?? []).map((d) => d.code);
    if (codes.includes("AC-NO-POP")) {
      return "无法扫出波特图：当前电路 POP 周期稳态未收敛（可能处于失稳、次谐波震荡或无开关周期状态），请先调整参数使电路稳定。";
    }
    if (codes.includes("AC-GAMMA-FAIL")) {
      return "无法扫出 Gvd：当前闭环电路开关由控制信号驱动（无开环固定占空比），请切换上方模式为「T(s) 环路增益」或「Gvr」。";
    }
    if (codes.includes("AC-GAMMA-V-FAIL")) {
      return "无法扫出波特图：未找到所选 ~AC 激励电压源，请在工具栏「~AC源」选择有效电源（如 VREF 或 V1）。";
    }
    if (codes.includes("AC-LOOP-POLE")) {
      return "无法扫出 T(s)：低频处 1 − H·Gvr 接近奇异，请适当提高 fStart（如 50 Hz）后重试。";
    }
    const firstMsg = ac.diagnostics?.[0]?.message;
    return firstMsg
      ? `无法扫出波特图：${firstMsg}`
      : "当前模式下无有效 AC 扫频点，请检查传递函数模式与激励源设置。";
  }, [ac]);

  const bodeCursorPoint =
    ac?.points && bodeIdx !== null && bodeIdx < ac.points.length ? ac.points[bodeIdx] : null;

  function commitTransientControls(partial?: Partial<TransientConfig>) {
    const ts = parseSIInput(tStartText);
    const te = parseSIInput(tEndText);
    const hm = parseSIInput(hMaxText);
    const next: TransientConfig = {
      ...transientCfg,
      ...(ts !== null && ts >= 0 ? { tStart: ts } : {}),
      ...(te !== null && te > 0 ? { tEnd: te } : {}),
      ...(hm !== null && hm > 0 ? { hMax: hm } : {}),
      ...(partial ?? {}),
    };
    onTransientCfgChange(next);
    onRunTransient(next);
  }

  function handleAddMath() {
    const expr = mathExpr.trim();
    if (!expr) {
      setMathErr("请输入表达式");
      return;
    }
    setMathErr(null);
    onAddMathTrace(expr, mathLabel.trim() || expr, Math.max(0, paneCount - 1));
    setMathLabel("");
  }

  function exportCsv() {
    const base = (circuitName || "velopwl").replace(/[^a-zA-Z0-9_-]+/g, "_");
    let csv = "";
    let filename = `${base}.csv`;
    if (tab === "bode" && ac?.points?.length) {
      filename = `${base}_bode.csv`;
      csv = "freq_hz,mag_db,phase_deg,re,im\n" +
        ac.points.map((p) => `${p.freqHz},${p.magDb},${p.phaseDeg},${p.re},${p.im}`).join("\n");
    } else if (activeWave?.t?.length) {
      filename = `${base}_${scopeSource}.csv`;
      const activeList = resolvedTraces.filter(
        (r) => r.trace.enabled && r.values && r.values.length === activeWave.t.length
      );
      const header = ["t_s", ...activeList.map((r) => `"${r.trace.label.replaceAll('"', '""')} [${unitOfTrace(r.trace) || "1"}]"`)].join(",");
      const rows = activeWave.t.map((t, i) =>
        [t, ...activeList.map((r) => r.values![i])].join(",")
      );
      csv = `${header}\n${rows.join("\n")}`;
    } else {
      return;
    }
    const blob = new Blob([csv], { type: "text/csv;charset=utf-8" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = filename;
    a.click();
    URL.revokeObjectURL(url);
  }

  const effectiveOpen = fullPage || open;

  const tools = useRef<HTMLDivElement>(null);
  const [overflow, setOverflow] = useState({ left: false, right: false });
  useLayoutEffect(() => {
    const bar = tools.current;
    if (!bar) return;
    const sync = () => {
      const left = bar.scrollLeft > 1;
      const right = bar.scrollWidth - bar.clientWidth - bar.scrollLeft > 1;
      setOverflow(prev => prev.left === left && prev.right === right ? prev : {left, right});
    };
    bar.scrollLeft = 0;
    const resize = new ResizeObserver(sync);
    resize.observe(bar);
    for (const item of bar.children) resize.observe(item);
    bar.addEventListener("scroll", sync);
    sync();
    return () => { resize.disconnect(); bar.removeEventListener("scroll", sync); };
  }, [tab, effectiveOpen, fullPage, scopeSource]);
  const scrollTools = (direction: number) => {
    const bar = tools.current;
    if (bar) bar.scrollBy({left: direction * bar.clientWidth * 0.75,
      behavior: matchMedia("(prefers-reduced-motion: reduce)").matches ? "instant" : "smooth"});
  };

  return (
    <section
      className={`dock ${fullPage ? "dock-fullpage" : ""}`}
      style={fullPage ? undefined : { height: open ? height : 38 }}
    >
      {!fullPage && (
        <div
          className="dock-handle"
          role="separator"
          aria-orientation="horizontal"
          aria-label="调整底部示波器高度"
          onMouseDown={(e) => {
            e.preventDefault();
            const y0 = e.clientY;
            const h0 = height;
            const onMove = (ev: MouseEvent) => {
              const next = Math.max(190, Math.min(window.innerHeight - 140, h0 + y0 - ev.clientY));
              onResize(next);
            };
            const onUp = () => {
              window.removeEventListener("mousemove", onMove);
              window.removeEventListener("mouseup", onUp);
            };
            window.addEventListener("mousemove", onMove);
            window.addEventListener("mouseup", onUp);
          }}
        />
      )}

      {/* Row 1: Mode switcher + Trace controls / AC controls */}
      <div className="analysis-tools">
        {overflow.left && <button type="button" className="tool-scroll previous" aria-label="向左查看分析工具" onClick={() => scrollTools(-1)}><ChevronLeft size={16}/></button>}
      <div className="dock-head" ref={tools}>
        <div className="seg" role="tablist" aria-label="波形分析视图">
          <button
            type="button"
            role="tab"
            aria-selected={tab === "scope"}
            className={tab === "scope" ? "active" : ""}
            onClick={() => {
              onTabChange("scope");
              if (!open) onToggleOpen();
            }}
          >
            <Waves size={13} /> 示波器
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === "bode"}
            className={tab === "bode" ? "active" : ""}
            onClick={() => {
              onTabChange("bode");
              if (!open) onToggleOpen();
            }}
          >
            <Activity size={13} /> 波特图
          </button>
          <button
            type="button"
            role="tab"
            aria-selected={tab === "stability"}
            className={tab === "stability" ? "active" : ""}
            onClick={() => {
              onTabChange("stability");
              if (!open) onToggleOpen();
            }}
          >
            <ShieldCheck size={13} /> 稳定性
          </button>
        </div>

        {tab === "scope" ? (
          <>
            <div className="seg seg-sm" role="group" aria-label="波形数据源">
              <button
                type="button"
                className={scopeSource === "pop" ? "active" : ""}
                onClick={() => onScopeSourceChange("pop")}
                title={`POP 周期稳态（显示 ${popCycles} 个稳态开关周期，可在设置中调整）`}
              >
                POP 稳态 ({popCycles}T)
              </button>
              <button
                type="button"
                className={scopeSource === "transient" ? "active" : ""}
                onClick={() => {
                  onScopeSourceChange("transient");
                  if (!transient && !busyTransient) onRunTransient();
                }}
                title="瞬态仿真（可自定义时间窗、步长与点数）"
              >
                {busyTransient ? "瞬态中…" : "瞬态"}
              </button>
            </div>

            <div className="btn-group">
              <button
                type="button"
                className="btn btn-xs"
                onClick={onSplitAllPanes}
                title="每条曲线独立一个子图（同步时间轴）"
              >
                <Rows2 size={12} /> 分图
              </button>
              <button
                type="button"
                className="btn btn-xs"
                onClick={onMergeAllPanes}
                title="将所有曲线合并到同一子图"
              >
                <Layers size={12} /> 合图
              </button>
              <button
                type="button"
                className="btn btn-xs"
                onClick={onAddPane}
                title="新增一个空白 子图（点击曲线上的 P1/P2 可分配）"
              >
                <Plus size={12} /> 子图
              </button>
              <button
                type="button"
                className={`btn btn-xs ${showCalc ? "primary" : ""}`}
                onClick={() => setShowCalc((v) => !v)}
                title="打开波形计算器，输入数学表达式生成新曲线"
              >
                <Calculator size={12} /> ƒx
              </button>
              <button
                type="button"
                className={`btn btn-xs ${showRuler ? "primary" : ""}`}
                onClick={() => setShowRuler((v) => !v)}
                title="打开 A/B 双游标测量（Δt / 频率 / ΔY）"
              >
                <Ruler size={12} /> 标尺
              </button>
              <button
                type="button"
                className={`btn btn-xs ${showFft ? "primary" : ""}`}
                onClick={() => setShowFft((v) => !v)}
                title="切换 FFT 谐波与次谐波频谱分析"
              >
                <BarChart3 size={12} /> FFT
              </button>
              {onOpenStepTest && (
                <button
                  type="button"
                  className="btn btn-xs"
                  onClick={onOpenStepTest}
                  title="从 POP 稳态零启动直跑 Load/Line Step 动态阶跃测试"
                >
                  <Zap size={12} /> 阶跃
                </button>
              )}
              <button
                type="button"
                className="btn btn-xs"
                onClick={exportCsv}
                disabled={!activeWave?.t?.length}
                title="导出当前波形数据为 CSV 文件"
              >
                <Download size={12} /> CSV
              </button>
            </div>
          </>
        ) : tab === "bode" ? (
          <div className="ac-controls">
            <select
              className="input-xs"
              style={{ width: 124 }}
              aria-label="AC 传递函数模式"
              value={acOpts.mode}
              onChange={(e) => {
                const mode = e.target.value as AcMode;
                let sourceId = acOpts.sourceId;
                if (mode === "gvg") {
                  const vin = vsourceIds.find((id) => !id.toUpperCase().includes("REF") && !id.toUpperCase().startsWith("VAC")) ?? vsourceIds[0] ?? "V1";
                  sourceId = vin;
                } else if (mode === "loop_gain") {
                  const pref = vsourceIds.find((id) => id.toUpperCase().startsWith("VAC")) ?? vsourceIds.find((id) => id.toUpperCase().includes("REF")) ?? sourceId;
                  sourceId = pref;
                }
                const next = { ...acOpts, mode, sourceId };
                onAcOptsChange(next);
                onRunAc(next);
              }}
            >
              <option value="auto">AUTO (自动识别)</option>
              <option value="gvd">Gvd (占空比→输出)</option>
              {hasControlLoop && <option value="gvr">Gvr (参考→输出)</option>}
              {hasControlLoop && <option value="loop_gain">T(s) 环路增益</option>}
              <option value="gvg">Gvg (输入到输出)</option>
              <option value="zout">Zout (输出阻抗 Ω)</option>
            </select>

            {(acOpts.mode === "gvr" || acOpts.mode === "gvg" || acOpts.mode === "loop_gain" || (acOpts.mode === "auto" && hasControlLoop)) &&
              vsourceIds.length > 0 && (
                <label className="inline-field">
                  <span>~AC源</span>
                  <select
                    className="input-xs"
                    style={{ width: 72 }}
                    value={acOpts.sourceId}
                    onChange={(e) => {
                      const next = { ...acOpts, sourceId: e.target.value };
                      onAcOptsChange(next);
                      onRunAc(next);
                    }}
                  >
                    {(acOpts.mode === "loop_gain"
                      ? (() => {
                          const legal = vsourceIds.filter(
                            (id) =>
                              id.toUpperCase().startsWith("VAC") ||
                              id.toUpperCase().includes("REF") ||
                              circuit?.elements.some((el) => el.id === id && el.kind === "ac_source")
                          );
                          return legal.length > 0 ? legal : vsourceIds;
                        })()
                      : vsourceIds
                    ).map((id) => (
                      <option key={id} value={id}>
                        {id}
                      </option>
                    ))}
                  </select>
                </label>
              )}

            {bodeNodeOptions.length > 0 && (
              <label className="inline-field" title="选择 Bode 探针夹在电路中的哪个节点">
                <span>Bode探针</span>
                <select
                  className="input-xs"
                  style={{ width: 76 }}
                  value={acOpts.outputNode}
                  onChange={(e) => {
                    const next = { ...acOpts, outputNode: e.target.value };
                    onAcOptsChange(next);
                    onRunAc(next);
                  }}
                >
                  {bodeNodeOptions.map((n) => (
                    <option key={n} value={n}>
                      v({n})
                    </option>
                  ))}
                </select>
              </label>
            )}

            <label className="inline-field">
              <span>起始 Hz</span>
              <input
                type="number"
                className="input-xs numeric"
                value={acOpts.fStart}
                min={0.1}
                onChange={(e) =>
                  onAcOptsChange({ ...acOpts, fStart: Math.max(0.1, Number(e.target.value) || 10) })
                }
              />
            </label>
            <label className="inline-field">
              <span>截止 Hz</span>
              <input
                type="number"
                className="input-xs numeric"
                value={acOpts.fStop}
                min={10}
                onChange={(e) =>
                  onAcOptsChange({ ...acOpts, fStop: Math.max(10, Number(e.target.value) || 50000) })
                }
              />
            </label>
            <label className="inline-field">
              <span title="每十倍频程采样点数">点/十倍频</span>
              <input
                type="number"
                className="input-xs numeric"
                style={{ width: 48 }}
                value={acOpts.pointsPerDecade}
                min={5}
                max={200}
                onChange={(e) =>
                  onAcOptsChange({
                    ...acOpts,
                    pointsPerDecade: Math.max(5, Math.min(200, Number(e.target.value) || 60)),
                  })
                }
              />
            </label>
            <button type="button" className="btn btn-xs primary" onClick={() => onRunAc()}>
              扫频
            </button>
            <button
              type="button"
              className={`btn btn-xs ${compDesignerOpen ? "primary" : ""}`}
              onClick={() => onCompDesignerOpenChange(!compDesignerOpen)}
              title="打开 1~3 型补偿器零极点交互设计与运放 RC 电路预览二级菜单"
            >
              <SlidersHorizontal size={12} /> 补偿设计
            </button>
            {onInsertBodeKit &&
              hasControlLoop &&
              !circuit?.elements.some((e) => e.kind === "bode_probe") && (
                <button
                  type="button"
                  className="btn btn-xs"
                  onClick={onInsertBodeKit}
                  title="在反馈环路一键串联物理 AC 扰动源与双端 Bode 探针 (SIMPLIS 风格 Middlebrook T(s))"
                >
                  <Plus size={12} /> 环路套件
                </button>
              )}
            <button
              type="button"
              className="btn btn-xs"
              onClick={() => setBodeLayout((l) => (l === "side" ? "stack" : "side"))}
              title="切换幅频/相频并排或上下分图"
            >
              {bodeLayout === "side" ? <Rows2 size={12} /> : <Columns2 size={12} />}
            </button>
            <button
              type="button"
              className="btn btn-xs"
              onClick={exportCsv}
              disabled={!ac?.points?.length}
              title="导出波特图扫频数据为 CSV"
            >
              <Download size={12} /> CSV
            </button>
          </div>
        ) : (
          <div className="btn-group">
            <button
              type="button"
              className="btn btn-xs primary"
              disabled={busyStability}
              onClick={onRefreshStability}
            >
              <RefreshCw size={11} /> {busyStability ? "分析中…" : "重新分析"}
            </button>
            {stability && (
              <span className={`stab-inline-pill ${stability.overall_health}`}>
                {stability.overall_health === "HEALTHY"
                  ? "稳定"
                  : stability.overall_health === "MARGINAL"
                    ? "裕度偏低"
                    : "失稳 / 次谐波风险"}
              </span>
            )}
          </div>
        )}

        <span className="spacer" />

        {tab === "scope" && activeWave && scopeIdx !== null && scopeIdx < activeWave.t.length ? (
          <div className="cursor-bar numeric">
            <span>t={formatTime(activeWave.t[scopeIdx])}</span>
            {resolvedTraces
              .filter((r) => r.trace.enabled && r.values && scopeIdx < r.values.length)
              .slice(0, 4)
              .map((r) => (
                <span key={r.trace.id} style={{ color: `var(${r.color.css})` }}>
                  {r.trace.label}={formatSI(r.values![scopeIdx], unitOfTrace(r.trace), 4)}
                </span>
              ))}
          </div>
        ) : tab === "bode" && bodeCursorPoint ? (
          <div className="cursor-bar numeric">
            <span>f={formatFreq(bodeCursorPoint.freqHz)}</span>
            <span className="c1">Mag={bodeCursorPoint.magDb.toFixed(2)} {magUnit}</span>
            <span className="c2">Phase={bodeCursorPoint.phaseDeg.toFixed(1)}°</span>
          </div>
        ) : tab === "bode" && ac?.sourceLabel ? (
          <span className="muted numeric">
            {ac.sourceLabel} → v({ac.outputNode ?? "vout"})
          </span>
        ) : null}

        {onToggleFullPage && (
          <button
            type="button"
            className={`btn btn-xs ${fullPage ? "primary" : ""}`}
            onClick={onToggleFullPage}
            title={fullPage ? "返回上下分屏 (2)" : "单独分成整页查看波形与波特图 (3)"}
          >
            {fullPage ? <Minimize2 size={12} /> : <Maximize2 size={12} />}
            {fullPage ? "分屏" : "整页"}
          </button>
        )}

        {onPopoutWindow && !fullPage && (
          <button
            type="button"
            className="btn btn-xs"
            onClick={onPopoutWindow}
            title="在独立新窗口打开实时同步波形页（适合双屏）"
            aria-label="独立窗口打开波形"
          >
            <ExternalLink size={12} />
          </button>
        )}

        {!fullPage && (
          <button
            type="button"
            className="btn btn-xs"
            onClick={onToggleOpen}
            aria-expanded={open}
          >
            {open ? <ChevronDown size={14} /> : <ChevronUp size={14} />}
            {open ? "折叠" : "展开"}
          </button>
        )}
      </div>

        {overflow.right && <button type="button" className="tool-scroll next" aria-label="向右查看更多分析工具" onClick={() => scrollTools(1)}><ChevronRight size={16}/></button>}
      </div>

      {/* Sub-bar: Traces + Transient settings + Math Calculator */}
      {effectiveOpen && tab === "scope" && (
        <div className="dock-subbar">
          <div className="trace-list">
            {resolvedTraces.map(({ trace, color }) => (
              <div
                key={trace.id}
                className={`trace-chip ${trace.enabled ? "on" : ""}`}
                title={`${trace.kind === "math" ? "计算器公式" : "探针"}: ${trace.expr}`}
              >
                <button
                  type="button"
                  className="trace-toggle"
                  onClick={() => onToggleTrace(trace.id)}
                >
                  <span className="swatch" style={{ background: `var(${color.css})` }} />
                  <span>{trace.label}</span>
                </button>
                <button
                  type="button"
                  className="trace-pane-btn"
                  onClick={() => onCycleTracePane(trace.id)}
                  title="点击切换该曲线所在的 子图（实现自由分图/合图）"
                >
                  P{trace.pane + 1}
                </button>
                <button
                  type="button"
                  className="trace-del"
                  onClick={() => onRemoveTrace(trace.id)}
                  aria-label={`移除 ${trace.label}`}
                >
                  <X size={10} />
                </button>
              </div>
            ))}
          </div>

          {scopeSource === "transient" && (
            <div className="tran-controls">
              <label className="inline-field">
                <span>tStart</span>
                <input
                  className="input-xs numeric"
                  style={{ width: 54 }}
                  value={tStartText}
                  onChange={(e) => setTStartText(e.target.value)}
                  onKeyDown={(e) => e.key === "Enter" && commitTransientControls()}
                />
              </label>
              <label className="inline-field">
                <span>tEnd</span>
                <input
                  className="input-xs numeric"
                  style={{ width: 56 }}
                  value={tEndText}
                  onChange={(e) => setTEndText(e.target.value)}
                  onKeyDown={(e) => e.key === "Enter" && commitTransientControls()}
                />
              </label>
              <label className="inline-field">
                <span>hMax</span>
                <input
                  className="input-xs numeric"
                  style={{ width: 54 }}
                  value={hMaxText}
                  onChange={(e) => setHMaxText(e.target.value)}
                  onKeyDown={(e) => e.key === "Enter" && commitTransientControls()}
                />
              </label>
              <label className="inline-field">
                <span title="用后向欧拉与梯形法的差异估计局部误差">误差控制</span>
                <select className="input-xs" value={transientCfg.lteRelTol ?? 0}
                  onChange={e => commitTransientControls({ lteRelTol: Number(e.target.value) || undefined })}>
                  <option value={0}>关闭</option><option value={0.01}>1%</option>
                  <option value={0.001}>0.1%</option><option value={0.0001}>0.01%</option>
                </select>
              </label>
              <label className="inline-field">
                <span>窗口</span>
                <select
                  className="input-xs"
                  style={{ width: 88 }}
                  value={transientCfg.windowCycles}
                  onChange={(e) =>
                    commitTransientControls({ windowCycles: Number(e.target.value) })
                  }
                  title="仅查看末 N 周期可彻底消除长瞬态压缩造成的混叠拍频"
                >
                  <option value={0}>完整瞬态</option>
                  <option value={4}>末 4 周期</option>
                  <option value={8}>末 8 周期</option>
                  <option value={20}>末 20 周期</option>
                </select>
              </label>
              <label className="inline-field">
                <span>点数</span>
                <select
                  className="input-xs numeric"
                  style={{ width: 72 }}
                  value={transientCfg.maxPoints}
                  onChange={(e) =>
                    commitTransientControls({ maxPoints: Number(e.target.value) })
                  }
                >
                  <option value={2000}>2000</option>
                  <option value={6000}>6000</option>
                  <option value={15000}>15000</option>
                  <option value={0}>全量</option>
                </select>
              </label>
              {transient?.detectedFreqHz && (
                <span className="muted numeric" title="自动测得自激/实际开关频率">
                  fsw≈{formatFreq(transient.detectedFreqHz)}
                </span>
              )}
              <button
                type="button"
                className="btn btn-xs primary"
                disabled={busyTransient}
                onClick={() => commitTransientControls()}
              >
                应用
              </button>
              {activeWave?.nPoints !== undefined && (
                <span className="muted numeric">
                  {activeWave.nPoints}/{activeWave.sourcePoints} pts
                </span>
              )}
            </div>
          )}
        </div>
      )}

      {effectiveOpen && tab === "scope" && showRuler && activeWave && (
        <div className="calc-bar numeric">
          <span className="muted">A/B 标尺</span>
          <button
            type="button"
            className="btn btn-xs"
            disabled={lastScopeIdx === null}
            onClick={() => lastScopeIdx !== null && setCursorA(lastScopeIdx)}
          >
            设 A {cursorA !== null && cursorA < activeWave.t.length ? `(${formatTime(activeWave.t[cursorA])})` : ""}
          </button>
          <button
            type="button"
            className="btn btn-xs"
            disabled={lastScopeIdx === null}
            onClick={() => lastScopeIdx !== null && setCursorB(lastScopeIdx)}
          >
            设 B {cursorB !== null && cursorB < activeWave.t.length ? `(${formatTime(activeWave.t[cursorB])})` : ""}
          </button>
          {(cursorA !== null || cursorB !== null) && (
            <button
              type="button"
              className="btn btn-xs"
              onClick={() => {
                setCursorA(null);
                setCursorB(null);
              }}
            >
              清除
            </button>
          )}
          {cursorA !== null &&
          cursorB !== null &&
          cursorA < activeWave.t.length &&
          cursorB < activeWave.t.length ? (
            <>
              {(() => {
                const dt = activeWave.t[cursorB] - activeWave.t[cursorA];
                const freq = Math.abs(dt) > 1e-15 ? 1 / Math.abs(dt) : null;
                return (
                  <span className="c2">
                    Δt={formatTime(Math.abs(dt))}
                    {freq ? ` (${formatFreq(freq)})` : ""}
                  </span>
                );
              })()}
              {resolvedTraces
                .filter((r) => r.trace.enabled && r.values && cursorA < r.values.length && cursorB < r.values.length)
                .slice(0, 3)
                .map((r) => {
                  const dy = r.values![cursorB] - r.values![cursorA];
                  return (
                    <span key={r.trace.id} style={{ color: `var(${r.color.css})` }}>
                      Δ{r.trace.label}={formatSI(dy, unitOfTrace(r.trace), 3)}
                    </span>
                  );
                })}
            </>
          ) : (
            <span className="muted">点击波形两点（或悬停后点「设 A / 设 B」）测量 Δt · 频率 · 差值</span>
          )}
        </div>
      )}

      {effectiveOpen && tab === "scope" && showCalc && (
        <div className="calc-bar">
          <span className="muted">ƒx</span>
          <input
            type="text"
            className="input-xs numeric"
            style={{ width: 240 }}
            value={mathExpr}
            onChange={(e) => setMathExpr(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && handleAddMath()}
            placeholder="例如 v(sw) * i(S1) 或 v(vin) - v(vout)"
          />
          <input
            type="text"
            className="input-xs"
            style={{ width: 110 }}
            value={mathLabel}
            onChange={(e) => setMathLabel(e.target.value)}
            placeholder="曲线名（可选）"
          />
          <button type="button" className="btn btn-xs primary" onClick={handleAddMath}>
            添加计算曲线
          </button>
          <div className="btn-group">
            {[
              { label: "开关功率", expr: "v(sw) * i(S1)" },
              { label: "输入输出压差", expr: "v(vin) - v(vout)" },
              { label: "电流变化率", expr: "d/dt(i(L1))" },
              { label: "电荷", expr: "idt(i(L1))" },
              { label: "电感电流平方", expr: "i(L1) ^ 2" },
            ].map((q) => (
              <button
                key={q.label}
                type="button"
                className="btn btn-xs"
                onClick={() => setMathExpr(q.expr)}
              >
                {q.label}
              </button>
            ))}
          </div>
          {mathErr && <span className="c3 muted">{mathErr}</span>}
        </div>
      )}

      {effectiveOpen && (
        <div className="dock-body">
          {tab === "scope" ? (
            <>
              {showFft ? (
                <div className="multi-pane-stack">
                  <div className="dock-pane">
                    <div className="pane-bar">
                      <div style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
                        <span className="pane-id">FFT 频谱</span>
                        <select
                          className="input-xs numeric"
                          style={{ width: 112, height: 20 }}
                          aria-label="选择 FFT 通道"
                          value={activeFftTrace?.trace.id ?? ""}
                          onChange={(e) => setFftTraceId(e.target.value)}
                        >
                          {resolvedTraces
                            .filter((r) => r.trace.enabled && r.values)
                            .map((r) => (
                              <option key={r.trace.id} value={r.trace.id}>
                                {r.trace.label}
                              </option>
                            ))}
                        </select>
                      </div>
                      {fftResult && (
                        <div className="pane-traces numeric">
                          DC={formatSI(fftResult.dcValue, activeFftTrace ? unitOfTrace(activeFftTrace.trace) : "", 3)}
                          {fftResult.fundamentalHz ? ` · f1=${formatFreq(fftResult.fundamentalHz)}` : ""}
                          {fftResult.thdPct !== null ? ` · THD=${fftResult.thdPct.toFixed(1)}%` : ""}
                          {fftResult.subharmonicRelDb !== null
                            ? ` · f1/2=${fftResult.subharmonicRelDb.toFixed(1)} dBc`
                            : ""}
                          {fftIdx !== null && fftData && fftIdx < (fftData[0] as number[]).length
                            ? ` · 光标 ${formatFreq((fftData[0] as number[])[fftIdx])}: ${(fftData[1] as number[])[fftIdx].toFixed(1)} dB`
                            : ""}
                        </div>
                      )}
                    </div>
                    <UplotChart
                      data={fftData}
                      series={fftSeries}
                      axes={fftAxes}
                      themeKey={themeKey}
                      onCursorIndex={setFftIdx}
                      emptyText="需要至少 8 个波形采样点计算 FFT 频谱"
                    />
                  </div>
                </div>
              ) : (
              <div className="multi-pane-stack" onClick={handlePlotClickForRuler}>
                {scopeSource === "pop" && stability && !stability.floquet_stable && (
                  <div className="pop-unstable-banner">
                    <span>
                      {!pop?.converged || stability.max_floquet_mag < 1e-3 ? (
                        <>⚠ 当前电路 <strong>POP 未收敛或非固定周期拓扑</strong>（如 COT/变频电路），请切换至「瞬态」查看真实时域波形</>
                      ) : (
                        <>
                          ⚠ 当前 POP 为<strong>不稳定周期平衡点</strong>（|λ|max ={" "}
                          {stability.max_floquet_mag.toFixed(3)} ≥ 1），真实瞬态将会振荡发散
                        </>
                      )}
                    </span>
                    <div className="btn-group">
                      <button
                        type="button"
                        className="btn btn-xs"
                        onClick={(e) => {
                          e.stopPropagation();
                          onScopeSourceChange("transient");
                          onRunTransient();
                        }}
                      >
                        切「瞬态」查看波形
                      </button>
                      {onAskGuide && (
                        <button
                          type="button"
                          className="btn btn-xs"
                          onClick={(e) => {
                            e.stopPropagation();
                            onAskGuide(
                              "当前电路 POP 提示未收敛或不稳定，请结合画布与当前配置解释原因，并指导我如何排查或修复。"
                            );
                          }}
                        >
                          🧭 问向导
                        </button>
                      )}
                    </div>
                  </div>
                )}
                {panes.map((pane) => (
                  <div key={pane.paneIdx} className="dock-pane">
                    <div
                      className="pane-bar"
                      title="点击波形图后支持键盘操控：←/→ 平移 · +/- 缩放 · 0 复位"
                    >
                      <span className="pane-id">子图 {pane.paneIdx + 1}</span>
                      <span className="pane-traces numeric">
                        {pane.items.length > 0
                          ? pane.items.map((r) => r.trace.label).join(" · ")
                          : "空窗格"}
                      </span>
                    </div>
                    <UplotChart
                      data={pane.data}
                      series={pane.series}
                      axes={pane.axes}
                      themeKey={themeKey}
                      syncKey="velopwl-scope"
                      onCursorIndex={handleScopeCursor}
                      emptyText={
                        scopeSource === "transient"
                          ? "点击“应用”运行瞬态仿真，或用探针(P)点击连线/器件添加波形"
                          : "点击顶部“运行 (R)”查看 POP 稳态波形"
                      }
                    />
                  </div>
                ))}
              </div>
              )}

              {showMetricsSidebar && (scopeSource === "transient" ? transient : pop) && (
                <aside className="metrics-strip">
                  <div className="metric-card">
                    <span className="m-label">模式 / Vout 均值</span>
                    <strong className="m-val numeric">
                      <span className={activeMetrics?.mode === "CCM" ? "c4" : "c1"}>
                        {activeMetrics?.mode ?? "—"}
                      </span>
                      {" · "}
                      {activeMetrics ? `${activeMetrics.vout_avg.toFixed(4)} V` : "—"}
                    </strong>
                  </div>
                  <div className="metric-card">
                    <span className="m-label">纹波 Vpp</span>
                    <strong className="m-val numeric">
                      {activeMetrics ? formatSI(activeMetrics.vout_ripple_pp, "V", 3) : "—"}
                    </strong>
                  </div>
                  <div className="metric-card">
                    <span className="m-label">电感电流 IL (谷~峰)</span>
                    <strong className="m-val numeric">
                      {activeMetrics
                        ? `${activeMetrics.il_valley.toFixed(2)}~${activeMetrics.il_peak.toFixed(2)} A`
                        : "—"}
                    </strong>
                  </div>
                  <div className="metric-card">
                    <span className="m-label">效率 η / 功率</span>
                    <strong className="m-val numeric">
                      {activeMetrics && activeMetrics.efficiency_valid === false ? (
                        <span
                          className="muted"
                          title={
                            activeMetrics.window_status === "transient_discharge"
                              ? "当前窗口输出功率高于输入功率（储能电容/电感放电中），稳态效率不可用"
                              : "当前窗口未检测到稳态开关周期，稳态效率不可用"
                          }
                        >
                          非稳态 · {activeMetrics.p_out_w?.toFixed(2) ?? "0.00"}/
                          {activeMetrics.p_in_w?.toFixed(2) ?? "0.00"}W
                        </span>
                      ) : activeMetrics?.efficiency_pct !== undefined &&
                        activeMetrics.p_in_w &&
                        activeMetrics.p_in_w > 0 ? (
                        <>
                          <span className="c4">{activeMetrics.efficiency_pct.toFixed(2)}%</span>
                          {" · "}
                          {activeMetrics.p_out_w?.toFixed(2)}/{activeMetrics.p_in_w.toFixed(2)}W
                        </>
                      ) : (
                        "—"
                      )}
                    </strong>
                  </div>
                  <div className="metric-card">
                    <span className="m-label">
                      {activeMetrics?.loss_breakdown?.switch_sw_w &&
                      activeMetrics.loss_breakdown.switch_sw_w > 0
                        ? "损耗 (导通 / 开关 / D / 寄生)"
                        : "损耗 (SW / D / ESR+DCR)"}
                    </span>
                    <strong className="m-val numeric muted">
                      {activeMetrics?.loss_breakdown
                        ? activeMetrics.loss_breakdown.switch_sw_w &&
                          activeMetrics.loss_breakdown.switch_sw_w > 0
                          ? `${formatSI(activeMetrics.loss_breakdown.switch_cond_w, "W", 2)} / ${formatSI(activeMetrics.loss_breakdown.switch_sw_w, "W", 2)} / ${formatSI(activeMetrics.loss_breakdown.diode_cond_w, "W", 2)} / ${formatSI(activeMetrics.loss_breakdown.resistor_other_w, "W", 2)}`
                          : `${formatSI(activeMetrics.loss_breakdown.switch_cond_w, "W", 2)} / ${formatSI(activeMetrics.loss_breakdown.diode_cond_w, "W", 2)} / ${formatSI(activeMetrics.loss_breakdown.resistor_other_w, "W", 2)}`
                        : "—"}
                    </strong>
                  </div>
                </aside>
              )}
            </>
          ) : tab === "bode" ? (
            <>
              <div
                className={`bode-split ${bodeLayout === "stack" ? "is-stack" : ""} ${compDesignerOpen && compPickTarget ? "is-picking" : ""}`}
                onClick={handleBodeClickForComp}
              >
                {ac?.aliasedBeyondNyquist && ac.nyquistHz && (
                  <div className="pop-unstable-banner" style={{ gridColumn: "1 / -1" }}>
                    <span>
                      ⚠ 扫频上限超出半开关频率 Nyquist 极限 (fsw/2 ={" "}
                      <strong>{formatFreq(ac.nyquistHz)}</strong>
                      )：超出部分为离散采样混叠镜像，fc / PM / GM 仅在有效频带内提取。
                    </span>
                    <button
                      type="button"
                      className="btn btn-xs"
                      onClick={(e) => {
                        e.stopPropagation();
                        const safeStop = Math.max(1000, Math.floor((ac.nyquistHz! * 0.9) / 100) * 100);
                        const next = { ...acOpts, fStop: safeStop };
                        onAcOptsChange(next);
                        onRunAc(next);
                      }}
                    >
                      限制至 {formatFreq(ac.nyquistHz * 0.9)}
                    </button>
                  </div>
                )}
                <div className="dock-pane">
                  <div className="pane-bar" title="点击聚焦后支持 ←/→ 平移、+/- 缩放、0 复位">
                    <span className="pane-id">
                      {isZoutMode ? "输出阻抗 |Zout(jω)| (dBΩ)" : "幅频 |G(jω)| (dB)"}
                    </span>
                    <span className="pane-traces numeric">
                      {ac?.sourceLabel ? `${ac.sourceLabel} → v(${ac.outputNode ?? "vout"})` : ""}
                      {compDesignerOpen ? " · 实线=当前 / 虚线=补偿预测" : ""}
                      {compDesignerOpen && compPickTarget ? ` · 点击放置 ${compPickTarget}` : ""}
                    </span>
                    {onAskGuide && (!ac?.points?.length || ac?.outputNode?.toLowerCase().includes("ref")) && (
                      <button
                        type="button"
                        className="btn btn-xs"
                        style={{ marginLeft: 8 }}
                        onClick={(e) => {
                          e.stopPropagation();
                          onAskGuide(
                            "我当前在波特图页面，为什么扫不出波特图或曲线异常？请检查我的 ~AC 源、Bode 探针和电路状态，必要时直接帮我配好并解释原理。"
                          );
                        }}
                      >
                        🧭 问向导排查
                      </button>
                    )}
                  </div>
                  <UplotChart
                    data={bodeMagData}
                    series={bodeMagSeries}
                    axes={bodeMagAxes}
                    themeKey={themeKey}
                    syncKey="velopwl-bode"
                    onCursorIndex={handleBodeCursor}
                    emptyText={bodeEmptyText}
                  />
                </div>
                <div className="dock-pane">
                  <div className="pane-bar">
                    <span className="pane-id">相频 ∠G(jω) (°)</span>
                    <span className="pane-traces numeric">
                      {acPhaseHeaderSummary(acModeNow, ac)}
                      {compDesignerOpen ? " · 实线=当前 / 虚线=补偿预测" : ""}
                    </span>
                  </div>
                  <UplotChart
                    data={bodePhaseData}
                    series={bodePhaseSeries}
                    axes={bodePhaseAxes}
                    themeKey={themeKey}
                    syncKey="velopwl-bode"
                    onCursorIndex={handleBodeCursor}
                    emptyText={bodeEmptyText}
                  />
                </div>
              </div>

              {compDesignerOpen && waveReady() ? (
                <CompensatorDesigner
                  circuit={circuit}
                  overrides={overrides}
                  state={compDraft}
                  pickTarget={compPickTarget}
                  plantPoints={plantPointsForComp}
                  predicted={predictedLoop}
                  hasExistingComp={Boolean(existingCompEl)}
                  onChange={setCompDraft}
                  onPickTargetChange={setCompPickTarget}
                  onApplyToSchematic={onApplyCompensator}
                  onClose={() => onCompDesignerOpenChange(false)}
                />
              ) : (
                showMetricsSidebar && ac && (
                <aside className="metrics-strip">
                  <div className="metric-card">
                    <span className="m-label">传递函数</span>
                    <strong className="m-val">
                      {ac?.mode === "loop_gain"
                        ? "T(s) 环路增益"
                        : ac?.mode === "gvr"
                          ? "Gvr (闭环)"
                          : ac?.mode === "gvg"
                            ? "Gvg (输入到输出)"
                            : ac?.mode === "zout"
                              ? "Zout (输出阻抗)"
                              : ac?.mode === "gvd"
                                ? "Gvd (开环)"
                                : "—"}
                    </strong>
                  </div>
                  <div className="metric-card">
                    <span className="m-label">
                      {isZoutMode ? "低频输出阻抗" : isGvgMode ? "低频输入增益" : "DC 增益"}
                    </span>
                    <strong className="m-val numeric">
                      {ac
                        ? isZoutMode
                          ? `${dbToLin(ac.dcGainDb).toFixed(3)} Ω (${ac.dcGainDb.toFixed(2)} dBΩ)`
                          : `${ac.dcGainDb.toFixed(2)} ${magUnit}`
                        : "—"}
                    </strong>
                  </div>
                  <div className="metric-card">
                    <span className="m-label">{isZoutMode ? "峰值阻抗频率" : "谐振峰 f0"}</span>
                    <strong className="m-val numeric">
                      {isZoutMode
                        ? peakPoint
                          ? formatFreq(peakPoint.freqHz)
                          : "—"
                        : ac?.resonantPeakHz
                          ? formatFreq(ac.resonantPeakHz)
                          : "—"}
                    </strong>
                  </div>
                  {isZoutMode ? (
                    <div className="metric-card">
                      <span className="m-label">峰值输出阻抗 Zout,max</span>
                      <strong className="m-val numeric">
                        {peakPoint
                          ? `${dbToLin(peakPoint.magDb).toFixed(3)} Ω @ ${formatFreq(peakPoint.freqHz)}`
                          : ac
                            ? `${dbToLin(ac.maxMagDb).toFixed(3)} Ω`
                            : "—"}
                      </strong>
                    </div>
                  ) : isGvgMode ? (
                    <div className="metric-card">
                      <span className="m-label">峰值输入增益</span>
                      <strong className="m-val numeric">
                        {peakPoint
                          ? `${peakPoint.magDb.toFixed(2)} dB @ ${formatFreq(peakPoint.freqHz)}`
                          : ac
                            ? `${ac.maxMagDb.toFixed(2)} dB`
                            : "—"}
                      </strong>
                    </div>
                  ) : (
                    <>
                      <div className="metric-card">
                        <span className="m-label">穿越频率 fc</span>
                        <strong className="m-val numeric">
                          {ac?.fcHz ? formatFreq(ac.fcHz) : "—"}
                        </strong>
                      </div>
                      <div className="metric-card">
                        <span className="m-label">相位 / 增益裕度</span>
                        <strong className="m-val numeric">
                          {ac?.phaseMarginDeg !== null && ac?.phaseMarginDeg !== undefined
                            ? `${ac.phaseMarginDeg.toFixed(1)}°`
                            : "—"}{" "}
                          /{" "}
                          {ac?.gainMarginDb !== null && ac?.gainMarginDb !== undefined
                            ? `${ac.gainMarginDb.toFixed(1)} dB`
                            : "—"}
                        </strong>
                      </div>
                    </>
                  )}
                </aside>
              ))}
            </>
          ) : (
            <div className="stability-dock-view">
              {stability ? (
                <>
                  <div className="stab-summary-grid">
                    <div className="metric-card">
                      <span className="m-label">最大 Floquet 模 |λ|max</span>
                      <strong className={`m-val numeric ${stability.floquet_stable ? "c4" : "c3"}`}>
                        {stability.max_floquet_mag.toFixed(4)}
                      </strong>
                      <span className="muted">
                        {stability.floquet_stable ? "位于单位圆内" : "触及或越出单位圆"}
                      </span>
                    </div>
                    <div className="metric-card">
                      <span className="m-label">主导阻尼比 ζ / 模态频率</span>
                      <strong className="m-val numeric">
                        {stability.dominant_damping_ratio !== null
                          ? stability.dominant_damping_ratio.toFixed(3)
                          : "过阻尼"}
                        {stability.dominant_osc_freq_hz
                          ? ` · ${formatFreq(stability.dominant_osc_freq_hz)}`
                          : ""}
                      </strong>
                      <span className="muted">{stability.damping_classification}</span>
                    </div>
                    <div className="metric-card">
                      <span className="m-label">次谐波 / 倍周期检测</span>
                      <strong className={`m-val ${stability.subharmonic_risk ? "c3" : "c4"}`}>
                        {stability.subharmonic_risk ? "存在风险" : "安全"}
                      </strong>
                      <span className="muted">
                        {stability.subharmonic_reason ?? "无负实轴 λ→−1 分岔趋势"}
                      </span>
                    </div>
                    <div className="metric-card">
                      <span className="m-label">单周期多跳 / 抖振</span>
                      <strong
                        className={`m-val ${stability.cycle_events.multi_toggle_detected ? "c3" : "c4"}`}
                      >
                        {stability.cycle_events.multi_toggle_detected ? "检测到多跳" : "切换干净"}
                      </strong>
                      <span className="muted numeric">
                        时钟 {stability.cycle_events.clock_edges} · 比较器{" "}
                        {stability.cycle_events.comparator_events} · 二极管{" "}
                        {stability.cycle_events.diode_toggles}
                      </span>
                    </div>
                    {stability.ac_summary && (
                      <>
                        <div className="metric-card">
                          <span className="m-label">
                            AC ({stability.ac_summary.mode.toUpperCase()}) 穿越 / 最差 fc
                          </span>
                          <strong className="m-val numeric">
                            {stability.ac_summary.crossings_count} 次 ·{" "}
                            {stability.ac_summary.worst_fc_hz
                              ? formatFreq(stability.ac_summary.worst_fc_hz)
                              : "—"}
                          </strong>
                          <span
                            className={
                              stability.ac_summary.secondary_crossing_risk ? "c3 muted" : "muted"
                            }
                          >
                            {stability.ac_summary.secondary_crossing_risk
                              ? "存在 LC 谐振二次穿越风险"
                              : "单次 0 dB 穿越"}
                          </span>
                        </div>
                        <div className="metric-card">
                          <span className="m-label">最差相位 / 增益裕度</span>
                          <strong
                            className={`m-val numeric ${
                              (stability.ac_summary.worst_phase_margin_deg ?? 90) < 45 ? "c3" : "c4"
                            }`}
                          >
                            {stability.ac_summary.worst_phase_margin_deg !== null
                              ? `${stability.ac_summary.worst_phase_margin_deg.toFixed(1)}°`
                              : "—"}{" "}
                            /{" "}
                            {stability.ac_summary.gain_margin_db !== null
                              ? `${stability.ac_summary.gain_margin_db.toFixed(1)} dB`
                              : "—"}
                          </strong>
                          <span className={stability.ac_summary.rhpz_suspected ? "c1 muted" : "muted"}>
                            {stability.ac_summary.rhpz_suspected
                              ? "存在右半平面零点 (RHPZ)"
                              : `最小相位 ${stability.ac_summary.min_phase_deg.toFixed(0)}°`}
                          </span>
                        </div>
                      </>
                    )}
                  </div>

                  <div className="stab-detail-cols">
                    <div className="table-wrap" style={{ flex: 1 }}>
                      <table className="data-table numeric">
                        <thead>
                          <tr>
                            <th>Floquet Re</th>
                            <th>Im</th>
                            <th>|λ|</th>
                            <th>fn</th>
                            <th>ζ</th>
                          </tr>
                        </thead>
                        <tbody>
                          {stability.floquet_modes.slice(0, 6).map((m, i) => (
                            <tr key={i}>
                              <td>{m.re.toFixed(4)}</td>
                              <td>{m.im.toFixed(4)}</td>
                              <td className={m.mag >= 1.0 ? "c3" : ""}>{m.mag.toFixed(4)}</td>
                              <td>{m.natural_freq_hz ? formatFreq(m.natural_freq_hz) : "—"}</td>
                              <td>{m.damping_ratio !== null ? m.damping_ratio.toFixed(2) : "—"}</td>
                            </tr>
                          ))}
                        </tbody>
                      </table>
                    </div>

                    {stability.recommendations.length > 0 && (
                      <div className="stab-rec-box">
                        <div className="section-label">诊断建议</div>
                        <ul className="rec-list">
                          {stability.recommendations.map((r, i) => (
                            <li key={i}>{r}</li>
                          ))}
                        </ul>
                      </div>
                    )}
                  </div>
                </>
              ) : (
                <div className="chart-empty muted">
                  {busyStability ? "正在计算 Floquet 特征值与 AC 环路裕度…" : "点击「重新分析」或运行仿真查看定量稳定性报告"}
                </div>
              )}
            </div>
          )}
        </div>
      )}
    </section>
  );
}
