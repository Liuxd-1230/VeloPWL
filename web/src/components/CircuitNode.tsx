import { Handle, Position, type NodeProps } from "@xyflow/react";
import { getDevicePorts } from "../lib/circuitEdit";
import type { CircuitNodeData, JunctionNodeData } from "../lib/circuitLayout";

/** Crisp electrical T-junction / solder dot positioned on exact bus centerlines. */
export function JunctionNode({ data }: NodeProps) {
  const d = data as JunctionNodeData;
  return (
    <div className={`junc-node ${d.isBode ? "is-bode" : d.isProbed ? "is-probed" : ""}`} title={`节点 ${d.netName}`}>
      <Handle type="target" id="left" position={Position.Left} className="junc-handle" />
      <Handle type="source" id="right" position={Position.Right} className="junc-handle" />
      <Handle type="target" id="top" position={Position.Top} className="junc-handle" />
      <Handle type="source" id="bottom" position={Position.Bottom} className="junc-handle" />
      <span className="junc-dot" />
    </div>
  );
}

/**
 * Vertical shunt-to-GND symbol (44x74) with exact vertical wire centerline at x = 22px
 * and integrated 3-bar IEC GND symbol at the bottom (y = 58..70).
 */
function VerticalGndSymbolSvg({
  kind,
  diodePointsUp,
}: {
  kind: string;
  diodePointsUp?: boolean;
}) {
  const stroke = "currentColor";
  const gndBars = (
    <g stroke="var(--wire)" strokeLinecap="round">
      <path d="M22 48v10" strokeWidth="1.6" />
      <path d="M11 58h22" strokeWidth="1.9" />
      <path d="M15 63h14" strokeWidth="1.7" />
      <path d="M19 68h6" strokeWidth="1.5" />
    </g>
  );

  switch (kind) {
    case "vsource":
      return (
        <svg width="44" height="74" viewBox="0 0 44 74" fill="none" aria-hidden="true">
          <path d="M22 0v14M22 40v8" stroke={stroke} strokeWidth="1.8" strokeLinecap="round" />
          <circle cx="22" cy="27" r="13" stroke={stroke} strokeWidth="1.8" />
          <path d="M19 22h6M22 19v6M19.5 33h5" stroke={stroke} strokeWidth="1.6" strokeLinecap="round" />
          {gndBars}
        </svg>
      );
    case "isource":
      return (
        <svg width="44" height="74" viewBox="0 0 44 74" fill="none" aria-hidden="true">
          <path d="M22 0v14M22 40v8" stroke={stroke} strokeWidth="1.8" strokeLinecap="round" />
          <circle cx="22" cy="27" r="13" stroke={stroke} strokeWidth="1.8" />
          <path d="M22 20v13m0 0-3.5-3.5M22 33l3.5-3.5" stroke={stroke} strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" />
          {gndBars}
        </svg>
      );
    case "capacitor":
      return (
        <svg width="44" height="74" viewBox="0 0 44 74" fill="none" aria-hidden="true">
          <path d="M22 0v22M22 30v18" stroke={stroke} strokeWidth="1.8" strokeLinecap="round" />
          <path d="M10 22h24M10 30h24" stroke={stroke} strokeWidth="2.4" strokeLinecap="round" />
          {gndBars}
        </svg>
      );
    case "resistor":
      return (
        <svg width="44" height="74" viewBox="0 0 44 74" fill="none" aria-hidden="true">
          <path
            d="M22 0v10l-6 3 12 4.5-12 4.5 12 4.5-12 4.5 12 4.5-6 3v9.5"
            stroke={stroke}
            strokeWidth="1.8"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
          {gndBars}
        </svg>
      );
    case "inductor":
      return (
        <svg width="44" height="74" viewBox="0 0 44 74" fill="none" aria-hidden="true">
          <path
            d="M22 0v10a4.5 4.5 0 0 1 0 9 4.5 4.5 0 0 1 0 9 4.5 4.5 0 0 1 0 9 4.5 4.5 0 0 1 0 9v2"
            stroke={stroke}
            strokeWidth="2"
            strokeLinecap="round"
          />
          {gndBars}
        </svg>
      );
    case "diode":
      return (
        <svg width="44" height="74" viewBox="0 0 44 74" fill="none" aria-hidden="true">
          <path d="M22 0v17M22 35v13" stroke={stroke} strokeWidth="1.8" strokeLinecap="round" />
          {diodePointsUp ? (
            <>
              <path d="M13 17h18" stroke={stroke} strokeWidth="2.1" strokeLinecap="round" />
              <polygon points="13,34 22,18 31,34" stroke={stroke} strokeWidth="1.8" fill="none" strokeLinejoin="round" />
            </>
          ) : (
            <>
              <polygon points="13,18 31,18 22,34" stroke={stroke} strokeWidth="1.8" fill="none" strokeLinejoin="round" />
              <path d="M13 35h18" stroke={stroke} strokeWidth="2.1" strokeLinecap="round" />
            </>
          )}
          {gndBars}
        </svg>
      );
    case "pwl_switch":
      return (
        <svg width="44" height="74" viewBox="0 0 44 74" fill="none" aria-hidden="true">
          <path d="M22 0v16M22 36v12" stroke={stroke} strokeWidth="1.8" strokeLinecap="round" />
          <path d="M22 36l9-18" stroke={stroke} strokeWidth="2" strokeLinecap="round" />
          <circle cx="22" cy="16" r="2.4" fill={stroke} />
          <circle cx="22" cy="36" r="2.4" fill={stroke} />
          <path d="M0 28h16" stroke="var(--ch1)" strokeWidth="1.7" strokeDasharray="3 2" />
          {gndBars}
        </svg>
      );
    default:
      return (
        <svg width="44" height="74" viewBox="0 0 44 74" fill="none" aria-hidden="true">
          <path d="M22 0v14M22 38v10" stroke={stroke} strokeWidth="1.8" />
          <rect x="12" y="14" width="20" height="24" rx="4" stroke={stroke} strokeWidth="1.8" />
          {gndBars}
        </svg>
      );
  }
}

