import { useCallback, useEffect, useRef } from "react";
import uPlot from "uplot";
import "uplot/dist/uPlot.min.css";

export interface ChartSeriesSpec {
  label: string;
  colorVar: string;
  fallbackColor: string;
  scale?: string;
  width?: number;
  dash?: number[];
  show?: boolean;
}

export interface ChartAxisSpec {
  scale?: string;
  side?: 0 | 1 | 2 | 3;
  label?: string;
  values?: (self: uPlot, splits: number[]) => string[];
  size?: number;
}

interface UplotChartProps {
  data: uPlot.AlignedData | null;
  series: ChartSeriesSpec[];
  axes?: ChartAxisSpec[];
  scales?: Record<string, uPlot.Scale>;
  themeKey: string;
  syncKey?: string;
  onCursorIndex?: (idx: number | null) => void;
  emptyText?: string;
}

export function UplotChart({
  data,
  series,
  axes,
  scales,
  themeKey,
  syncKey,
  onCursorIndex,
  emptyText = "暂无数据",
}: UplotChartProps) {
  const wrapRef = useRef<HTMLDivElement>(null);
  const chartRef = useRef<uPlot | null>(null);
  const fullRangeRef = useRef<{ min: number; max: number } | null>(null);
  const cursorCbRef = useRef(onCursorIndex);
  cursorCbRef.current = onCursorIndex;

  useEffect(() => {
    const el = wrapRef.current;
    if (!el || !data || data[0].length === 0) return;

    const xs = data[0];
    fullRangeRef.current = { min: xs[0], max: xs[xs.length - 1] };

    const cs = getComputedStyle(document.documentElement);
    const muted = cs.getPropertyValue("--muted").trim() || "#888";
    const grid = cs.getPropertyValue("--grid").trim() || "rgba(128,128,128,0.12)";
    const resolveColor = (cssVar: string, fb: string) =>
      cs.getPropertyValue(cssVar).trim() || fb;

    const width = Math.max(180, el.clientWidth);
    const height = Math.max(96, el.clientHeight);

    const uAxes: uPlot.Axis[] = (axes ?? [{}, {}]).map((a, idx) => ({
      stroke: muted,
      grid: { stroke: grid, width: 1 },
      ticks: { stroke: grid, width: 1 },
      font: "11px ui-monospace, SFMono-Regular, Menlo, Consolas, monospace",
      labelFont: "11px ui-monospace, SFMono-Regular, Menlo, Consolas, monospace",
      scale: a.scale ?? (idx === 0 ? "x" : "y"),
      side: a.side ?? (idx === 0 ? 2 : 3),
      label: a.label,
      values: a.values,
      size: a.size ?? (idx === 0 ? 26 : 54),
    }));

    const uSeries: uPlot.Series[] = [
      {},
      ...series.map((s) => ({
        label: s.label,
        scale: s.scale ?? "y",
        stroke: resolveColor(s.colorVar, s.fallbackColor),
        width: s.width ?? 1.6,
        dash: s.dash,
        show: s.show ?? true,
        points: { show: false },
      })),
    ];

    const opts: uPlot.Options = {
      width,
      height,
      legend: { show: false },
      cursor: {
        drag: { x: true, y: false },
        sync: syncKey ? { key: syncKey } : undefined,
      },
      scales: {
        x: { time: false },
        ...(scales ?? {}),
      },
      axes: uAxes,
      series: uSeries,
      hooks: {
        setCursor: [
          (u) => {
            if (cursorCbRef.current) {
              const i = u.cursor.idx;
              cursorCbRef.current(typeof i === "number" ? i : null);
            }
          },
        ],
      },
    };

    el.innerHTML = "";
    const chart = new uPlot(opts, data, el);
    chartRef.current = chart;
    const onWheel = (e: WheelEvent) => {
      const full = fullRangeRef.current;
      const { min, max, distr } = chart.scales.x;
      if (!full || min == null || max == null || max <= min || !e.deltaY) return;
      const log = distr === 3;
      if (log && full.min <= 0) return;
      e.preventDefault();
      const transform = log ? Math.log : (n: number) => n;
      const inverse = log ? Math.exp : (n: number) => n;
      const lo = transform(full.min), hi = transform(full.max);
      const rect = chart.over.getBoundingClientRect();
      const fraction = Math.min(1, Math.max(0, (e.clientX - rect.left) / rect.width));
      const span = transform(max) - transform(min);
      const anchor = transform(min) + fraction * span;
      const next = Math.min(hi - lo, Math.max((hi - lo) / 10000, span * (e.deltaY < 0 ? 0.8 : 1.25)));
      const left = Math.max(lo, Math.min(hi - next, anchor - fraction * next));
      chart.setScale("x", { min: inverse(left), max: inverse(left + next) });
    };
    chart.over.addEventListener("wheel", onWheel, { passive: false });
    const range = document.createElement("button");
    range.type = "button";
    range.className = "btn axis-lock";
    range.textContent = "Y ↕";
    range.title = "固定纵轴量程，再次点击恢复自动量程";
    range.setAttribute("aria-pressed", "false");
    const auto = new Map(Object.entries(chart.scales).map(([key, scale]) => [key, scale.auto]));
    range.onclick = () => {
      const lock = range.getAttribute("aria-pressed") !== "true";
      for (const key of new Set(series.map(s => s.scale ?? "y"))) {
        const scale = chart.scales[key];
        if (!scale || scale.min == null || scale.max == null) continue;
        scale.auto = lock ? () => false : auto.get(key);
      }
      const { min, max } = chart.scales.x;
      if (!lock && min != null && max != null) chart.setScale("x", { min, max });
      range.setAttribute("aria-pressed", String(lock));
      range.textContent = lock ? "Y 固定" : "Y ↕";
    };
    el.appendChild(range);

    let rafId: number | null = null;
    const ro = new ResizeObserver((entries) => {
      for (const entry of entries) {
        const w = Math.floor(entry.contentRect.width);
        const h = Math.floor(entry.contentRect.height);
        if (w > 40 && h > 40) {
          if (rafId !== null) cancelAnimationFrame(rafId);
          rafId = requestAnimationFrame(() => {
            rafId = null;
            if (chartRef.current === chart) {
              chart.setSize({ width: w, height: h });
            }
          });
        }
      }
    });
    ro.observe(el);

    return () => {
      if (rafId !== null) cancelAnimationFrame(rafId);
      chart.over.removeEventListener("wheel", onWheel);
      range.remove();
      ro.disconnect();
      chartRef.current = null;
      chart.destroy();
    };
  }, [data, series, axes, scales, themeKey, syncKey]);

  // Keyboard viewport pan (ArrowLeft/Right) & zoom (+/- or ArrowUp/Down) & reset (0 / Home)
  const handleKeyDown = useCallback((e: React.KeyboardEvent<HTMLDivElement>) => {
    const u = chartRef.current;
    const full = fullRangeRef.current;
    if (!u || !full) return;
    const curMin = u.scales.x.min ?? full.min;
    const curMax = u.scales.x.max ?? full.max;
    const span = curMax - curMin;
    const fullSpan = full.max - full.min;
    if (!(span > 0) || !(fullSpan > 0)) return;

    const accel = e.shiftKey ? 0.35 : 0.15;

    if (e.key === "ArrowLeft" || e.key === "a" || e.key === "A") {
      e.preventDefault();
      let nextMin = curMin - span * accel;
      let nextMax = curMax - span * accel;
      if (nextMin < full.min) {
        nextMin = full.min;
        nextMax = Math.min(full.max, full.min + span);
      }
      u.setScale("x", { min: nextMin, max: nextMax });
    } else if (e.key === "ArrowRight" || e.key === "d" || e.key === "D") {
      e.preventDefault();
      let nextMin = curMin + span * accel;
      let nextMax = curMax + span * accel;
      if (nextMax > full.max) {
        nextMax = full.max;
        nextMin = Math.max(full.min, full.max - span);
      }
      u.setScale("x", { min: nextMin, max: nextMax });
    } else if (e.key === "+" || e.key === "=" || e.key === "ArrowUp") {
      e.preventDefault();
      const center = 0.5 * (curMin + curMax);
      const half = Math.max(fullSpan * 1e-4, span * 0.35);
      u.setScale("x", {
        min: Math.max(full.min, center - half),
        max: Math.min(full.max, center + half),
      });
    } else if (e.key === "-" || e.key === "_" || e.key === "ArrowDown") {
      e.preventDefault();
      const center = 0.5 * (curMin + curMax);
      const half = Math.min(fullSpan * 0.5, span * 0.72);
      u.setScale("x", {
        min: Math.max(full.min, center - half),
        max: Math.min(full.max, center + half),
      });
    } else if (e.key === "0" || e.key === "Home") {
      e.preventDefault();
      u.setScale("x", { min: full.min, max: full.max });
    }
  }, []);

  if (!data || data[0].length === 0) {
    return (
      <div className="chart-empty muted">
        <span>{emptyText}</span>
      </div>
    );
  }

  return (
    <div
      ref={wrapRef}
      className="uplot-host"
      tabIndex={0}
      role="region"
      aria-label="交互式波形图（聚焦后可用 ←/→ 平移，+/- 缩放，0 复位）"
      title="滚轮缩放 · 拖动框选 · 双击复位 · ←/→ 平移视窗（Shift加速）· +/− 缩放 · 0 复位"
      onKeyDown={handleKeyDown}
    />
  );
}
