import { useEffect, useState } from "react";
import { AlertTriangle, CheckCircle2, RotateCcw, Sliders, Wrench, X } from "lucide-react";
import type { CircuitElement, CircuitIR, Diagnostic } from "../types";
import {
  formatSI,
  paramSliderBounds,
  paramUnitHint,
  parseSIInput,
  resolveNumExpr,
} from "../lib/format";
import { getElementReferencedParams } from "../lib/circuitLayout";

interface InspectorPanelProps {
  circuit: CircuitIR | null;
  overrides: Record<string, number>;
  selectedId: string | null;
  diagnostics: Diagnostic[];
  liveWs: boolean;
  wsStatus: string;
  onOverrideChange: (param: string, value: number) => void;
  onResetOverride: (param: string) => void;
  onResetAllOverrides: () => void;
  onToggleLiveWs: (v: boolean) => void;
  onUpdateElementField: (elId: string, updater: (el: CircuitElement) => CircuitElement) => void;
  onValidate: () => void;
  onSelectElement: (id: string | null) => void;
}

function ParamSliderRow({
  name,
  baseValue,
  currentValue,
  isOverridden,
  onChange,
  onReset,
}: {
  name: string;
  baseValue: number;
  currentValue: number;
  isOverridden: boolean;
  onChange: (val: number) => void;
  onReset: () => void;
}) {
  const unit = paramUnitHint(name);
  const bounds = paramSliderBounds(name, baseValue);
  const [draft, setDraft] = useState(formatSI(currentValue, "", 4));

  useEffect(() => {
    setDraft(formatSI(currentValue, "", 4));
  }, [currentValue]);

  const sliderPos = bounds.isLog
    ? Math.log10(Math.max(bounds.min, Math.min(bounds.max, currentValue)))
    : currentValue;
  const sliderMin = bounds.isLog ? Math.log10(bounds.min) : bounds.min;
  const sliderMax = bounds.isLog ? Math.log10(bounds.max) : bounds.max;
  const sliderStep = (sliderMax - sliderMin) / 200;

  return (
    <div className={`param-card ${isOverridden ? "is-modified" : ""}`}>
      <div className="param-top">
        <span className="param-name">
          ${name}
          {unit && <span className="muted"> ({unit})</span>}
        </span>
        <div className="param-input-group">
          <input
            type="text"
            className="input-sm numeric"
            aria-label={`参数 ${name}`}
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            onBlur={() => {
              const parsed = parseSIInput(draft);
              if (parsed !== null && parsed !== currentValue) {
                onChange(parsed);
              } else {
                setDraft(formatSI(currentValue, "", 4));
              }
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                const parsed = parseSIInput(draft);
                if (parsed !== null) onChange(parsed);
              }
            }}
          />
          {isOverridden && (
            <button
              type="button"
              className="icon-btn"
              onClick={onReset}
              title={`恢复默认 ${formatSI(baseValue, unit)}`}
              aria-label={`恢复 ${name} 默认值`}
            >
              <RotateCcw size={12} />
            </button>
          )}
        </div>
      </div>

      <input
        type="range"
        className="param-slider"
        min={sliderMin}
        max={sliderMax}
        step={sliderStep || 0.001}
        value={sliderPos}
        aria-label={`调节 ${name}`}
        onChange={(e) => {
          const raw = Number(e.target.value);
          const next = bounds.isLog ? Math.pow(10, raw) : raw;
          onChange(Number(next.toPrecision(5)));
        }}
      />

      <div className="param-foot muted numeric">
        <span>{formatSI(bounds.min, unit, 2)}</span>
        <span className="param-cur">{formatSI(currentValue, unit, 4)}</span>
        <span>{formatSI(bounds.max, unit, 2)}</span>
      </div>
    </div>
  );
}

