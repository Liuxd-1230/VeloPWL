import { useState } from "react";
import { Check, Crosshair, Sparkles, X } from "lucide-react";
import { apiCanvasTool } from "../api";
import type { AcPoint, CircuitIR } from "../types";
import {
  designKFactorClient,
  synthesizeRcBom,
  type CompDesignState,
  type CompType,
  type PredictedLoopResult,
  type RcNetworkBom,
} from "../lib/compensator";
import { formatFreq, formatSI, parseSIInput } from "../lib/format";

export type CompPickTarget = "fUgf" | "fZ1" | "fP1" | "fZ2" | "fP2" | null;

interface CompensatorDesignerProps {
  circuit: CircuitIR | null;
  overrides: Record<string, number>;
  state: CompDesignState;
  pickTarget: CompPickTarget;
  plantPoints: AcPoint[];
  predicted: PredictedLoopResult;
  hasExistingComp: boolean;
  onChange: (next: CompDesignState) => void;
  onPickTargetChange: (t: CompPickTarget) => void;
  onApplyToSchematic: (state: CompDesignState) => void;
  onClose: () => void;
}

/** Crisp SVG op-amp RC preview circuit showing exact synthesized R1/R2/R3/C1/C2/C3 values. */
function OpAmpRcPreviewSvg({ bom }: { bom: RcNetworkBom }) {
  const fmtR = (v: number | null) => (v !== null ? formatSI(v, "Ω", 3) : "—");
  const fmtC = (v: number | null) => (v !== null ? formatSI(v, "F", 3) : "—");

  return (
    <svg
      className="comp-rc-svg"
      viewBox="0 0 300 132"
      fill="none"
      role="img"
      aria-label={`Type ${bom.compType.slice(4)} 运放补偿电路预览`}
    >
      {/* Op-Amp body */}
      <polygon
        points="154,54 206,82 154,110"
        stroke="var(--ch2)"
        strokeWidth="1.8"
        fill="color-mix(in srgb, var(--ch2) 7%, transparent)"
        strokeLinejoin="round"
      />
      <text x="160" y="74" fill="var(--ink)" fontSize="10" fontWeight="700">
        −
      </text>
      <text x="160" y="99" fill="var(--ink)" fontSize="10" fontWeight="700">
        +
      </text>
      {/* Vref to non-inverting + */}
      <path d="M126 95h28" stroke="var(--wire)" strokeWidth="1.5" />
      <text x="122" y="98" textAnchor="end" fill="var(--muted)" fontSize="9">
        Vref
      </text>

      {/* Output lead */}
      <path d="M206 82h66" stroke="var(--wire)" strokeWidth="1.7" />
      <circle cx="242" cy="82" r="2.6" fill="var(--ch2)" />
      <text x="275" y="85" fill="var(--ch1)" fontSize="9.5" fontWeight="700">
        Vcomp
      </text>

      {/* Summing junction node */}
      <circle cx="122" cy="70" r="2.6" fill="var(--ch2)" />
      <path d="M122 70h32" stroke="var(--wire)" strokeWidth="1.6" />

      {/* Input branch: Vout -> R1 -> summing node */}
      <text x="6" y="73" fill="var(--ch1)" fontSize="9.5" fontWeight="700">
        Vout
      </text>
      <path d="M32 70h20" stroke="var(--wire)" strokeWidth="1.6" />
      <rect x="52" y="64" width="38" height="12" rx="2" stroke="var(--ink)" strokeWidth="1.5" fill="var(--bg)" />
      <path d="M90 70h32" stroke="var(--wire)" strokeWidth="1.6" />
      <text x="71" y="88" textAnchor="middle" fill="var(--ink)" fontSize="8.5" className="numeric">
        R1 {fmtR(bom.r1Ohm)}
      </text>

      {/* Type III parallel input lead network: R3 + C3 across R1 */}
      {bom.compType === "type3" && (
        <g>
          <path d="M40 70V42h10" stroke="var(--ch4)" strokeWidth="1.4" />
          <rect x="50" y="37" width="24" height="10" rx="2" stroke="var(--ch4)" strokeWidth="1.4" fill="var(--bg)" />
          <path d="M74 42h10" stroke="var(--ch4)" strokeWidth="1.4" />
          <path d="M84 35v14M89 35v14" stroke="var(--ch4)" strokeWidth="1.7" />
          <path d="M89 42h20v28" stroke="var(--ch4)" strokeWidth="1.4" />
          <text x="74" y="30" textAnchor="middle" fill="var(--ch4)" fontSize="8.2" className="numeric">
            R3 {fmtR(bom.r3Ohm)} · C3 {fmtC(bom.c3F)}
          </text>
        </g>
      )}

      {/* Feedback main branch: Type I (C1 only) or Type II/III (R2 + C1) */}
      <path d="M122 70V34h26" stroke="var(--wire)" strokeWidth="1.5" />
      {bom.compType === "type1" ? (
        <g>
          <path d="M148 34h30" stroke="var(--wire)" strokeWidth="1.5" />
          <path d="M178 26v16M184 26v16" stroke="var(--ch1)" strokeWidth="1.9" />
          <path d="M184 34h58v48" stroke="var(--wire)" strokeWidth="1.5" />
          <text x="181" y="21" textAnchor="middle" fill="var(--ch1)" fontSize="8.8" className="numeric">
            C1 {fmtC(bom.c1F)}
          </text>
        </g>
      ) : (
        <g>
          {/* R2 + C1 */}
          <rect x="148" y="29" width="32" height="10" rx="2" stroke="var(--ch1)" strokeWidth="1.5" fill="var(--bg)" />
          <path d="M180 34h16" stroke="var(--wire)" strokeWidth="1.5" />
          <path d="M196 27v14M202 27v14" stroke="var(--ch1)" strokeWidth="1.8" />
          <path d="M202 34h40v48" stroke="var(--wire)" strokeWidth="1.5" />
          <text x="186" y="49" textAnchor="middle" fill="var(--ch1)" fontSize="8.2" className="numeric">
            R2 {fmtR(bom.r2Ohm)} · C1 {fmtC(bom.c1F)}
          </text>
          {/* C2 parallel HF pole */}
          <path d="M122 34V14h62" stroke="var(--ch3)" strokeWidth="1.4" />
          <path d="M184 7v14M190 7v14" stroke="var(--ch3)" strokeWidth="1.8" />
          <path d="M190 14h52v20" stroke="var(--ch3)" strokeWidth="1.4" />
          <text x="187" y="10" textAnchor="middle" fill="var(--ch3)" fontSize="8.2" className="numeric">
            C2 {fmtC(bom.c2F)}
          </text>
        </g>
      )}
    </svg>
  );
}

