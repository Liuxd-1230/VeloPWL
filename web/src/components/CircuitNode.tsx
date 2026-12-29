import { Handle, Position, type NodeProps } from "@xyflow/react";
import type { CircuitNodeData } from "../lib/circuitLayout";

function ElementSymbol({ kind }: { kind: string }) {
  const stroke = "currentColor";
  switch (kind) {
    case "vsource":
      return (
        <svg width="26" height="26" viewBox="0 0 26 26" fill="none" aria-hidden="true">
          <circle cx="13" cy="13" r="9.5" stroke={stroke} strokeWidth="1.6" />
          <path d="M13 7.5v4M11 9.5h4M11 17h4" stroke={stroke} strokeWidth="1.5" strokeLinecap="round" />
        </svg>
      );
    case "isource":
      return (
        <svg width="26" height="26" viewBox="0 0 26 26" fill="none" aria-hidden="true">
          <circle cx="13" cy="13" r="9.5" stroke={stroke} strokeWidth="1.6" />
          <path d="M13 18V8m0 0-3 3m3-3 3 3" stroke={stroke} strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" />
        </svg>
      );
    case "pwl_switch":
      return (
        <svg width="26" height="26" viewBox="0 0 26 26" fill="none" aria-hidden="true">
          <path d="M2 15h6l8-7m2 7h6" stroke={stroke} strokeWidth="1.7" strokeLinecap="round" />
          <circle cx="8" cy="15" r="1.8" fill={stroke} />
          <circle cx="18" cy="15" r="1.8" fill={stroke} />
          <path d="M13 21v-5" stroke="var(--ch1)" strokeWidth="1.5" strokeDasharray="2 2" />
        </svg>
      );
    case "diode":
      return (
        <svg width="26" height="26" viewBox="0 0 26 26" fill="none" aria-hidden="true">
          <path d="M3 13h6m8 0h6" stroke={stroke} strokeWidth="1.6" strokeLinecap="round" />
          <polygon points="9,8 17,13 9,18" stroke={stroke} strokeWidth="1.6" fill="none" strokeLinejoin="round" />
          <path d="M17.5 8v10" stroke={stroke} strokeWidth="1.8" strokeLinecap="round" />
        </svg>
      );
    case "inductor":
      return (
        <svg width="26" height="26" viewBox="0 0 26 26" fill="none" aria-hidden="true">
          <path
            d="M2 15h3a2.7 2.7 0 0 1 5.4 0 2.7 2.7 0 0 1 5.4 0 2.7 2.7 0 0 1 5.4 0H24"
            stroke={stroke}
            strokeWidth="1.7"
            strokeLinecap="round"
          />
        </svg>
      );
    case "capacitor":
      return (
        <svg width="26" height="26" viewBox="0 0 26 26" fill="none" aria-hidden="true">
          <path d="M3 13h7.5M15.5 13H23" stroke={stroke} strokeWidth="1.6" strokeLinecap="round" />
          <path d="M10.5 6.5v13M15.5 6.5v13" stroke={stroke} strokeWidth="2" strokeLinecap="round" />
        </svg>
      );
    case "resistor":
      return (
        <svg width="26" height="26" viewBox="0 0 26 26" fill="none" aria-hidden="true">
          <path
            d="M2 13h3.5l1.7-4 2.8 8 2.8-8 2.8 8 2.8-8 1.6 4H24"
            stroke={stroke}
            strokeWidth="1.6"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </svg>
      );
    case "comparator":
      return (
        <svg width="26" height="26" viewBox="0 0 26 26" fill="none" aria-hidden="true">
          <polygon points="5,5 22,13 5,21" stroke={stroke} strokeWidth="1.6" fill="none" strokeLinejoin="round" />
          <path d="M7.5 10.5h3M9 9v3M7.5 15.8h3" stroke={stroke} strokeWidth="1.3" strokeLinecap="round" />
        </svg>
      );
    case "sawtooth":
      return (
        <svg width="26" height="26" viewBox="0 0 26 26" fill="none" aria-hidden="true">
          <path d="M3 18l7-10v10l7-10v10l6-8" stroke={stroke} strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" />
        </svg>
      );
    case "integrator":
      return (
        <svg width="26" height="26" viewBox="0 0 26 26" fill="none" aria-hidden="true">
          <rect x="4" y="4" width="18" height="18" rx="3" stroke={stroke} strokeWidth="1.5" />
          <path d="M15 8c-1.5 0-2 .8-2 2v6c0 1.2-.5 2-2 2" stroke={stroke} strokeWidth="1.7" strokeLinecap="round" />
        </svg>
      );
    case "limiter":
      return (
        <svg width="26" height="26" viewBox="0 0 26 26" fill="none" aria-hidden="true">
          <rect x="4" y="4" width="18" height="18" rx="3" stroke={stroke} strokeWidth="1.5" />
          <path d="M6.5 17.5h3.5l6-9h3.5" stroke={stroke} strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" />
        </svg>
      );
    case "summer":
      return (
        <svg width="26" height="26" viewBox="0 0 26 26" fill="none" aria-hidden="true">
          <circle cx="13" cy="13" r="9" stroke={stroke} strokeWidth="1.6" />
          <path d="M16 9h-6l3.5 4-3.5 4h6" stroke={stroke} strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" />
        </svg>
      );
    case "gain":
      return (
        <svg width="26" height="26" viewBox="0 0 26 26" fill="none" aria-hidden="true">
          <polygon points="6,6 21,13 6,20" stroke={stroke} strokeWidth="1.6" fill="none" strokeLinejoin="round" />
        </svg>
      );
    default:
      return (
        <svg width="26" height="26" viewBox="0 0 26 26" fill="none" aria-hidden="true">
          <rect x="4" y="6" width="18" height="14" rx="3" stroke={stroke} strokeWidth="1.6" />
        </svg>
      );
  }
}

export function CircuitNode({ data, selected }: NodeProps) {
  const d = data as CircuitNodeData;
  const cls = [
    "cnode",
    d.isControl ? "cnode-ctrl" : "cnode-pwr",
    selected ? "is-selected" : "",
    d.toolMode === "probe" && d.probeChannel ? "is-probeable" : "",
    d.probeActive ? "is-probed" : "",
  ]
    .filter(Boolean)
    .join(" ");

  return (
    <div className={cls}>
      <Handle type="target" position={Position.Left} className="chandle" />
      <Handle type="source" position={Position.Right} className="chandle" />

      {d.probeText && (
        <div
          className={`probe-pill ${d.probeChannel ? `ch-${d.probeChannel}` : ""} ${d.probeActive ? "active" : ""}`}
          title="实时探针读数"
        >
          {d.probeText}
        </div>
      )}

      <div className="cnode-head">
        <span className="cnode-symbol">
          <ElementSymbol kind={d.element.kind} />
        </span>
        <div className="cnode-meta">
          <div className="cnode-id-row">
            <span className="cnode-id">{d.element.id}</span>
            {d.hasOverride && <span className="override-dot" title="参数已调谐（覆盖默认值）" />}
          </div>
          <span className="cnode-kind">{d.element.kind}</span>
        </div>
      </div>

      <div className="cnode-val numeric">{d.primaryValue}</div>

      <div className="cnode-foot">
        <span className="cnode-nets">{d.secondaryInfo}</span>
        {d.isGrounded && (
          <span className="gnd-tag" title="连接参考地 gnd">
            ⏚
          </span>
        )}
      </div>
    </div>
  );
}
