import { useEffect, useState } from "react";
import {
  AlertTriangle,
  CheckCircle2,
  FlipHorizontal2,
  FlipVertical2,
  Plus,
  RotateCcw,
  RotateCw,
  Sliders,
  Trash2,
  Wrench,
  X,
} from "lucide-react";
import type { CircuitElement, CircuitIR, Diagnostic } from "../types";
import {
  formatSI,
  paramSliderBounds,
  paramUnitHint,
  parseSIInput,
  resolveNumExpr,
} from "../lib/format";
import { validateParamValue } from "../lib/paramValidate";
import { getElementReferencedParams } from "../lib/circuitLayout";
import { isSignalOutput, outputConflict, getEditablePinFields, LOGIC_KINDS, MULTI_INPUT_LOGIC_KINDS } from "../lib/circuitEdit";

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
  onEditParameters: (values: Record<string, number>) => void;
  onToggleLiveWs: (v: boolean) => void;
  onUpdateElementField: (elId: string, updater: (el: CircuitElement) => CircuitElement) => void;
  onUpdateElementPin: (elId: string, field: string, value: string) => void;
  onRenameElement: (oldId: string, newId: string) => void;
  onDeleteElement: (elId: string) => void;
  onRotateElement?: (elId: string) => void;
  onFlipElement?: (elId: string, axis: "x" | "y") => void;
  onValidate: () => void;
  onSelectElement: (id: string | null) => void;
  onOpenCompDesigner?: () => void;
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
  const [paramErr, setParamErr] = useState<string | null>(null);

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
              if (draft === formatSI(currentValue, "", 4)) return;
              const parsed = parseSIInput(draft);
              const problem = validateParamValue(name, parsed);
              if (problem) {
                setParamErr(problem);
                return;
              }
              setParamErr(null);
              if (parsed !== null && parsed !== currentValue) {
                onChange(parsed);
              } else {
                setDraft(formatSI(currentValue, "", 4));
              }
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                if (draft === formatSI(currentValue, "", 4)) return;
                const parsed = parseSIInput(draft);
                const problem = validateParamValue(name, parsed);
                if (problem) {
                  setParamErr(problem);
                  return;
                }
                setParamErr(null);
                if (parsed !== null) onChange(parsed);
              }
            }}
          />
          {paramErr && (
            <div className="alert-err" role="alert" style={{ marginTop: 4, fontSize: 11 }}>
              {paramErr}
            </div>
          )}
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
  onEditParameters,
  onToggleLiveWs,
  onUpdateElementField,
  onUpdateElementPin,
  onRenameElement,
  onDeleteElement,
  onRotateElement,
  onFlipElement,
  onValidate,
  onSelectElement,
  onOpenCompDesigner,
}: InspectorPanelProps) {
  const [pane, setPane] = useState<"params" | "element">("params");

  useEffect(() => {
    if (selectedId) setPane("element");
  }, [selectedId]);

  const selectedEl = circuit?.elements.find((e) => e.id === selectedId) ?? null;
  const paramEntries = Object.entries(circuit?.parameters ?? {});
  const [paramName, setParamName] = useState("");
  const [paramInput, setParamInput] = useState("");
  const [paramError, setParamError] = useState("");
  const changeBase = (remove: boolean) => {
    if (!circuit) return;
    const key = paramName.trim();
    const next = { ...circuit.parameters };
    if (!/^[a-zA-Z_][a-zA-Z0-9_]*$/.test(key) || key in Object.prototype) {
      setParamError("名称须以字母或下划线开头，不含 $"); return;
    }
    if (remove) {
      if (JSON.stringify([circuit.elements, circuit.analyses]).includes(JSON.stringify("$" + key))) {
        setParamError("该参数仍被引用，请先解除引用"); return;
      }
      delete next[key];
    } else {
      const value = parseSIInput(paramInput);
      if (value === null || !Number.isFinite(value)) { setParamError("请输入有效数值"); return; }
      next[key] = value;
    }
    onEditParameters(next);
    setParamError(""); setParamName(""); setParamInput("");
  };
  const overrideCount = Object.keys(overrides).length;
  const allNetSuggestions = [...(circuit?.nodes ?? []), ...(circuit?.signals ?? [])];

  const editableDirectFields = (
    el: CircuitElement
  ): Array<{
    key: string;
    label: string;
    unit: string;
    value: any;
    setter: (v: number) => CircuitElement;
  }> => {
    const out: Array<{
      key: string;
      label: string;
      unit: string;
      value: any;
      setter: (v: number) => CircuitElement;
    }> = [];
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
      if (el.control?.type === "clock") {
        if (typeof el.control.freq === "number")
          out.push({
            key: "control.freq",
            label: "Freq",
            unit: "Hz",
            value: el.control.freq,
            setter: (v) => ({ ...el, control: { ...el.control, freq: v } }),
          });
        if (typeof el.control.duty === "number")
          out.push({
            key: "control.duty",
            label: "Duty",
            unit: "",
            value: el.control.duty,
            setter: (v) => ({ ...el, control: { ...el.control, duty: v } }),
          });
      } else if (el.control?.type === "signal") {
        out.push({
          key: "control.vth",
          label: "Vth",
          unit: "V",
          value: el.control.vth ?? 0.5,
          setter: (v) => ({ ...el, control: { ...el.control, vth: v } }),
        });
      }
      if (typeof el.t_rise !== "string")
        out.push({
          key: "t_rise",
          label: "上升时间 tr",
          unit: "s",
          value: typeof el.t_rise === "number" ? el.t_rise : 0,
          setter: (v) => {
            const next = { ...el };
            if (v > 0) next.t_rise = v;
            else delete next.t_rise;
            return next;
          },
        });
      if (typeof el.t_fall !== "string")
        out.push({
          key: "t_fall",
          label: "下降时间 tf",
          unit: "s",
          value: typeof el.t_fall === "number" ? el.t_fall : 0,
          setter: (v) => {
            const next = { ...el };
            if (v > 0) next.t_fall = v;
            else delete next.t_fall;
            return next;
          },
        });
      if (typeof el.c_oss !== "string")
        out.push({
          key: "c_oss",
          label: "输出电容 Coss",
          unit: "F",
          value: typeof el.c_oss === "number" ? el.c_oss : 0,
          setter: (v) => {
            const next = { ...el };
            if (v > 0) next.c_oss = v;
            else delete next.c_oss;
            return next;
          },
        });
    } else if (el.kind === "resistor" && typeof el.r === "number") {
      out.push({ key: "r", label: "R", unit: "Ω", value: el.r, setter: (v) => ({ ...el, r: v }) });
    } else if (el.kind === "capacitor") {
      if (typeof el.c === "number")
        out.push({ key: "c", label: "C", unit: "F", value: el.c, setter: (v) => ({ ...el, c: v }) });
      if (typeof el.esr !== "string")
        out.push({
          key: "esr",
          label: "ESR",
          unit: "Ω",
          value: typeof el.esr === "number" ? el.esr : 0,
          setter: (v) => {
            const next = { ...el };
            if (v > 0) next.esr = v;
            else delete next.esr;
            return next;
          },
        });
      if (typeof el.esl !== "string")
        out.push({
          key: "esl",
          label: "ESL",
          unit: "H",
          value: typeof el.esl === "number" ? el.esl : 0,
          setter: (v) => {
            const next = { ...el };
            if (v > 0) next.esl = v;
            else delete next.esl;
            return next;
          },
        });
    } else if (el.kind === "inductor") {
      if (typeof el.l === "number")
        out.push({ key: "l", label: "L", unit: "H", value: el.l, setter: (v) => ({ ...el, l: v }) });
      if (typeof el.dcr !== "string")
        out.push({
          key: "dcr",
          label: "DCR",
          unit: "Ω",
          value: typeof el.dcr === "number" ? el.dcr : 0,
          setter: (v) => {
            const next = { ...el };
            if (v > 0) next.dcr = v;
            else delete next.dcr;
            return next;
          },
        });
      if (typeof el.i_sat !== "string")
        out.push({
          key: "i_sat",
          label: "饱和电流 Isat",
          unit: "A",
          value: typeof el.i_sat === "number" ? el.i_sat : 0,
          setter: (v) => {
            const next = { ...el };
            if (v > 0) next.i_sat = v;
            else delete next.i_sat;
            return next;
          },
        });
      if (typeof el.l_sat !== "string")
        out.push({
          key: "l_sat",
          label: "饱和电感 Lsat",
          unit: "H",
          value: typeof el.l_sat === "number" ? el.l_sat : 0,
          setter: (v) => {
            const next = { ...el };
            if (v > 0) next.l_sat = v;
            else delete next.l_sat;
            return next;
          },
        });
    } else if (el.kind === "vsource" || el.kind === "isource") {
      const u = el.kind === "vsource" ? "V" : "A";
      if (el.waveform?.type === "dc" && typeof el.waveform.value === "number") {
        out.push({
          key: "waveform.value",
          label: "DC 值",
          unit: u,
          value: el.waveform.value,
          setter: (v) => ({ ...el, waveform: { ...el.waveform, value: v } }),
        });
      } else if (el.waveform?.type === "pulse") {
        out.push({
          key: "waveform.v1",
          label: "低电平 V1",
          unit: u,
          value: el.waveform.v1 ?? 0,
          setter: (v) => ({ ...el, waveform: { ...el.waveform, v1: v } }),
        });
        out.push({
          key: "waveform.v2",
          label: "高电平 V2",
          unit: u,
          value: el.waveform.v2 ?? 1,
          setter: (v) => ({ ...el, waveform: { ...el.waveform, v2: v } }),
        });
        out.push({
          key: "waveform.delay",
          label: "延时 Delay",
          unit: "s",
          value: el.waveform.delay ?? 0,
          setter: (v) => ({ ...el, waveform: { ...el.waveform, delay: v } }),
        });
        out.push({
          key: "waveform.width",
          label: "脉宽 Width",
          unit: "s",
          value: el.waveform.width ?? 0.005,
          setter: (v) => ({ ...el, waveform: { ...el.waveform, width: v } }),
        });
      } else if (el.waveform?.type === "sin") {
        out.push({
          key: "waveform.offset",
          label: "偏置 Offset",
          unit: u,
          value: el.waveform.offset ?? 0,
          setter: (v) => ({ ...el, waveform: { ...el.waveform, offset: v } }),
        });
        if (typeof el.waveform.amplitude === "number")
          out.push({
            key: "waveform.amplitude",
            label: "幅值 Amp",
            unit: u,
            value: el.waveform.amplitude,
            setter: (v) => ({ ...el, waveform: { ...el.waveform, amplitude: v } }),
          });
        if (typeof el.waveform.freq === "number")
          out.push({
            key: "waveform.freq",
            label: "频率 Freq",
            unit: "Hz",
            value: el.waveform.freq,
            setter: (v) => ({ ...el, waveform: { ...el.waveform, freq: v } }),
          });
      }
    } else if ((el.kind === "vcvs" || el.kind === "vccs") && typeof el.gain === "number") {
      out.push({ key: "gain", label: "Gain", unit: "", value: el.gain, setter: (v) => ({ ...el, gain: v }) });
    } else if (el.kind === "transformer") {
      if (typeof el.n_ratio === "number")
        out.push({ key: "n_ratio", label: "匝比 Ns/Np", unit: "", value: el.n_ratio, setter: (v) => ({ ...el, n_ratio: v }) });
      if (typeof el.lm === "number")
        out.push({ key: "lm", label: "励磁电感 Lm", unit: "H", value: el.lm, setter: (v) => ({ ...el, lm: v }) });
      if (typeof el.dcr !== "string")
        out.push({
          key: "dcr",
          label: "绕组 DCR",
          unit: "Ω",
          value: typeof el.dcr === "number" ? el.dcr : 0,
          setter: (v) => {
            const next = { ...el };
            if (v > 0) next.dcr = v;
            else delete next.dcr;
            return next;
          },
        });
      if (typeof el.lk !== "string")
        out.push({
          key: "lk",
          label: "漏感 Lk",
          unit: "H",
          value: typeof el.lk === "number" ? el.lk : 0,
          setter: (v) => {
            const next = { ...el };
            if (v > 0) next.lk = v;
            else delete next.lk;
            return next;
          },
        });
    } else if ((el.kind === "gain" || el.kind === "integrator") && typeof el.k === "number") {
      out.push({ key: "k", label: "比例 K (可正负)", unit: "", value: el.k, setter: (v) => ({ ...el, k: v }) });
    } else if (el.kind === "limiter") {
      if (typeof el.lo === "number")
        out.push({ key: "lo", label: "下限 Lo", unit: "", value: el.lo, setter: (v) => ({ ...el, lo: v }) });
      if (typeof el.hi === "number")
        out.push({ key: "hi", label: "上限 Hi", unit: "", value: el.hi, setter: (v) => ({ ...el, hi: v }) });
    } else if (el.kind === "sawtooth") {
      if (typeof el.freq === "number")
        out.push({ key: "freq", label: "频率", unit: "Hz", value: el.freq, setter: (v) => ({ ...el, freq: v }) });
      if (typeof el.amp === "number")
        out.push({ key: "amp", label: "幅值", unit: "V", value: el.amp, setter: (v) => ({ ...el, amp: v }) });
    } else if (el.kind === "compensator") {
      const ct = String(el.comp_type ?? "type3").toLowerCase();
      if (typeof el.f_ugf === "number")
        out.push({ key: "f_ugf", label: "积分带宽 f_ugf", unit: "Hz", value: el.f_ugf, setter: (v) => ({ ...el, f_ugf: v }) });
      if (ct !== "type1" && typeof el.f_z1 !== "string")
        out.push({ key: "f_z1", label: "零点 fz1", unit: "Hz", value: el.f_z1 ?? 1800, setter: (v) => ({ ...el, f_z1: v }) });
      if (ct !== "type1" && typeof el.f_p1 !== "string")
        out.push({ key: "f_p1", label: "极点 fp1", unit: "Hz", value: el.f_p1 ?? 70000, setter: (v) => ({ ...el, f_p1: v }) });
      if (ct === "type3" && typeof el.f_z2 !== "string")
        out.push({ key: "f_z2", label: "零点 fz2", unit: "Hz", value: el.f_z2 ?? 2500, setter: (v) => ({ ...el, f_z2: v }) });
      if (ct === "type3" && typeof el.f_p2 !== "string")
        out.push({ key: "f_p2", label: "极点 fp2", unit: "Hz", value: el.f_p2 ?? 90000, setter: (v) => ({ ...el, f_p2: v }) });
      out.push({ key: "r1_ref", label: "参考电阻 R1", unit: "Ω", value: el.r1_ref ?? 10000, setter: (v) => ({ ...el, r1_ref: v }) });
      out.push({ key: "lo", label: "输出下限 Lo", unit: "", value: el.lo ?? 0.05, setter: (v) => ({ ...el, lo: v }) });
      out.push({ key: "hi", label: "输出上限 Hi", unit: "", value: el.hi ?? 0.9, setter: (v) => ({ ...el, hi: v }) });
    } else if (el.kind === "comparator") {
      out.push({ key: "voh", label: "Voh", unit: "V", value: el.voh ?? 1, setter: (v) => ({ ...el, voh: v }) });
      out.push({ key: "vol", label: "Vol", unit: "V", value: el.vol ?? 0, setter: (v) => ({ ...el, vol: v }) });
      out.push({ key: "hyst", label: "迟滞 Hyst", unit: "V", value: el.hyst ?? 0, setter: (v) => ({ ...el, hyst: v }) });
    } else if (el.kind === "deadtime") {
      if (typeof el.t_dead === "number")
        out.push({ key: "t_dead", label: "死区时间 Tdead", unit: "s", value: el.t_dead, setter: (v) => ({ ...el, t_dead: v }) });
      out.push({ key: "vth", label: "阈值 Vth", unit: "V", value: el.vth ?? 0.5, setter: (v) => ({ ...el, vth: v }) });
    } else if (LOGIC_KINDS.has(el.kind)) {
      if (el.kind === "sr_latch") {
        out.push({ key: "min_off_time", label: "最小关断时间", unit: "s", value: el.min_off_time ?? el.minOffTime ?? 0,
          setter: (v) => { const { minOffTime, ...rest } = el; return { ...rest, min_off_time: Math.max(0, v) }; } });
      }
      out.push({ key: "vth", label: "阈值 Vth", unit: "V", value: el.vth ?? 0.5, setter: (v) => ({ ...el, vth: v }) });
      out.push({ key: "voh", label: "高电平 Voh", unit: "V", value: el.voh ?? 1, setter: (v) => ({ ...el, voh: v }) });
      out.push({ key: "vol", label: "低电平 Vol", unit: "V", value: el.vol ?? 0, setter: (v) => ({ ...el, vol: v }) });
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

      <datalist id="velopwl-net-suggestions">
        {allNetSuggestions.map((n) => (
          <option key={n} value={n} />
        ))}
      </datalist>

      <div className="inspector-body">
        {pane === "params" ? (
          <>
            <details className="parameter-editor">
              <summary>编辑基准参数</summary>
              <input className="input" list="base-params" placeholder="参数名" value={paramName}
                onChange={e => {
                  setParamName(e.target.value);
                  setParamInput(String(circuit?.parameters[e.target.value] ?? ""));
                  setParamError("");
                }} />
              <datalist id="base-params">{paramEntries.map(([k]) => <option key={k} value={k} />)}</datalist>
              <input className="input" placeholder="数值，如 47u" value={paramInput} onChange={e => setParamInput(e.target.value)} />
              <button className="btn" onClick={() => changeBase(false)}>{Object.hasOwn(circuit?.parameters ?? {}, paramName.trim()) ? "更新" : "新增"}</button>
              <button className="btn" disabled={!Object.hasOwn(circuit?.parameters ?? {}, paramName.trim())} onClick={() => changeBase(true)}>删除</button>
              {paramError && <div role="alert">{paramError}</div>}
            </details>
            {overrideCount > 0 && (
              <div className="override-banner">
                <span>已调谐 {overrideCount} 项参数</span>
                <button type="button" className="btn btn-xs" onClick={onResetAllOverrides}>
                  <RotateCcw size={11} /> 全部恢复
                </button>
              </div>
            )}

            {paramEntries.length === 0 ? (
              <div className="muted pad-sm">当前电路未定义全局 parameters。点击画布元件可直接检视编辑属性。</div>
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
              <div style={{ display: "inline-flex", alignItems: "center", gap: 6 }}>
                <input
                  type="text"
                  className="input-xs numeric"
                  style={{ width: 82, fontWeight: 700 }}
                  aria-label="元件标识 Label"
                  title="编辑元件标识 (RefDes/Label)，回车生效"
                  defaultValue={selectedEl.id}
                  key={`id-${selectedEl.id}`}
                  onBlur={(e) => {
                    const next = e.target.value.trim();
                    e.target.value = selectedEl.id;
                    if (next && next !== selectedEl.id) onRenameElement(selectedEl.id, next);
                  }}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      e.currentTarget.blur();
                    } else if (e.key === "Escape") {
                      e.currentTarget.value = selectedEl.id;
                      e.currentTarget.blur();
                    }
                  }}
                />
                <span className="badge-soft">{selectedEl.kind}</span>
              </div>
              <div className="btn-group">
                {onRotateElement && (
                  <button
                    type="button"
                    className="icon-btn"
                    onClick={() => onRotateElement(selectedEl.id)}
                    title="顺时针旋转 90° (R)"
                    aria-label="旋转90度"
                  >
                    <RotateCw size={13} />
                  </button>
                )}
                {onFlipElement && (
                  <>
                    <button
                      type="button"
                      className="icon-btn"
                      onClick={() => onFlipElement(selectedEl.id, "x")}
                      title="水平镜像 (X)"
                      aria-label="水平镜像"
                    >
                      <FlipHorizontal2 size={13} />
                    </button>
                    <button
                      type="button"
                      className="icon-btn"
                      onClick={() => onFlipElement(selectedEl.id, "y")}
                      title="垂直镜像 (Y)"
                      aria-label="垂直镜像"
                    >
                      <FlipVertical2 size={13} />
                    </button>
                  </>
                )}
                <button
                  type="button"
                  className="icon-btn danger"
                  onClick={() => onDeleteElement(selectedEl.id)}
                  title="删除该元件 (Delete)"
                  aria-label="删除元件"
                >
                  <Trash2 size={13} />
                </button>
                <button
                  type="button"
                  className="icon-btn"
                  onClick={() => onSelectElement(null)}
                  aria-label="取消选中元件"
                >
                  <X size={13} />
                </button>
              </div>
            </div>

            {/* Net Label / Global Power Port role selector */}
            {selectedEl.kind === "net_label" && (
              <div className="el-section">
                <div className="row">
                  <span className="section-label" style={{ marginBottom: 0 }}>端口样式</span>
                  <select
                    className="input-xs"
                    style={{ width: 112 }}
                    value={String(selectedEl.role ?? "label")}
                    onChange={(e) => {
                      const role = e.target.value;
                      onUpdateElementField(selectedEl.id, (el) => ({ ...el, role }));
                    }}
                  >
                    <option value="label">网络标号 Flag</option>
                    <option value="vcc">电源端口 VCC</option>
                    <option value="gnd">参考地 GND</option>
                    <option value="in">输入端口 IN</option>
                    <option value="out">输出端口 OUT</option>
                  </select>
                </div>
              </div>
            )}

            {/* AC Perturbation Source settings */}
            {selectedEl.kind === "ac_source" && (
              <div className="el-section">
                <div className="row" style={{ marginBottom: 6 }}>
                  <span className="section-label" style={{ marginBottom: 0 }}>扰动源类型</span>
                  <select
                    className="input-xs"
                    style={{ width: 108 }}
                    value={String(selectedEl.sourceType ?? "voltage")}
                    onChange={(e) => {
                      const st = e.target.value;
                      onUpdateElementField(selectedEl.id, (el) => ({
                        ...el,
                        sourceType: st,
                      }));
                    }}
                  >
                    <option value="voltage">电压源 (0V短路)</option>
                    <option value="current">电流源 (0A开路)</option>
                  </select>
                </div>
                <div className="row">
                  <span className="muted" style={{ fontSize: 11 }}>
                    DC/瞬态/POP 零影响；AC 扫频注入小信号激励
                  </span>
                </div>
              </div>
            )}

            {/* Dual-Terminal Bode Probe settings */}
            {selectedEl.kind === "bode_probe" && (
              <div className="el-section">
                <div className="row" style={{ marginBottom: 6 }}>
                  <span className="section-label" style={{ marginBottom: 0 }}>关联 AC 源</span>
                  <select
                    className="input-xs"
                    style={{ width: 108 }}
                    value={String(selectedEl.source ?? "")}
                    onChange={(e) => {
                      const src = e.target.value;
                      onUpdateElementField(selectedEl.id, (el) => ({
                        ...el,
                        source: src || undefined,
                      }));
                    }}
                  >
                    <option value="">自动匹配首个 AC 源</option>
                    {(circuit?.elements ?? [])
                      .filter((el) => el.kind === "ac_source" || el.kind === "vsource" || el.kind === "isource")
                      .map((el) => (
                        <option key={el.id} value={el.id}>
                          {el.id} ({el.kind})
                        </option>
                      ))}
                  </select>
                </div>
                <div className="muted numeric" style={{ fontSize: 11 }}>
                  T(s) = −V({selectedEl.num ?? "A"}) / V({selectedEl.den ?? "B"}) · 零电气负载
                </div>
              </div>
            )}

            {/* Waveform type selector for Vsource / Isource */}
            {(selectedEl.kind === "vsource" || selectedEl.kind === "isource") && (
              <div className="el-section">
                <div className="row">
                  <span className="section-label" style={{ marginBottom: 0 }}>激励波形类型</span>
                  <select
                    className="input-xs"
                    style={{ width: 92 }}
                    value={selectedEl.waveform?.type ?? "dc"}
                    onChange={(e) => {
                      const t = e.target.value;
                      onUpdateElementField(selectedEl.id, (el) => ({
                        ...el,
                        waveform:
                          t === "pulse"
                            ? { type: "pulse", v1: 0, v2: 1, delay: 0.002, rise: 1e-5, fall: 1e-5, width: 0.005, period: 0.02 }
                            : t === "sin"
                              ? { type: "sin", offset: 0, amplitude: 1, freq: 1000, phaseDeg: 0 }
                              : { type: "dc", value: 5 },
                      }));
                    }}
                  >
                    <option value="dc">DC 直流</option>
                    <option value="pulse">Pulse 脉冲</option>
                    <option value="sin">Sin 正弦</option>
                  </select>
                </div>
              </div>
            )}

            {/* Compensator Type I / II / III selector + direct Bode designer shortcut */}
            {selectedEl.kind === "compensator" && (
              <div className="el-section">
                <div className="row" style={{ marginBottom: 6 }}>
                  <span className="section-label" style={{ marginBottom: 0 }}>补偿器类型</span>
                  <select
                    className="input-xs"
                    style={{ width: 108 }}
                    value={String(selectedEl.comp_type ?? "type3")}
                    onChange={(e) => {
                      const t = e.target.value;
                      onUpdateElementField(selectedEl.id, (el) => ({
                        ...el,
                        comp_type: t,
                      }));
                    }}
                  >
                    <option value="type1">Type I (单积分)</option>
                    <option value="type2">Type II (单零极点)</option>
                    <option value="type3">Type III (双零极点)</option>
                  </select>
                </div>
                {onOpenCompDesigner && (
                  <button
                    type="button"
                    className="btn btn-xs primary"
                    style={{ width: "100%", justifyContent: "center" }}
                    onClick={onOpenCompDesigner}
                  >
                    在 Bode 图中交互设计零极点 & 运放 RC 预览 →
                  </button>
                )}
              </div>
            )}

            {/* Switch control mode selector */}
            {selectedEl.kind === "pwl_switch" && (
              <div className="el-section">
                <div className="row">
                  <span className="section-label" style={{ marginBottom: 0 }}>驱动控制模式</span>
                  <select
                    className="input-xs"
                    style={{ width: 98 }}
                    value={selectedEl.control?.type ?? "clock"}
                    onChange={(e) => {
                      const t = e.target.value;
                      onUpdateElementField(selectedEl.id, (el) => ({
                        ...el,
                        control:
                          t === "signal"
                            ? { type: "signal", signal: "gate", vth: 0.5 }
                            : { type: "clock", freq: 200000, duty: 0.5, phaseDeg: 0 },
                      }));
                    }}
                  >
                    <option value="clock">Clock 时钟</option>
                    <option value="signal">Signal 信号</option>
                  </select>
                </div>
              </div>
            )}

            {/* Multi-input logic gate dynamic ports (AND/OR/NAND/NOR/XOR) */}
            {MULTI_INPUT_LOGIC_KINDS.has(selectedEl.kind) && (
              <div className="el-section">
                <div className="row" style={{ marginBottom: 6 }}>
                  <span className="section-label" style={{ marginBottom: 0 }}>逻辑门输入端口</span>
                  <button
                    type="button"
                    className="btn btn-xs"
                    onClick={() =>
                      onUpdateElementField(selectedEl.id, (el) => ({
                        ...el,
                        ins: [...(el.ins ?? []), `in${(el.ins ?? []).length + 1}`],
                      }))
                    }
                  >
                    <Plus size={11} /> 加端口
                  </button>
                </div>
                {(selectedEl.ins ?? []).map((sig: string, idx: number) => (
                  <div key={`${selectedEl.id}-lin-${idx}`} className="row" style={{ marginBottom: 4, gap: 4 }}>
                    <span className="muted numeric" style={{ width: 20 }}>
                      {String.fromCharCode(65 + (idx % 26))}
                    </span>
                    <input
                      type="text"
                      list="velopwl-net-suggestions"
                      className="input-xs numeric"
                      style={{ flex: 1 }}
                      defaultValue={sig}
                      key={`${selectedEl.id}-lsig-${idx}-${sig}`}
                      aria-label={`输入端 ${idx+1}`}
                      onBlur={e => {
                        const value = e.currentTarget.value.trim();
                        e.currentTarget.value = value || sig;
                        if (value && value !== sig) onUpdateElementPin(selectedEl.id, `ins:${idx}`, value);
                      }}
                      onKeyDown={e => {
                        if (e.nativeEvent.isComposing) return;
                        if (e.key === "Escape") e.currentTarget.value = sig;
                        if (e.key === "Enter" || e.key === "Escape") e.currentTarget.blur();
                      }}
                    />
                    {(selectedEl.ins ?? []).length > 2 && (
                      <button
                        type="button"
                        className="icon-btn danger"
                        onClick={() =>
                          onUpdateElementField(selectedEl.id, (el) => ({
                            ...el,
                            ins: (el.ins ?? []).filter((_: any, i: number) => i !== idx),
                          }))
                        }
                      >
                        <X size={11} />
                      </button>
                    )}
                  </div>
                ))}
              </div>
            )}

            {/* Summer multi-port weighted inputs (addition/subtraction/scale +/-) */}
            {selectedEl.kind === "summer" && (
              <div className="el-section">
                <div className="row" style={{ marginBottom: 6 }}>
                  <span className="section-label" style={{ marginBottom: 0 }}>加减/比例输入端 (多端口)</span>
                  <button
                    type="button"
                    className="btn btn-xs"
                    onClick={() =>
                      onUpdateElementField(selectedEl.id, (el) => ({
                        ...el,
                        ins: [...(el.ins ?? []), "vout"],
                        weights: [...(el.weights ?? []), -1.0],
                      }))
                    }
                  >
                    <Plus size={11} /> 输入端
                  </button>
                </div>
                {(selectedEl.ins ?? []).map((sig: string, idx: number) => {
                  const w: number = (selectedEl.weights ?? [])[idx] ?? 1.0;
                  return (
                    <div key={`${selectedEl.id}-in-${idx}`} className="row" style={{ marginBottom: 4, gap: 4 }}>
                      <input
                        type="number"
                        step="0.1"
                        className="input-xs numeric"
                        style={{ width: 56 }}
                        title="加减比例权重（正=加，负=减）"
                        value={w}
                        onChange={(e) => {
                          const nw = Number(e.target.value);
                          if (!Number.isFinite(nw)) return;
                          onUpdateElementField(selectedEl.id, (el) => {
                            const ws = [...(el.weights ?? [])];
                            ws[idx] = nw;
                            return { ...el, weights: ws };
                          });
                        }}
                      />
                      <span className="muted">×</span>
                      <input
                        type="text"
                        list="velopwl-net-suggestions"
                        className="input-xs numeric"
                        style={{ flex: 1 }}
                        defaultValue={sig}
                        key={`${selectedEl.id}-sig-${idx}-${sig}`}
                        aria-label={`输入端 ${idx+1}`}
                      onBlur={e => {
                        const value = e.currentTarget.value.trim();
                        e.currentTarget.value = value || sig;
                        if (value && value !== sig) onUpdateElementPin(selectedEl.id, `ins:${idx}`, value);
                      }}
                      onKeyDown={e => {
                        if (e.nativeEvent.isComposing) return;
                        if (e.key === "Escape") e.currentTarget.value = sig;
                        if (e.key === "Enter" || e.key === "Escape") e.currentTarget.blur();
                      }}
                      />
                      {(selectedEl.ins ?? []).length > 1 && (
                        <button
                          type="button"
                          className="icon-btn danger"
                          onClick={() =>
                            onUpdateElementField(selectedEl.id, (el) => ({
                              ...el,
                              ins: (el.ins ?? []).filter((_: any, i: number) => i !== idx),
                              weights: (el.weights ?? []).filter((_: any, i: number) => i !== idx),
                            }))
                          }
                        >
                          <X size={11} />
                        </button>
                      )}
                    </div>
                  );
                })}
              </div>
            )}

            {(() => {
              const pinFields = getEditablePinFields(selectedEl);
              if (pinFields.length === 0) return null;
              return (
                <div className="el-section">
                  <div className="section-label">引脚连接（回车应用）</div>
                  {pinFields.map(pf => outputConflict(circuit, selectedEl.id, pf.field, pf.value))
                    .filter(Boolean).map(message => <div key={message} className="c3" role="alert">{message}</div>)}
                  {pinFields.map((pf) => (
                    <div key={`${selectedEl.id}-${pf.field}`} className="row" style={{ marginBottom: 4 }}>
                      <span className="muted">{pf.label}</span>
                      <input
                        type="text"
                        list={isSignalOutput(pf.field) ? undefined : "velopwl-net-suggestions"}
                        aria-label={pf.label}
                        aria-invalid={!!outputConflict(circuit, selectedEl.id, pf.field, pf.value)}
                        className="input-sm numeric"
                        style={{ width: 112, textAlign: "left" }}
                        defaultValue={pf.value}
                        key={`${selectedEl.id}-${pf.field}-${pf.value}`}
                        onBlur={(e) => {
                          e.currentTarget.value = e.currentTarget.value.trim() || pf.value;
                          if (e.target.value !== pf.value) {
                            const value = e.target.value;
                            if (outputConflict(circuit, selectedEl.id, pf.field, value.trim())) e.target.value = pf.value;
                            onUpdateElementPin(selectedEl.id, pf.field, value);
                          }
                        }}
                        onKeyDown={(e) => {
                          if (e.nativeEvent.isComposing) return;
                          if (e.key === "Escape") e.currentTarget.value = pf.value;
                          if (e.key === "Enter" || e.key === "Escape") e.currentTarget.blur();
                        }}
                      />
                    </div>
                  ))}
                </div>
              );
            })()}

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
                    <div key={f.key} className="row" style={{ marginBottom: 4 }}>
                      <span className="muted">
                        {f.label} {f.unit ? `(${f.unit})` : ""}
                      </span>
                      <input
                        type="text"
                        className="input-sm numeric"
                        defaultValue={formatSI(f.value, "", 4)}
                        key={`${selectedEl.id}-${f.key}-${f.value}`}
                        onBlur={(e) => {
                          if (e.target.value === e.target.defaultValue) return;
                          const parsed = parseSIInput(e.target.value);
                          if (parsed !== null && parsed !== f.value) {
                            onUpdateElementField(selectedEl.id, f.setter.bind(null, parsed));
                          }
                        }}
                        onKeyDown={(e) => {
                          if (e.key === "Enter") {
                            if (e.currentTarget.value === e.currentTarget.defaultValue) return;
                            const parsed = parseSIInput(e.currentTarget.value);
                            if (parsed !== null) {
                              onUpdateElementField(selectedEl.id, f.setter.bind(null, parsed));
                            }
                          }
                        }}
                      />
                    </div>
                  ))}
                </div>
              );
            })()}

            <div className="el-section">
              <div className="section-label">原始 IR 定义</div>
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