function FreqInputChip({
  label,
  value,
  active,
  accent,
  onPickToggle,
  onCommit,
}: {
  label: string;
  value: number;
  active: boolean;
  accent?: string;
  onPickToggle: () => void;
  onCommit: (hz: number) => void;
}) {
  const [text, setText] = useState(formatSI(value, "", 3));
  const [editing, setEditing] = useState(false);

  const displayed = editing ? text : formatSI(value, "", 3);

  return (
    <div className={`comp-pz-row ${active ? "is-picking" : ""}`}>
      <button
        type="button"
        className={`btn btn-xs comp-pick-btn ${active ? "primary" : ""}`}
        onClick={onPickToggle}
        title={`开启后直接在左侧 Bode 图上点击放置 ${label}`}
      >
        <Crosshair size={11} style={accent ? { color: active ? undefined : accent } : undefined} />
        {label}
      </button>
      <input
        type="text"
        className="input-xs numeric"
        style={{ flex: 1, width: "100%" }}
        aria-label={`${label} 频率 (Hz)`}
        value={displayed}
        onFocus={() => {
          setText(formatSI(value, "", 3));
          setEditing(true);
        }}
        onChange={(e) => setText(e.target.value)}
        onBlur={() => {
          setEditing(false);
          const v = parseSIInput(text);
          if (v !== null && v > 0) onCommit(v);
        }}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            const v = parseSIInput(text);
            if (v !== null && v > 0) {
              onCommit(v);
              setEditing(false);
            }
          }
        }}
      />
      <span className="muted" style={{ fontSize: 10, minWidth: 16 }}>
        Hz
      </span>
    </div>
  );
}