/**
 * Horizontal schematic symbol (52x36) with exact horizontal wire centerline at y = 18px.
 */
function HorizontalSymbolSvg({ kind }: { kind: string }) {
  const stroke = "currentColor";
  switch (kind) {
    case "vsource":
      return (
        <svg width="52" height="36" viewBox="0 0 52 36" fill="none" aria-hidden="true">
          <path d="M0 18h14M38 18h14" stroke={stroke} strokeWidth="1.8" strokeLinecap="round" />
          <circle cx="26" cy="18" r="12" stroke={stroke} strokeWidth="1.8" />
          <path d="M19.5 18h5M22 15.5v5M28.5 18h4" stroke={stroke} strokeWidth="1.6" strokeLinecap="round" />
        </svg>
      );
    case "isource":
      return (
        <svg width="52" height="36" viewBox="0 0 52 36" fill="none" aria-hidden="true">
          <path d="M0 18h14M38 18h14" stroke={stroke} strokeWidth="1.8" strokeLinecap="round" />
          <circle cx="26" cy="18" r="12" stroke={stroke} strokeWidth="1.8" />
          <path d="M19 18h13m0 0-3.5-3.5M32 18l-3.5 3.5" stroke={stroke} strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" />
        </svg>
      );
    case "pwl_switch":
      return (
        <svg width="52" height="36" viewBox="0 0 52 36" fill="none" aria-hidden="true">
          <path d="M0 18h16l16-10M36 18h16" stroke={stroke} strokeWidth="2" strokeLinecap="round" />
          <circle cx="16" cy="18" r="2.5" fill={stroke} />
          <circle cx="36" cy="18" r="2.5" fill={stroke} />
          <path d="M26 36v-12" stroke="var(--ch1)" strokeWidth="1.7" strokeDasharray="3 2" />
        </svg>
      );
    case "diode":
      return (
        <svg width="52" height="36" viewBox="0 0 52 36" fill="none" aria-hidden="true">
          <path d="M0 18h17M34 18h18" stroke={stroke} strokeWidth="1.8" strokeLinecap="round" />
          <polygon points="17,8 34,18 17,28" stroke={stroke} strokeWidth="1.8" fill="none" strokeLinejoin="round" />
          <path d="M34.5 8v20" stroke={stroke} strokeWidth="2.1" strokeLinecap="round" />
        </svg>
      );
    case "inductor":
      return (
        <svg width="52" height="36" viewBox="0 0 52 36" fill="none" aria-hidden="true">
          <path
            d="M0 18h8a4.5 4.5 0 0 1 9 0 4.5 4.5 0 0 1 9 0 4.5 4.5 0 0 1 9 0 4.5 4.5 0 0 1 9 0h8"
            stroke={stroke}
            strokeWidth="2"
            strokeLinecap="round"
          />
        </svg>
      );
    case "capacitor":
      return (
        <svg width="52" height="36" viewBox="0 0 52 36" fill="none" aria-hidden="true">
          <path d="M0 18h22M30 18h22" stroke={stroke} strokeWidth="1.8" strokeLinecap="round" />
          <path d="M22 6v24M30 6v24" stroke={stroke} strokeWidth="2.4" strokeLinecap="round" />
        </svg>
      );
    case "resistor":
      return (
        <svg width="52" height="36" viewBox="0 0 52 36" fill="none" aria-hidden="true">
          <path
            d="M0 18h9l3-7 4.5 14 4.5-14 4.5 14 4.5-14 4.5 14 3.5-7h14"
            stroke={stroke}
            strokeWidth="1.8"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        </svg>
      );
    case "vcvs":
    case "vccs":
      return (
        <svg width="52" height="36" viewBox="0 0 52 36" fill="none" aria-hidden="true">
          <path d="M0 10h15M0 26h15M37 10h15M37 26h15" stroke={stroke} strokeWidth="1.5" />
          <polygon points="26,3 39,18 26,33 13,18" stroke={stroke} strokeWidth="1.8" fill="none" />
          <text x="26" y="22" textAnchor="middle" fill={stroke} fontSize="11" fontWeight="700">
            {kind === "vcvs" ? "E" : "G"}
          </text>
        </svg>
      );
    case "transformer":
      return (
        <svg width="52" height="36" viewBox="0 0 52 36" fill="none" aria-hidden="true">
          <path d="M0 10h14a3.5 3.5 0 0 1 0 7 3.5 3.5 0 0 1 0 7 3.5 3.5 0 0 1 0 7H0" stroke={stroke} strokeWidth="1.7" strokeLinecap="round" />
          <path d="M52 10H38a3.5 3.5 0 0 0 0 7 3.5 3.5 0 0 0 0 7 3.5 3.5 0 0 0 0 7h14" stroke={stroke} strokeWidth="1.7" strokeLinecap="round" />
          <path d="M24 6v24M28 6v24" stroke="var(--ch1)" strokeWidth="1.8" strokeLinecap="round" />
          <circle cx="11" cy="7" r="1.8" fill="var(--ch1)" />
          <circle cx="41" cy="7" r="1.8" fill="var(--ch1)" />
        </svg>
      );
    case "comparator":
      return (
        <svg width="52" height="36" viewBox="0 0 52 36" fill="none" aria-hidden="true">
          <path d="M0 10h12M0 26h12M40 18h12" stroke={stroke} strokeWidth="1.7" />
          <polygon points="12,4 40,18 12,32" stroke="var(--ch2)" strokeWidth="1.8" fill="none" strokeLinejoin="round" />
          <path d="M16 11h4M18 9v4M16 25h4" stroke={stroke} strokeWidth="1.5" strokeLinecap="round" />
        </svg>
      );
    case "compensator":
      return (
        <svg width="52" height="36" viewBox="0 0 52 36" fill="none" aria-hidden="true">
          <path d="M0 10h9M0 26h9M43 18h9" stroke={stroke} strokeWidth="1.7" />
          <rect
            x="9"
            y="4"
            width="34"
            height="28"
            rx="5"
            stroke="var(--ch2)"
            strokeWidth="1.9"
            fill="color-mix(in srgb, var(--ch2) 10%, transparent)"
          />
          <path d="M13 11h4M15 9v4M13 25h4" stroke={stroke} strokeWidth="1.4" strokeLinecap="round" />
          <path d="M21 12l5 5h6l6 7" stroke="var(--ch1)" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round" />
        </svg>
      );
    case "sawtooth":
      return (
        <svg width="52" height="36" viewBox="0 0 52 36" fill="none" aria-hidden="true">
          <path d="M6 26l11-16v16l11-16v16l11-16v16M40 18h12" stroke="var(--ch2)" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
        </svg>
      );
    case "integrator":
      return (
        <svg width="52" height="36" viewBox="0 0 52 36" fill="none" aria-hidden="true">
          <path d="M0 18h14M38 18h14" stroke={stroke} strokeWidth="1.7" />
          <rect x="14" y="6" width="24" height="24" rx="4" stroke="var(--ch2)" strokeWidth="1.7" />
          <path d="M29 11c-2 0-2.6 1-2.6 3v8c0 2-.6 3-2.6 3" stroke={stroke} strokeWidth="2" strokeLinecap="round" />
        </svg>
      );
    case "limiter":
      return (
        <svg width="52" height="36" viewBox="0 0 52 36" fill="none" aria-hidden="true">
          <path d="M0 18h14M38 18h14" stroke={stroke} strokeWidth="1.7" />
          <rect x="14" y="6" width="24" height="24" rx="4" stroke="var(--ch2)" strokeWidth="1.7" />
          <path d="M17 24h4l10-12h4" stroke={stroke} strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" />
        </svg>
      );
    case "summer":
      return (
        <svg width="52" height="36" viewBox="0 0 52 36" fill="none" aria-hidden="true">
          <path d="M0 10h15M0 26h15M38 18h14" stroke={stroke} strokeWidth="1.6" />
          <circle cx="26" cy="18" r="12" stroke="var(--ch2)" strokeWidth="1.7" />
          <path d="M30 12.5h-8.5l5 5.5-5 5.5H30" stroke={stroke} strokeWidth="1.6" strokeLinecap="round" strokeLinejoin="round" />
        </svg>
      );
    case "gain":
      return (
        <svg width="52" height="36" viewBox="0 0 52 36" fill="none" aria-hidden="true">
          <path d="M0 18h13M39 18h13" stroke={stroke} strokeWidth="1.7" />
          <polygon points="13,6 39,18 13,30" stroke="var(--ch2)" strokeWidth="1.8" fill="none" strokeLinejoin="round" />
        </svg>
      );
    // ── Digital Logic Gates (IEEE / IEC symbols) ──
    case "and":
      return (
        <svg width="52" height="36" viewBox="0 0 52 36" fill="none" aria-hidden="true">
          <path d="M0 10h13M0 26h13M39 18h13" stroke={stroke} strokeWidth="1.6" />
          <path d="M13 6h14a12 12 0 0 1 0 24H13V6Z" stroke="var(--ch4)" strokeWidth="1.8" fill="none" />
        </svg>
      );
    case "nand":
      return (
        <svg width="52" height="36" viewBox="0 0 52 36" fill="none" aria-hidden="true">
          <path d="M0 10h12M0 26h12M42 18h10" stroke={stroke} strokeWidth="1.6" />
          <path d="M12 6h13a12 12 0 0 1 0 24H12V6Z" stroke="var(--ch4)" strokeWidth="1.8" fill="none" />
          <circle cx="39.5" cy="18" r="2.5" stroke="var(--ch4)" strokeWidth="1.7" />
        </svg>
      );
    case "or":
      return (
        <svg width="52" height="36" viewBox="0 0 52 36" fill="none" aria-hidden="true">
          <path d="M0 10h15M0 26h15M40 18h12" stroke={stroke} strokeWidth="1.6" />
          <path d="M12 6c5 6 5 18 0 24h11c8 0 14-5 17-12-3-7-9-12-17-12H12Z" stroke="var(--ch4)" strokeWidth="1.8" fill="none" strokeLinejoin="round" />
        </svg>
      );
    case "nor":
      return (
        <svg width="52" height="36" viewBox="0 0 52 36" fill="none" aria-hidden="true">
          <path d="M0 10h14M0 26h14M43 18h9" stroke={stroke} strokeWidth="1.6" />
          <path d="M11 6c5 6 5 18 0 24h10c7 0 13-5 16-12-3-7-9-12-16-12H11Z" stroke="var(--ch4)" strokeWidth="1.8" fill="none" strokeLinejoin="round" />
          <circle cx="40" cy="18" r="2.5" stroke="var(--ch4)" strokeWidth="1.7" />
        </svg>
      );
    case "xor":
      return (
        <svg width="52" height="36" viewBox="0 0 52 36" fill="none" aria-hidden="true">
          <path d="M0 10h14M0 26h14M41 18h11" stroke={stroke} strokeWidth="1.6" />
          <path d="M9 6c5 6 5 18 0 24" stroke="var(--ch4)" strokeWidth="1.8" strokeLinecap="round" />
          <path d="M14 6c5 6 5 18 0 24h10c8 0 14-5 17-12-3-7-9-12-17-12H14Z" stroke="var(--ch4)" strokeWidth="1.8" fill="none" strokeLinejoin="round" />
        </svg>
      );
    case "not":
      return (
        <svg width="52" height="36" viewBox="0 0 52 36" fill="none" aria-hidden="true">
          <path d="M0 18h14M41 18h11" stroke={stroke} strokeWidth="1.6" />
          <polygon points="14,7 35,18 14,29" stroke="var(--ch4)" strokeWidth="1.8" fill="none" strokeLinejoin="round" />
          <circle cx="38" cy="18" r="2.6" stroke="var(--ch4)" strokeWidth="1.7" />
        </svg>
      );
    case "sr_latch":
      return (
        <svg width="52" height="36" viewBox="0 0 52 36" fill="none" aria-hidden="true">
          <path d="M0 10h12M0 26h12M40 10h12M40 26h12" stroke={stroke} strokeWidth="1.6" />
          <rect x="12" y="4" width="28" height="28" rx="4" stroke="var(--ch4)" strokeWidth="1.8" />
          <text x="16" y="13" fill={stroke} fontSize="8" fontWeight="700">S</text>
          <text x="16" y="29" fill={stroke} fontSize="8" fontWeight="700">R</text>
          <text x="32" y="13" fill={stroke} fontSize="8" fontWeight="700">Q</text>
          <text x="31" y="29" fill={stroke} fontSize="8" fontWeight="700">Q̄</text>
        </svg>
      );
    case "deadtime":
      return (
        <svg width="52" height="36" viewBox="0 0 52 36" fill="none" aria-hidden="true">
          <path d="M0 18h12M40 10h12M40 26h12" stroke={stroke} strokeWidth="1.6" />
          <rect x="12" y="4" width="28" height="28" rx="4" stroke="var(--ch4)" strokeWidth="1.8" />
          <path d="M16 14h4v-5h6v5h3M16 22h8v5h5" stroke="var(--ch1)" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" />
        </svg>
      );
    default:
      return (
        <svg width="52" height="36" viewBox="0 0 52 36" fill="none" aria-hidden="true">
          <path d="M0 18h11M41 18h11" stroke={stroke} strokeWidth="1.6" />
          <rect x="11" y="7" width="30" height="22" rx="4" stroke={stroke} strokeWidth="1.8" />
        </svg>
      );
  }
}

