import { useEffect, useRef } from "react";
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
  const cursorCbRef = useRef(onCursorIndex);
  cursorCbRef.current = onCursorIndex;

  useEffect(() => {
    const el = wrapRef.current;
    if (!el || !data || data[0].length === 0) return;

    const cs = getComputedStyle(document.documentElement);
    const muted = cs.getPropertyValue("--muted").trim() || "#888";
    const grid = cs.getPropertyValue("--grid").trim() || "rgba(128,128,128,0.12)";
    const resolveColor = (cssVar: string, fb: string) =>
      cs.getPropertyValue(cssVar).trim() || fb;

    const width = Math.max(200, el.clientWidth);
    const height = Math.max(110, el.clientHeight);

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
      size: a.size ?? (idx === 0 ? 28 : 54),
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

    const ro = new ResizeObserver((entries) => {
      for (const entry of entries) {
        const w = Math.floor(entry.contentRect.width);
        const h = Math.floor(entry.contentRect.height);
        if (w > 40 && h > 40) {
          chart.setSize({ width: w, height: h });
        }
      }
    });
    ro.observe(el);

    return () => {
      ro.disconnect();
      chart.destroy();
    };
  }, [data, series, axes, scales, themeKey, syncKey]);

  if (!data || data[0].length === 0) {
    return (
      <div className="chart-empty muted">
        <span>{emptyText}</span>
      </div>
    );
  }

  return <div ref={wrapRef} className="uplot-host" />;
}