export function CompensatorDesigner({
  circuit,
  overrides,
  state,
  pickTarget,
  plantPoints,
  predicted,
  hasExistingComp,
  onChange,
  onPickTargetChange,
  onApplyToSchematic,
  onClose,
}: CompensatorDesignerProps) {
  const [targetFc, setTargetFc] = useState("15k");
  const [targetPm, setTargetPm] = useState("60");
  const [r1Draft, setR1Draft] = useState(formatSI(state.r1Ohm, "", 3));
  const [r1Editing, setR1Editing] = useState(false);
  const [busyAuto, setBusyAuto] = useState(false);
  const [synthNote, setSynthNote] = useState<string | null>(null);

  const bom = synthesizeRcBom(state);

  const setType = (t: CompType) => {
    setSynthNote(null);
    onChange({ ...state, compType: t });
    if (t === "type1" && pickTarget && pickTarget !== "fUgf") onPickTargetChange("fUgf");
    if (t === "type2" && (pickTarget === "fZ2" || pickTarget === "fP2")) onPickTargetChange("fZ1");
  };

  const handleAutoDesign = async () => {
    const fc = parseSIInput(targetFc) ?? 15000;
    const pm = Number(targetPm) || 60;
    setSynthNote(null);
    if (circuit) {
      setBusyAuto(true);
      try {
        const res = await apiCanvasTool("design_compensator", {
          circuit,
          overrides,
          comp_type: state.compType,
          target_fc_hz: fc,
          target_pm_deg: pm,
          r1_ohm: state.r1Ohm,
          apply: false,
        });
        const sp = res?.design?.spec;
        if (sp && typeof sp.f_ugf_hz === "number") {
          onChange({
            compType: state.compType,
            fUgf: Number(sp.f_ugf_hz.toPrecision(4)),
            fZ1: Number((sp.f_z1_hz ?? state.fZ1).toPrecision(4)),
            fP1: Number((sp.f_p1_hz ?? state.fP1).toPrecision(4)),
            fZ2: Number((sp.f_z2_hz ?? state.fZ2).toPrecision(4)),
            fP2: Number((sp.f_p2_hz ?? state.fP2).toPrecision(4)),
            r1Ohm: state.r1Ohm,
          });
          const notes: string[] = res?.design?.notes ?? [];
          if (notes.length > 0) {
            setSynthNote(notes[0]);
          } else if (
            typeof res?.design?.predicted_fc_hz === "number" &&
            typeof res?.design?.predicted_phase_margin_deg === "number"
          ) {
            setSynthNote(
              `闭环实测校正：fc=${formatFreq(res.design.predicted_fc_hz)}, PM=${res.design.predicted_phase_margin_deg.toFixed(1)}°`
            );
          }
          return;
        }
      } catch {
        // fallback to client analytical K-Factor below
      } finally {
        setBusyAuto(false);
      }
    }
    const next = designKFactorClient(state.compType, plantPoints, fc, pm, state.r1Ohm);
    onChange(next);
  };

  const pickLabelMap: Record<Exclude<CompPickTarget, null>, string> = {
    fUgf: "积分带宽 f_ugf",
    fZ1: "零点 fz1",
    fP1: "极点 fp1",
    fZ2: "零点 fz2",
    fP2: "极点 fp2",
  };

  return (
    <aside className="comp-designer" aria-label="1~3 型补偿器极零点设计二级菜单">
      <div className="comp-head">
        <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
          <strong style={{ fontSize: 12 }}>补偿器设计</strong>
          <div className="seg seg-sm" role="tablist" aria-label="补偿器类型">
            {(["type1", "type2", "type3"] as CompType[]).map((t, i) => (
              <button
                key={t}
                type="button"
                role="tab"
                aria-selected={state.compType === t}
                className={state.compType === t ? "active" : ""}
                onClick={() => setType(t)}
              >
                Type {i + 1}
              </button>
            ))}
          </div>
        </div>
        <button type="button" className="icon-btn" onClick={onClose} aria-label="关闭补偿设计">
          <X size={13} />
        </button>
      </div>

      {pickTarget && (
        <div className="comp-pick-banner">
          <Crosshair size={12} />
          <span>
            点击左侧 Bode 图放置 <strong>{pickLabelMap[pickTarget]}</strong>
          </span>
          <button
            type="button"
            className="btn btn-xs"
            onClick={() => onPickTargetChange(null)}
          >
            完成
          </button>
        </div>
      )}

      {/* K-Factor quick auto-synthesis row */}
      <div className="comp-auto-row">
        <label className="inline-field">
          <span>fc</span>
          <input
            type="text"
            className="input-xs numeric"
            style={{ width: 52 }}
            value={targetFc}
            onChange={(e) => setTargetFc(e.target.value)}
            aria-label="目标穿越频率"
          />
        </label>
        <label className="inline-field">
          <span>PM°</span>
          <input
            type="number"
            className="input-xs numeric"
            style={{ width: 44 }}
            value={targetPm}
            min={25}
            max={85}
            onChange={(e) => setTargetPm(e.target.value)}
            aria-label="目标相位裕度"
          />
        </label>
        <button
          type="button"
          className="btn btn-xs primary"
          disabled={busyAuto}
          onClick={() => void handleAutoDesign()}
          title="基于真实 PWL 闭环 Floquet AC 自洽迭代，精准锁定目标穿越频率与相位裕度"
        >
          <Sparkles size={11} /> {busyAuto ? "校正中…" : "自动综合"}
        </button>
      </div>
      {synthNote && (
        <div className="muted numeric" style={{ fontSize: 10.5, lineHeight: 1.35 }}>
          {synthNote}
        </div>
      )}

      {/* Pole / Zero interactive pickers */}
      <div className="comp-pz-grid">
        <FreqInputChip
          label="f_ugf"
          value={state.fUgf}
          active={pickTarget === "fUgf"}
          accent="var(--ch1)"
          onPickToggle={() => onPickTargetChange(pickTarget === "fUgf" ? null : "fUgf")}
          onCommit={(v) => onChange({ ...state, fUgf: v })}
        />
        {(state.compType === "type2" || state.compType === "type3") && (
          <>
            <FreqInputChip
              label="fz1"
              value={state.fZ1}
              active={pickTarget === "fZ1"}
              accent="var(--ch4)"
              onPickToggle={() => onPickTargetChange(pickTarget === "fZ1" ? null : "fZ1")}
              onCommit={(v) =>
                onChange({ ...state, fZ1: v, fP1: Math.max(state.fP1, v * 1.1) })
              }
            />
            <FreqInputChip
              label="fp1"
              value={state.fP1}
              active={pickTarget === "fP1"}
              accent="var(--ch3)"
              onPickToggle={() => onPickTargetChange(pickTarget === "fP1" ? null : "fP1")}
              onCommit={(v) =>
                onChange({ ...state, fP1: Math.max(v, state.fZ1 * 1.05) })
              }
            />
          </>
        )}
        {state.compType === "type3" && (
          <>
            <FreqInputChip
              label="fz2"
              value={state.fZ2}
              active={pickTarget === "fZ2"}
              accent="var(--ch4)"
              onPickToggle={() => onPickTargetChange(pickTarget === "fZ2" ? null : "fZ2")}
              onCommit={(v) =>
                onChange({ ...state, fZ2: v, fP2: Math.max(state.fP2, v * 1.1) })
              }
            />
            <FreqInputChip
              label="fp2"
              value={state.fP2}
              active={pickTarget === "fP2"}
              accent="var(--ch3)"
              onPickToggle={() => onPickTargetChange(pickTarget === "fP2" ? null : "fP2")}
              onCommit={(v) =>
                onChange({ ...state, fP2: Math.max(v, state.fZ2 * 1.05) })
              }
            />
          </>
        )}
        <div className="comp-pz-row">
          <span className="muted" style={{ fontSize: 11, minWidth: 46 }}>
            参考 R1
          </span>
          <input
            type="text"
            className="input-xs numeric"
            style={{ flex: 1, width: "100%" }}
            aria-label="参考电阻 R1 (Ω)"
            value={r1Editing ? r1Draft : formatSI(state.r1Ohm, "", 3)}
            onFocus={() => {
              setR1Draft(formatSI(state.r1Ohm, "", 3));
              setR1Editing(true);
            }}
            onChange={(e) => setR1Draft(e.target.value)}
            onBlur={() => {
              setR1Editing(false);
              const v = parseSIInput(r1Draft);
              if (v !== null && v >= 100) onChange({ ...state, r1Ohm: v });
            }}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                const v = parseSIInput(r1Draft);
                if (v !== null && v >= 100) {
                  onChange({ ...state, r1Ohm: v });
                  setR1Editing(false);
                }
              }
            }}
          />
          <span className="muted" style={{ fontSize: 10, minWidth: 16 }}>
            Ω
          </span>
        </div>
      </div>

      {/* Live predicted loop performance */}
      <div className="comp-pred-strip numeric">
        <span>
          预测 fc <strong>{predicted.fcHz ? formatFreq(predicted.fcHz) : "—"}</strong>
        </span>
        <span>
          PM{" "}
          <strong
            className={
              predicted.phaseMarginDeg !== null && predicted.phaseMarginDeg >= 45
                ? "c4"
                : "c3"
            }
          >
            {predicted.phaseMarginDeg !== null
              ? `${predicted.phaseMarginDeg.toFixed(1)}°`
              : "—"}
          </strong>
        </span>
        <span>
          GM{" "}
          <strong>
            {predicted.gainMarginDb !== null
              ? `${predicted.gainMarginDb.toFixed(1)} dB`
              : "—"}
          </strong>
        </span>
        <span>
          中频{" "}
          <strong>{bom.midbandGainDb.toFixed(1)} dB</strong>
        </span>
      </div>

      {/* Real-time Op-Amp RC schematic preview with calculated component values */}
      <div className="comp-rc-box">
        <div className="comp-rc-title">
          <span>运放 RC 电路与元件参数预览</span>
          <span className="muted numeric">DC UGF {formatFreq(bom.dcUgfHz)}</span>
        </div>
        <OpAmpRcPreviewSvg bom={bom} />
      </div>

      <button
        type="button"
        className="btn primary"
        style={{ width: "100%", justifyContent: "center" }}
        onClick={() => onApplyToSchematic(state)}
      >
        <Check size={13} />
        {hasExistingComp ? "应用到原理图 COMP 模块并仿真" : "插入 COMP 模块闭环并仿真"}
      </button>
    </aside>
  );
}