function handleYFor(idx: number, count: number): number {
  const CENTER_Y = 42; // 4px pad + 18px top label + 2px gap + 18px SVG centerline
  if (count <= 1) return CENTER_Y;
  if (count === 2) return idx === 0 ? CENTER_Y - 8 : CENTER_Y + 8;
  const span = Math.min(34, (count - 1) * 11);
  return CENTER_Y - span / 2 + (idx * span) / (count - 1);
}

export function CircuitNode({ data, selected }: NodeProps) {
  const d = data as CircuitNodeData;
  const ports = getDevicePorts(d.element, d.groundName);

  const acBadges = d.showAcMarkers && (d.acInjectLabel || d.bodeProbeLabel) && (
    <div className="ac-marker-stack">
      {d.acInjectLabel && (
        <span className="ac-inject-tag" title="AC 小信号激励注入位置">
          {d.acInjectLabel}
        </span>
      )}
      {d.bodeProbeLabel && (
        <span className="bode-probe-tag" title="Bode 扫频观测探针位置">
          {d.bodeProbeLabel}
        </span>
      )}
    </div>
  );

  const hasParasiticText =
    (d.element.kind === "capacitor" || d.element.kind === "inductor") &&
    (d.secondaryInfo.includes("ESR") ||
      d.secondaryInfo.includes("ESL") ||
      d.secondaryInfo.includes("DCR"));

  // ── 1. Vertical Shunt-to-GND Component (exact centerline x=22px, single Top electrical pin, built-in 3-bar GND) ──
  if (d.isVerticalGnd && d.cleanSchematic) {
    const topPort = ports.find((p) => p.side === "top");
    const leftPort = ports.find((p) => p.side === "left");
    const diodePointsUp = d.element.kind === "diode" && d.element.anode === d.groundName;

    const cls = [
      "snode-vert",
      d.isControl ? "snode-ctrl" : "snode-pwr",
      selected ? "is-selected" : "",
      d.toolMode === "probe" ? "is-probeable" : "",
    ]
      .filter(Boolean)
      .join(" ");

    return (
      <div className={cls} title={`${d.element.id} (${d.element.kind}) · ${d.secondaryInfo}`}>
        {topPort && (
          <Handle
            type="target"
            id={`pin:${topPort.id}`}
            position={Position.Top}
            className="shandle"
            style={{ left: 22, top: 0 }}
            title={`端口 ${topPort.id} (${topPort.label})`}
          />
        )}
        {leftPort && (
          <Handle
            type="target"
            id={`pin:${leftPort.id}`}
            position={Position.Left}
            className="shandle gate-handle"
            style={{ top: 28 }}
            title={`控制端口 ${leftPort.id}`}
          />
        )}
        {acBadges}

        {d.showProbeBadges && d.probeText && !acBadges && (
          <div className={`probe-pill vert ${d.probeChannel ? `ch-${d.probeChannel}` : ""}`}>
            {d.probeText}
          </div>
        )}

        <VerticalGndSymbolSvg kind={d.element.kind} diodePointsUp={diodePointsUp} />

        <div className="snode-vert-meta">
          <div className="snode-vert-id">
            <span>{d.element.id}</span>
            {d.hasOverride && <span className="override-dot" title="参数已调谐" />}
            {d.isProbed && <span className="probed-dot" title="已接入探针" />}
          </div>
          <div className="snode-vert-val numeric">{d.primaryValue}</div>
          {hasParasiticText && <div className="snode-parasitic numeric">{d.secondaryInfo}</div>}
        </div>
      </div>
    );
  }

  // ── 2. Horizontal Series / Control / Multi-Port / Logic Gate Component (exact wire centerline y=42px) ──
  const leftPorts = ports.filter((p) => p.side === "left");
  const rightPorts = ports.filter((p) => p.side === "right");
  const bottomPorts = ports.filter((p) => p.side === "bottom");

  const handleClass = d.cleanSchematic ? "shandle" : "chandle";

  const renderHorizHandles = () => (
    <>
      {leftPorts.map((p, idx) => (
        <Handle
          key={p.id}
          type="target"
          id={`pin:${p.id}`}
          position={Position.Left}
          className={handleClass}
          style={d.cleanSchematic ? { top: handleYFor(idx, leftPorts.length) } : undefined}
          title={`端口 ${p.id}${p.label ? ` (${p.label})` : ""}`}
        />
      ))}
      {rightPorts.map((p, idx) => (
        <Handle
          key={p.id}
          type="source"
          id={`pin:${p.id}`}
          position={Position.Right}
          className={handleClass}
          style={d.cleanSchematic ? { top: handleYFor(idx, rightPorts.length) } : undefined}
          title={`端口 ${p.id}${p.label ? ` (${p.label})` : ""}`}
        />
      ))}
      {bottomPorts.map((p) => (
        <Handle
          key={p.id}
          type="target"
          id={`pin:${p.id}`}
          position={Position.Bottom}
          className={`${handleClass} gate-handle`}
          title={`控制端口 ${p.id}`}
        />
      ))}
    </>
  );

  if (d.cleanSchematic) {
    const cls = [
      "snode-horiz",
      d.isLogic ? "snode-logic" : d.isControl ? "snode-ctrl" : "snode-pwr",
      selected ? "is-selected" : "",
      d.toolMode === "probe" ? "is-probeable" : "",
    ]
      .filter(Boolean)
      .join(" ");

    return (
      <div className={cls} title={`${d.element.id} (${d.element.kind}) · ${d.secondaryInfo}`}>
        {renderHorizHandles()}
        {acBadges}

        {d.showProbeBadges && d.probeText && !acBadges && (
          <div className={`probe-pill ${d.probeChannel ? `ch-${d.probeChannel}` : ""}`}>
            {d.probeText}
          </div>
        )}

        <div className="snode-label-top">
          <span className="snode-id">{d.element.id}</span>
          {d.hasOverride && <span className="override-dot" title="参数已调谐" />}
          {d.isProbed && <span className="probed-dot" title="已接入探针" />}
        </div>

        <div className="snode-svg-wrap">
          {leftPorts.some((p) => p.label) && (
            <div className="pin-col pin-col-left">
              {leftPorts.map((p) => (
                <span key={p.id} className={`pin-micro ${p.polarity === "-" ? "neg" : ""}`}>
                  {p.label}
                </span>
              ))}
            </div>
          )}
          <HorizontalSymbolSvg kind={d.element.kind} />
          {rightPorts.some((p) => p.label) && (
            <div className="pin-col pin-col-right">
              {rightPorts.map((p) => (
                <span key={p.id} className="pin-micro">
                  {p.label}
                </span>
              ))}
            </div>
          )}
        </div>

        <div className="snode-label-bot numeric">
          <span>{d.primaryValue}</span>
        </div>
        {hasParasiticText && <div className="snode-parasitic numeric">{d.secondaryInfo}</div>}
      </div>
    );
  }

  // Optional Card mode
  const cls = [
    "cnode",
    d.isControl ? "cnode-ctrl" : "cnode-pwr",
    selected ? "is-selected" : "",
    d.toolMode === "probe" ? "is-probeable" : "",
  ]
    .filter(Boolean)
    .join(" ");

  return (
    <div className={cls}>
      {renderHorizHandles()}
      {acBadges}
      <div className="cnode-head">
        <span className="cnode-symbol">
          <HorizontalSymbolSvg kind={d.element.kind} />
        </span>
        <div className="cnode-meta">
          <div className="cnode-id-row">
            <span className="cnode-id">{d.element.id}</span>
            {d.hasOverride && <span className="override-dot" />}
            {d.isProbed && <span className="probed-dot" />}
          </div>
          <span className="cnode-kind">{d.element.kind}</span>
        </div>
      </div>
      <div className="cnode-val numeric">{d.primaryValue}</div>
      <div className="cnode-foot">
        <span className="cnode-nets">{d.secondaryInfo}</span>
      </div>
    </div>
  );
}
