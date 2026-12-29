import { useMemo, useState } from "react";
import { Activity, ChevronDown, ChevronUp, Waves } from "lucide-react";
import type uPlot from "uplot";
import type { AcResponse, PopResponse, ProbeChannel, TransientResponse } from "../types";
import { formatFreq, formatSI, formatTime } from "../lib/format";
import { UplotChart, type ChartAxisSpec, type ChartSeriesSpec } from "./UplotChart";

interface WaveformDockProps {
  open: boolean;
  height: number;
  tab: "scope" | "bode";
  scopeSource: "pop" | "transient";
  pop: PopResponse | null;
  transient: TransientResponse | null;
  ac: AcResponse | null;
  activeChannels: Set<ProbeChannel>;
  themeKey: string;
  busyTransient: boolean;
  acOpts: { fStart: number; fStop: number; pointsPerDecade: number };
  onToggleOpen: () => void;
  onResize: (h: number) => void;
  onTabChange: (t: "scope" | "bode") => void;
  onScopeSourceChange: (src: "pop" | "transient") => void;
  onToggleChannel: (ch: ProbeChannel) => void;
  onRunTransient: () => void;
  onAcOptsChange: (next: { fStart: number; fStop: number; pointsPerDecade: number }) => void;
  onRunAc: () => void;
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
  return splits.map((v) => `${v.toFixed(digits)} ${unit}`);
}

const LOG_FREQ_AXIS: ChartAxisSpec = {
  scale: "x",
  side: 2,
  size: 28,
  values: (_u, splits) =>
    splits.map((v) => {
      const hz = Math.pow(10, v);
      if (hz >= 1e6) return `${(hz / 1e6).toFixed(1).replace(/\.0$/, "")}M`;
      if (hz >= 1e3) return `${(hz / 1e3).toFixed(1).replace(/\.0$/, "")}k`;
      return `${Math.round(hz)}`;
    }),
};