export function InspectorPanel({
  circuit,
  overrides,
  selectedId,
  diagnostics,
  liveWs,
  wsStatus,
  onOverrideChange,
  onResetOverride,
  onResetAllOverrides,
  onToggleLiveWs,
  onUpdateElementField,
  onValidate,
  onSelectElement,
}: InspectorPanelProps) {
  const [pane, setPane] = useState<"params" | "element">("params");

  useEffect(() => {
    if (selectedId) setPane("element");
  }, [selectedId]);

  const selectedEl = circuit?.elements.find((e) => e.id === selectedId) ?? null;
  const paramEntries = Object.entries(circuit?.parameters ?? {});
  const overrideCount = Object.keys(overrides).length;

  const editableDirectFields = (el: CircuitElement): Array<{ key: string; label: string; unit: string; value: any; setter: (v: number) => CircuitElement }> => {
    const out: Array<{ key: string; label: string; unit: string; value: any; setter: (v: number) => CircuitElement }> = [];
    if (el.kind === "diode") {
      if (typeof el.vf === "number")
        out.push({ key: "vf", label: "Vf", unit: "V", value: el.vf, setter: (v) => ({ ...el, vf: v }) });
      if (typeof el.ron === "number")
        out.push({ key: "ron", label: "Ron", unit: "Ω", value: el.ron, setter: (v) => ({ ...el, ron: v }) });
      if (typeof el.roff === "number")
        out.push({ key: "roff", label: "Roff", unit: "Ω", value: el.roff, setter: (v) => ({ ...el, roff: v }) });
    } else if (el.kind === "pwl_switch") {
      if (typeof el.on?.r === "number")
        out.push({
          key: "on.r",
          label: "Ron",
          unit: "Ω",
          value: el.on.r,
          setter: (v) => ({ ...el, on: { ...el.on, r: v } }),
        });
      if (typeof el.off?.r === "number")
        out.push({
          key: "off.r",
          label: "Roff",
          unit: "Ω",
          value: el.off.r,
          setter: (v) => ({ ...el, off: { ...el.off, r: v } }),
        });
    } else if (el.kind === "resistor" && typeof el.r === "number") {
      out.push({ key: "r", label: "R", unit: "Ω", value: el.r, setter: (v) => ({ ...el, r: v }) });
    } else if (el.kind === "capacitor" && typeof el.c === "number") {
      out.push({ key: "c", label: "C", unit: "F", value: el.c, setter: (v) => ({ ...el, c: v }) });
    } else if (el.kind === "inductor" && typeof el.l === "number") {
      out.push({ key: "l", label: "L", unit: "H", value: el.l, setter: (v) => ({ ...el, l: v }) });
    } else if (el.kind === "comparator") {
      out.push({ key: "hyst", label: "Hyst", unit: "V", value: el.hyst ?? 0, setter: (v) => ({ ...el, hyst: v }) });
    }
    return out;
  };

  return (
    <aside className="inspector" aria-label="参数调谐与元件属性">
      <div className="inspector-head">
        <div className="seg seg-sm">
          <button
            type="button"
            className={pane === "params" ? "active" : ""}
            onClick={() => setPane("params")}
          >
            <Sliders size={12} /> 参数 ({paramEntries.length})
          </button>
          <button
            type="button"
            className={pane === "element" ? "active" : ""}
            onClick={() => setPane("element")}
          >
            <Wrench size={12} /> 元件 {selectedEl ? `· ${selectedEl.id}` : ""}
          </button>
        </div>

        <label className="ws-toggle" title="拖动参数滑块时通过 WebSocket /ws/sim 实时重算 POP + AC">
          <input
            type="checkbox"
            checked={liveWs}
            onChange={(e) => onToggleLiveWs(e.target.checked)}
          />
          <span>实时</span>
          <span className={`ws-dot ${wsStatus}`} />
        </label>
      </div>

      <div className="inspector-body">
        {pane === "params" ? (
          <>
            {overrideCount > 0 && (
              <div className="override-banner">
                <span>已调谐 {overrideCount} 项参数</span>
                <button type="button" className="btn btn-xs" onClick={onResetAllOverrides}>
                  <RotateCcw size={11} /> 全部恢复
                </button>
              </div>
            )}

            {paramEntries.length === 0 ? (
              <div className="muted pad-sm">当前电路未定义全局 parameters。点击画布元件可直接检视属性。</div>
            ) : (
              <div className="param-list">
                {paramEntries.map(([name, baseVal]) => {
                  const isOv = name in overrides;
                  const cur = isOv ? overrides[name] : baseVal;
                  return (
                    <ParamSliderRow
                      key={name}
                      name={name}
                      baseValue={baseVal}
                      currentValue={cur}
                      isOverridden={isOv}
                      onChange={(v) => onOverrideChange(name, v)}
                      onReset={() => onResetOverride(name)}
                    />
                  );
                })}
              </div>
            )}
          </>
        ) : selectedEl && circuit ? (
          <div className="el-detail">
            <div className="row">
              <div>
                <strong>{selectedEl.id}</strong>
                <span className="badge-soft" style={{ marginLeft: 6 }}>
                  {selectedEl.kind}
                </span>
              </div>
              <button
                type="button"
                className="icon-btn"
                onClick={() => onSelectElement(null)}
                aria-label="取消选中元件"
              >
                <X size={13} />
              </button>
            </div>

            {(() => {
              const refParams = getElementReferencedParams(selectedEl);
              if (refParams.length === 0) return null;
              return (
                <div className="el-section">
                  <div className="section-label">引用参数（实时调谐）</div>
                  <div className="param-list">
                    {refParams.map((p) => {
                      const base = circuit.parameters?.[p];
                      if (typeof base !== "number") return null;
                      const isOv = p in overrides;
                      return (
                        <ParamSliderRow
                          key={p}
                          name={p}
                          baseValue={base}
                          currentValue={isOv ? overrides[p] : base}
                          isOverridden={isOv}
                          onChange={(v) => onOverrideChange(p, v)}
                          onReset={() => onResetOverride(p)}
                        />
                      );
                    })}
                  </div>
                </div>
              );
            })()}

            {(() => {
              const fields = editableDirectFields(selectedEl);
              if (fields.length === 0) return null;
              return (
                <div className="el-section">
                  <div className="section-label">器件字面量参数</div>
                  {fields.map((f) => (
                    <div key={f.key} className="row">
                      <span className="muted">
                        {f.label} ({f.unit})
                      </span>
                      <input
                        type="text"
                        className="input-sm numeric"
                        defaultValue={formatSI(f.value, "", 4)}
                        key={`${selectedEl.id}-${f.key}-${f.value}`}
                        onBlur={(e) => {
                          const parsed = parseSIInput(e.target.value);
                          if (parsed !== null && parsed !== f.value) {
                            onUpdateElementField(selectedEl.id, f.setter.bind(null, parsed));
                          }
                        }}
                      />
                    </div>
                  ))}
                </div>
              );
            })()}

            <div className="el-section">
              <div className="section-label">连接与原始定义</div>
              <pre className="json-mini">
                {JSON.stringify(
                  selectedEl,
                  (_k, v) => {
                    if (typeof v === "string" && v.startsWith("$")) {
                      const r = resolveNumExpr(v, circuit.parameters ?? {}, overrides).value;
                      return r !== null ? `${v} (= ${r})` : v;
                    }
                    return v;
                  },
                  2
                )}
              </pre>
            </div>
          </div>
        ) : (
          <div className="muted pad-sm">在原理图画布上点击任意元件查看其网络引脚与参数详情。</div>
        )}
      </div>

      <div className="inspector-foot">
        <div className="row">
          <span className="diag-summary">
            {diagnostics.length === 0 ? (
              <>
                <CheckCircle2 size={13} className="c4" /> 拓扑校验通过
              </>
            ) : (
              <>
                <AlertTriangle size={13} className="c3" /> {diagnostics.length} 条诊断
              </>
            )}
          </span>
          <button type="button" className="btn btn-xs" onClick={onValidate}>
            校验拓扑
          </button>
        </div>
        {diagnostics.length > 0 && (
          <div className="diag-list">
            {diagnostics.slice(0, 4).map((d, i) => (
              <div key={i} className={`diag-item ${d.severity}`}>
                <div className="diag-code">{d.code}</div>
                <div className="diag-msg">{d.message}</div>
                {d.hint && <div className="muted">建议：{d.hint}</div>}
              </div>
            ))}
          </div>
        )}
      </div>
    </aside>
  );
}