export function WaveformDock({
  open,
  height,
  tab,
  scopeSource,
  pop,
  transient,
  ac,
  activeChannels,
  themeKey,
  busyTransient,
  acOpts,
  onToggleOpen,
  onResize,
  onTabChange,
  onScopeSourceChange,
  onToggleChannel,
  onRunTransient,
  onAcOptsChange,
  onRunAc,
}: WaveformDockProps) {
  const [scopeIdx, setScopeIdx] = useState<number | null>(null);
  const [bodeIdx, setBodeIdx] = useState<number | null>(null);

  const activeWave = scopeSource === "pop" ? pop?.waveform : transient?.waveform;
  const activeMetrics = scopeSource === "pop" ? pop?.metrics : transient?.metrics;

  const scopeData = useMemo<uPlot.AlignedData | null>(() => {
    if (!activeWave?.t?.length) return null;
    return [activeWave.t, activeWave.vout, activeWave.il, activeWave.iin];
  }, [activeWave]);

  const scopeSeries = useMemo<ChartSeriesSpec[]>(
    () => [
      {
        label: "v(vout)",
        colorVar: "--ch1",
        fallbackColor: "#facc15",
        scale: "V",
        show: activeChannels.has("vout"),
      },
      {
        label: "i(L1)",
        colorVar: "--ch2",
        fallbackColor: "#22d3ee",
        scale: "A",
        show: activeChannels.has("il"),
      },
      {
        label: "i(Vin)",
        colorVar: "--ch3",
        fallbackColor: "#f472b6",
        scale: "A",
        show: activeChannels.has("iin"),
        width: 1.3,
      },
    ],
    [activeChannels]
  );

  const scopeAxes = useMemo<ChartAxisSpec[]>(
    () => [
      {
        scale: "x",
        side: 2,
        size: 28,
        values: (_u, splits) => splits.map((s) => formatSI(s, "s", 2)),
      },
      {
        scale: "V",
        side: 3,
        size: 68,
        values: (_u, splits) => adaptiveAxisLabels(splits, "V", 2),
      },
      {
        scale: "A",
        side: 1,
        size: 60,
        values: (_u, splits) => adaptiveAxisLabels(splits, "A", 2),
      },
    ],
    []
  );

  const bodeMagData = useMemo<uPlot.AlignedData | null>(() => {
    if (!ac?.points?.length) return null;
    return [
      ac.points.map((p) => Math.log10(p.freqHz)),
      ac.points.map((p) => p.magDb),
    ];
  }, [ac]);

  const bodePhaseData = useMemo<uPlot.AlignedData | null>(() => {
    if (!ac?.points?.length) return null;
    return [
      ac.points.map((p) => Math.log10(p.freqHz)),
      ac.points.map((p) => p.phaseDeg),
    ];
  }, [ac]);

  const bodeMagSeries = useMemo<ChartSeriesSpec[]>(
    () => [{ label: "Mag (dB)", colorVar: "--ch1", fallbackColor: "#facc15", scale: "dB" }],
    []
  );

  const bodePhaseSeries = useMemo<ChartSeriesSpec[]>(
    () => [{ label: "Phase (°)", colorVar: "--ch2", fallbackColor: "#22d3ee", scale: "deg" }],
    []
  );

  const bodeMagAxes = useMemo<ChartAxisSpec[]>(
    () => [
      LOG_FREQ_AXIS,
      { scale: "dB", side: 3, size: 54, values: (_u, s) => s.map((v) => `${v.toFixed(0)} dB`) },
    ],
    []
  );

  const bodePhaseAxes = useMemo<ChartAxisSpec[]>(
    () => [
      LOG_FREQ_AXIS,
      { scale: "deg", side: 3, size: 54, values: (_u, s) => s.map((v) => `${v.toFixed(0)}°`) },
    ],
    []
  );

  const scopeCursorReadout =
    activeWave && scopeIdx !== null && scopeIdx < activeWave.t.length
      ? {
          t: activeWave.t[scopeIdx],
          vout: activeWave.vout[scopeIdx],
          il: activeWave.il[scopeIdx],
          iin: activeWave.iin[scopeIdx],
        }
      : null;

  const bodeCursorPoint =
    ac?.points && bodeIdx !== null && bodeIdx < ac.points.length ? ac.points[bodeIdx] : null;

  return (
    <section className="dock" style={{ height: open ? height : 38 }}>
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
            const next = Math.max(180, Math.min(window.innerHeight - 160, h0 + y0 - ev.clientY));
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

      <div className="dock-head">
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
            <Activity size={13} /> 波特图 (AC)
          </button>
        </div>

        {tab === "scope" ? (
          <>
            <div className="seg seg-sm" role="group" aria-label="波形数据源">
              <button
                type="button"
                className={scopeSource === "pop" ? "active" : ""}
                onClick={() => onScopeSourceChange("pop")}
                title="POP 周期稳态单周期波形"
              >
                POP 稳态
              </button>
              <button
                type="button"
                className={scopeSource === "transient" ? "active" : ""}
                onClick={() => {
                  onScopeSourceChange("transient");
                  if (!transient && !busyTransient) onRunTransient();
                }}
                title="完整瞬态启动波形 (POST /api/transient)"
              >
                {busyTransient ? "瞬态运行中…" : "完整瞬态"}
              </button>
            </div>

            {scopeSource === "transient" && (
              <button
                type="button"
                className="btn btn-xs"
                onClick={onRunTransient}
                disabled={busyTransient}
              >
                重跑瞬态
              </button>
            )}

            <div className="channel-pills" role="group" aria-label="示波器通道开关">
              {(
                [
                  { id: "vout", label: "v(vout)", cls: "ch1" },
                  { id: "il", label: "i(L1)", cls: "ch2" },
                  { id: "iin", label: "i(Vin)", cls: "ch3" },
                ] as const
              ).map((ch) => (
                <button
                  key={ch.id}
                  type="button"
                  className={`ch-pill ${ch.cls} ${activeChannels.has(ch.id) ? "on" : ""}`}
                  onClick={() => onToggleChannel(ch.id)}
                >
                  <span className="swatch" />
                  {ch.label}
                </button>
              ))}
            </div>
          </>
        ) : (
          <div className="ac-controls">
            <span className="badge-soft">{ac?.mode ? ac.mode.toUpperCase() : "AUTO"}</span>
            <label className="inline-field">
              <span>fStart</span>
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
              <span>fStop</span>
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
              <span>PPD</span>
              <input
                type="number"
                className="input-xs numeric"
                style={{ width: 52 }}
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
            <button type="button" className="btn btn-xs primary" onClick={onRunAc}>
              扫频
            </button>
          </div>
        )}

        <span className="spacer" />

        {tab === "scope" && scopeCursorReadout ? (
          <div className="cursor-bar numeric">
            <span>t={formatTime(scopeCursorReadout.t)}</span>
            <span className="c1">Vout={scopeCursorReadout.vout.toFixed(4)}V</span>
            <span className="c2">IL={scopeCursorReadout.il.toFixed(4)}A</span>
            {activeChannels.has("iin") && (
              <span className="c3">Iin={scopeCursorReadout.iin.toFixed(4)}A</span>
            )}
          </div>
        ) : tab === "bode" && bodeCursorPoint ? (
          <div className="cursor-bar numeric">
            <span>f={formatFreq(bodeCursorPoint.freqHz)}</span>
            <span className="c1">Mag={bodeCursorPoint.magDb.toFixed(2)} dB</span>
            <span className="c2">Phase={bodeCursorPoint.phaseDeg.toFixed(1)}°</span>
          </div>
        ) : null}

        <button
          type="button"
          className="btn btn-xs"
          onClick={onToggleOpen}
          aria-expanded={open}
          title={open ? "折叠示波器面板" : "展开示波器面板"}
        >
          {open ? <ChevronDown size={14} /> : <ChevronUp size={14} />}
          {open ? "折叠" : "展开"}
        </button>
      </div>

      {open && (
        <div className="dock-body">
          {tab === "scope" ? (
            <>
              <div className="dock-pane dock-pane-main">
                <UplotChart
                  data={scopeData}
                  series={scopeSeries}
                  axes={scopeAxes}
                  themeKey={themeKey}
                  onCursorIndex={setScopeIdx}
                  emptyText={
                    scopeSource === "transient"
                      ? "点击“完整瞬态”运行启动瞬态仿真"
                      : "点击顶部“运行 (R)”或拖动右侧参数滑块实时查看 POP 稳态波形"
                  }
                />
              </div>
              <aside className="metrics-strip">
                <div className="metric-card">
                  <span className="m-label">工作模式</span>
                  <strong className={`m-val ${activeMetrics?.mode === "CCM" ? "c4" : "c1"}`}>
                    {activeMetrics?.mode ?? "—"}
                  </strong>
                </div>
                <div className="metric-card">
                  <span className="m-label">Vout 均值</span>
                  <strong className="m-val numeric">
                    {activeMetrics ? `${activeMetrics.vout_avg.toFixed(4)} V` : "—"}
                  </strong>
                </div>
                <div className="metric-card">
                  <span className="m-label">输出纹波 Vpp</span>
                  <strong className="m-val numeric">
                    {activeMetrics ? formatSI(activeMetrics.vout_ripple_pp, "V", 3) : "—"}
                  </strong>
                </div>
                <div className="metric-card">
                  <span className="m-label">电感电流 IL</span>
                  <strong className="m-val numeric">
                    {activeMetrics
                      ? `${activeMetrics.il_valley.toFixed(3)} ~ ${activeMetrics.il_peak.toFixed(3)} A`
                      : "—"}
                  </strong>
                </div>
                {scopeSource === "pop" && pop ? (
                  <div className="metric-card">
                    <span className="m-label">POP 收敛</span>
                    <strong className="m-val numeric muted">
                      {pop.iterations} iter · {pop.elapsedMs.toFixed(2)} ms
                    </strong>
                  </div>
                ) : scopeSource === "transient" && transient ? (
                  <div className="metric-card">
                    <span className="m-label">瞬态统计</span>
                    <strong className="m-val numeric muted">
                      {transient.stats.steps.toLocaleString()} steps · {transient.stats.events} ev
                    </strong>
                  </div>
                ) : null}
              </aside>
            </>
          ) : (
            <>
              <div className="bode-split">
                <div className="dock-pane">
                  <span className="pane-tag">幅频特性 |G(jω)| (dB)</span>
                  <UplotChart
                    data={bodeMagData}
                    series={bodeMagSeries}
                    axes={bodeMagAxes}
                    themeKey={themeKey}
                    syncKey="velopwl-bode"
                    onCursorIndex={setBodeIdx}
                    emptyText="点击“运行 (R)”或“扫频”获取开关电路直接 AC 波特图"
                  />
                </div>
                <div className="dock-pane">
                  <span className="pane-tag">相频特性 ∠G(jω) (°)</span>
                  <UplotChart
                    data={bodePhaseData}
                    series={bodePhaseSeries}
                    axes={bodePhaseAxes}
                    themeKey={themeKey}
                    syncKey="velopwl-bode"
                    onCursorIndex={setBodeIdx}
                    emptyText="等待 AC 扫频数据"
                  />
                </div>
              </div>
              <aside className="metrics-strip">
                <div className="metric-card">
                  <span className="m-label">传递函数</span>
                  <strong className="m-val">
                    {ac?.mode === "gvr" ? "Gvr (闭环)" : ac?.mode === "gvd" ? "Gvd (开环)" : "—"}
                  </strong>
                </div>
                <div className="metric-card">
                  <span className="m-label">DC 增益</span>
                  <strong className="m-val numeric">
                    {ac ? `${ac.dcGainDb.toFixed(2)} dB` : "—"}
                  </strong>
                </div>
                <div className="metric-card">
                  <span className="m-label">谐振峰 f0</span>
                  <strong className="m-val numeric">
                    {ac?.resonantPeakHz ? formatFreq(ac.resonantPeakHz) : "—"}
                  </strong>
                </div>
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
              </aside>
            </>
          )}
        </div>
      )}
    </section>
  );
}
