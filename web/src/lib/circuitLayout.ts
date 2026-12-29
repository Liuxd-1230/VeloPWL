import type { Edge, Node } from "@xyflow/react";
import { MarkerType } from "@xyflow/react";
import type { CircuitElement, CircuitIR, ProbeChannel, SimMetrics } from "../types";
import { effectiveParams, formatSI, resolveNumExpr } from "./format";

export interface CircuitNodeData extends Record<string, unknown> {
  element: CircuitElement;
  primaryValue: string;
  secondaryInfo: string;
  isControl: boolean;
  isGrounded: boolean;
  hasOverride: boolean;
  probeText?: string;
  probeChannel?: ProbeChannel;
  probeActive?: boolean;
  toolMode: "select" | "probe";
}

const CONTROL_KINDS = new Set([
  "comparator",
  "sawtooth",
  "gain",
  "limiter",
  "integrator",
  "summer",
]);

export function isControlElement(el: CircuitElement): boolean {
  if (CONTROL_KINDS.has(el.kind)) return true;
  if (el.kind === "vsource" && el.id.toUpperCase().includes("REF")) return true;
  return false;
}

export function getElementPins(el: CircuitElement, ground: string): {
  elecNodes: string[];
  signalInputs: string[];
  signalOutput: string | null;
  isGrounded: boolean;
} {
  const elecNodes: string[] = [];
  const signalInputs: string[] = [];
  let signalOutput: string | null = null;

  const pushNode = (n?: string) => {
    if (typeof n === "string" && n.length > 0) elecNodes.push(n);
  };

  switch (el.kind) {
    case "resistor":
    case "capacitor":
    case "inductor":
    case "vsource":
    case "isource":
      pushNode(el.p);
      pushNode(el.n);
      break;
    case "diode":
      pushNode(el.anode);
      pushNode(el.cathode);
      break;
    case "pwl_switch":
      pushNode(el.p);
      pushNode(el.n);
      if (el.control?.type === "signal" && el.control.signal) {
        signalInputs.push(el.control.signal);
      }
      break;
    case "vcvs":
    case "vccs":
      pushNode(el.p);
      pushNode(el.n);
      pushNode(el.cp);
      pushNode(el.cn);
      break;
    case "comparator":
      if (el.inp) signalInputs.push(el.inp);
      if (el.inn) signalInputs.push(el.inn);
      if (el.out) signalOutput = el.out;
      break;
    case "sawtooth":
      if (el.out) signalOutput = el.out;
      break;
    case "gain":
    case "limiter":
    case "integrator":
      if (el.in) signalInputs.push(el.in);
      if (el.out) signalOutput = el.out;
      break;
    case "summer":
      if (Array.isArray(el.ins)) {
        for (const s of el.ins) signalInputs.push(s);
      }
      if (el.out) signalOutput = el.out;
      break;
  }

  const isGrounded = elecNodes.includes(ground);
  return { elecNodes, signalInputs, signalOutput, isGrounded };
}

export function getElementReferencedParams(el: CircuitElement): string[] {
  const out = new Set<string>();
  const scan = (v: unknown) => {
    if (typeof v === "string" && v.startsWith("$")) {
      out.add(v.slice(1));
    } else if (v && typeof v === "object") {
      for (const val of Object.values(v as Record<string, unknown>)) scan(val);
    }
  };
  scan(el);
  return Array.from(out);
}

export function describeElement(
  el: CircuitElement,
  params: Record<string, number>,
  overrides: Record<string, number>
): { primary: string; secondary: string } {
  const r = (expr: any) => resolveNumExpr(expr, params, overrides).value;
  switch (el.kind) {
    case "resistor":
      return { primary: formatSI(r(el.r), "Ω"), secondary: `${el.p} → ${el.n}` };
    case "capacitor":
      return { primary: formatSI(r(el.c), "F"), secondary: `${el.p} → ${el.n}` };
    case "inductor":
      return { primary: formatSI(r(el.l), "H"), secondary: `${el.p} → ${el.n}` };
    case "vsource": {
      const wf = el.waveform ?? {};
      if (wf.type === "dc") {
        return { primary: `${formatSI(r(wf.value), "V")} DC`, secondary: `${el.p} / ${el.n}` };
      }
      return { primary: String(wf.type ?? "src").toUpperCase(), secondary: `${el.p} / ${el.n}` };
    }
    case "isource": {
      const wf = el.waveform ?? {};
      if (wf.type === "dc") {
        return { primary: `${formatSI(r(wf.value), "A")} DC`, secondary: `${el.p} → ${el.n}` };
      }
      return { primary: "ISRC", secondary: `${el.p} → ${el.n}` };
    }
    case "diode": {
      const vf = r(el.vf);
      const ron = r(el.ron);
      return {
        primary: `Vf ${formatSI(vf, "V")}`,
        secondary: `Ron ${formatSI(ron, "Ω")}`,
      };
    }
    case "pwl_switch": {
      const ron = r(el.on?.r);
      if (el.control?.type === "clock") {
        const f = r(el.control.freq);
        const d = r(el.control.duty);
        const dPct = d !== null ? `${(d * 100).toFixed(1)}%` : "—";
        return {
          primary: `${formatSI(f, "Hz")} · D ${dPct}`,
          secondary: `Ron ${formatSI(ron, "Ω")}`,
        };
      }
      return {
        primary: `sig:${el.control?.signal ?? "?"}`,
        secondary: `Ron ${formatSI(ron, "Ω")}`,
      };
    }
    case "summer": {
      const ins: string[] = el.ins ?? [];
      const w: number[] = el.weights ?? [];
      const expr = ins
        .map((n, i) => `${(w[i] ?? 1) < 0 ? "−" : i > 0 ? "+" : ""}${n}`)
        .join(" ");
      return { primary: expr || "Σ", secondary: `→ ${el.out}` };
    }
    case "gain":
      return { primary: `K = ${formatSI(r(el.k), "")}`, secondary: `${el.in} → ${el.out}` };
    case "integrator":
      return { primary: `Ki = ${formatSI(r(el.k), "")}`, secondary: `${el.in} → ${el.out}` };
    case "limiter":
      return {
        primary: `[${formatSI(r(el.lo), "")}, ${formatSI(r(el.hi), "")}]`,
        secondary: `${el.in} → ${el.out}`,
      };
    case "sawtooth":
      return {
        primary: `${formatSI(r(el.freq), "Hz")} · ${formatSI(r(el.amp), "V")}`,
        secondary: `→ ${el.out}`,
      };
    case "comparator":
      return {
        primary: `${el.inp} > ${el.inn}`,
        secondary: `→ ${el.out}`,
      };
    default:
      return { primary: el.kind, secondary: "" };
  }
}

function getProbeMeta(
  el: CircuitElement,
  metrics: SimMetrics | null | undefined,
  activeChannels: Set<ProbeChannel>
): { probeText?: string; probeChannel?: ProbeChannel; probeActive?: boolean } {
  if (el.kind === "inductor") {
    return {
      probeChannel: "il",
      probeActive: activeChannels.has("il"),
      probeText: metrics
        ? `IL ${metrics.il_valley.toFixed(2)}~${metrics.il_peak.toFixed(2)} A`
        : undefined,
    };
  }
  if (
    (el.kind === "capacitor" || el.kind === "resistor") &&
    (el.p === "vout" || el.n === "vout")
  ) {
    return {
      probeChannel: "vout",
      probeActive: activeChannels.has("vout"),
      probeText:
        metrics && el.kind === "capacitor"
          ? `Vout ${metrics.vout_avg.toFixed(3)} V`
          : undefined,
    };
  }
  if (el.kind === "vsource" && !el.id.toUpperCase().includes("REF")) {
    return {
      probeChannel: "iin",
      probeActive: activeChannels.has("iin"),
    };
  }
  return {};
}

export function buildCircuitGraph(
  circuit: CircuitIR | null,
  overrides: Record<string, number>,
  selectedId: string | null,
  toolMode: "select" | "probe",
  activeChannels: Set<ProbeChannel>,
  metrics: SimMetrics | null | undefined,
  customPositions?: Record<string, { x: number; y: number }>
): { nodes: Node<CircuitNodeData>[]; edges: Edge[] } {
  if (!circuit) return { nodes: [], edges: [] };

  const params = effectiveParams(circuit, overrides);
  const gnd = circuit.ground || "gnd";
  const powerEls: CircuitElement[] = [];
  const ctrlEls: CircuitElement[] = [];

  for (const el of circuit.elements) {
    if (isControlElement(el)) ctrlEls.push(el);
    else powerEls.push(el);
  }

  // Assign semantic positions for power stage
  const positions = new Map<string, { x: number; y: number }>();

  const colBuckets: Record<number, CircuitElement[]> = {
    0: [], // sources
    1: [], // switches
    2: [], // diodes / shunt mid
    3: [], // inductors / series
    4: [], // output caps / loads
  };

  for (const el of powerEls) {
    const pins = getElementPins(el, gnd);
    const nonGnd = pins.elecNodes.filter((n) => n !== gnd);
    if (el.kind === "vsource" || el.kind === "isource") {
      colBuckets[0].push(el);
    } else if (el.kind === "pwl_switch") {
      colBuckets[1].push(el);
    } else if (el.kind === "diode") {
      colBuckets[2].push(el);
    } else if (el.kind === "inductor") {
      colBuckets[3].push(el);
    } else if (nonGnd.includes("vout") || el.kind === "capacitor" || el.kind === "resistor") {
      colBuckets[4].push(el);
    } else {
      colBuckets[3].push(el);
    }
  }

  // Lay out classic Buck-like power flow horizontally, with shunt devices below
  const colX = [40, 260, 260, 480, 700];
  for (const [colStr, list] of Object.entries(colBuckets)) {
    const col = Number(colStr);
    list.forEach((el, idx) => {
      if (col === 2) {
        // Freewheeling diode directly beneath the switch / sw node
        positions.set(el.id, { x: colX[2] + 95, y: 175 + idx * 115 });
      } else if (col === 4) {
        // Parallel output elements spaced side-by-side or vertically
        positions.set(el.id, { x: colX[4] + idx * 195, y: 60 + (idx % 2) * 90 });
      } else {
        positions.set(el.id, { x: colX[col], y: 50 + idx * 125 });
      }
    });
  }

  // Topological sort for control stage based on signal dependencies
  const producerOf = new Map<string, string>();
  for (const el of circuit.elements) {
    const pins = getElementPins(el, gnd);
    if (pins.signalOutput) producerOf.set(pins.signalOutput, el.id);
    if (el.kind === "vsource" && el.p && el.p !== gnd) {
      producerOf.set(el.p, el.id);
    }
  }

  const ctrlIds = new Set(ctrlEls.map((e) => e.id));
  const depth = new Map<string, number>();
  const computeDepth = (id: string, stack = new Set<string>()): number => {
    if (depth.has(id)) return depth.get(id)!;
    if (stack.has(id)) return 0;
    stack.add(id);
    const el = ctrlEls.find((e) => e.id === id);
    if (!el) return 0;
    const pins = getElementPins(el, gnd);
    let maxD = 0;
    for (const s of pins.signalInputs) {
      const prod = producerOf.get(s);
      if (prod && ctrlIds.has(prod) && prod !== id) {
        maxD = Math.max(maxD, computeDepth(prod, stack) + 1);
      }
    }
    stack.delete(id);
    depth.set(id, maxD);
    return maxD;
  };

  for (const el of ctrlEls) computeDepth(el.id);

  const depthRows = new Map<number, CircuitElement[]>();
  for (const el of ctrlEls) {
    const d = depth.get(el.id) ?? 0;
    if (!depthRows.has(d)) depthRows.set(d, []);
    depthRows.get(d)!.push(el);
  }

  const baseCtrlY = 320;
  for (const [d, list] of depthRows.entries()) {
    list.forEach((el, idx) => {
      positions.set(el.id, { x: 40 + d * 210, y: baseCtrlY + idx * 115 });
    });
  }

  const nodes: Node<CircuitNodeData>[] = circuit.elements.map((el) => {
    const pins = getElementPins(el, gnd);
    const desc = describeElement(el, params, overrides);
    const refParams = getElementReferencedParams(el);
    const hasOverride = refParams.some((p) => p in overrides);
    const probeMeta = getProbeMeta(el, metrics, activeChannels);
    const pos = customPositions?.[el.id] ?? positions.get(el.id) ?? { x: 60, y: 60 };

    return {
      id: el.id,
      type: "circuit",
      position: pos,
      selected: selectedId === el.id,
      data: {
        element: el,
        primaryValue: desc.primary,
        secondaryInfo: desc.secondary,
        isControl: isControlElement(el),
        isGrounded: pins.isGrounded,
        hasOverride,
        toolMode,
        ...probeMeta,
      },
    };
  });

  // Build real electrical net edges + control signal edges
  const edges: Edge[] = [];
  const edgeKeys = new Set<string>();
  const addEdge = (edge: Edge) => {
    const k = `${edge.source}->${edge.target}:${edge.label ?? ""}`;
    if (edgeKeys.has(k)) return;
    edgeKeys.add(k);
    edges.push(edge);
  };

  // 1) Electrical nets (exclude ground to avoid visual clutter; grounded pins show GND badge)
  const netMembers = new Map<string, CircuitElement[]>();
  for (const el of circuit.elements) {
    const pins = getElementPins(el, gnd);
    for (const n of pins.elecNodes) {
      if (n === gnd) continue;
      if (!netMembers.has(n)) netMembers.set(n, []);
      if (!netMembers.get(n)!.some((x) => x.id === el.id)) {
        netMembers.get(n)!.push(el);
      }
    }
  }

  const roleRank = (el: CircuitElement) => {
    switch (el.kind) {
      case "vsource":
      case "isource":
        return 0;
      case "pwl_switch":
        return 1;
      case "diode":
        return 2;
      case "inductor":
        return 3;
      case "capacitor":
        return 4;
      case "resistor":
        return 5;
      default:
        return 6;
    }
  };

  for (const [netName, members] of netMembers.entries()) {
    if (members.length < 2) continue;
    const sorted = [...members].sort((a, b) => roleRank(a) - roleRank(b));
    // Connect along the flow chain (and branch diode off switch/inductor cleanly)
    for (let i = 0; i < sorted.length - 1; i++) {
      const src = sorted[i];
      const dst = sorted[i + 1];
      addEdge({
        id: `net-${netName}-${src.id}-${dst.id}`,
        source: src.id,
        target: dst.id,
        type: "smoothstep",
        label: i === 0 ? netName : undefined,
        labelStyle: { fontSize: 10, fontWeight: 600, fill: "var(--muted)" },
        labelBgStyle: { fill: "var(--bg)", fillOpacity: 0.9 },
        labelBgPadding: [4, 2],
        labelBgBorderRadius: 4,
        style: { stroke: "var(--wire)", strokeWidth: 1.8 },
      });
    }
  }

  // 2) Control signal edges (including feedback from electrical nodes like vout/vref)
  const nodeSampleSource = new Map<string, string>();
  for (const [netName, members] of netMembers.entries()) {
    // Pick best representative element for sampling an electrical node
    const rep =
      members.find((m) => m.kind === "vsource") ??
      members.find((m) => m.kind === "capacitor") ??
      members[0];
    if (rep) nodeSampleSource.set(netName, rep.id);
  }

  for (const el of circuit.elements) {
    const pins = getElementPins(el, gnd);
    for (const sig of pins.signalInputs) {
      const srcId = producerOf.get(sig) ?? nodeSampleSource.get(sig);
      if (!srcId || srcId === el.id) continue;
      const isGateDrive = el.kind === "pwl_switch";
      addEdge({
        id: `sig-${sig}-${srcId}-${el.id}`,
        source: srcId,
        target: el.id,
        type: "smoothstep",
        animated: isGateDrive,
        label: sig,
        markerEnd: {
          type: MarkerType.ArrowClosed,
          width: 14,
          height: 14,
          color: isGateDrive ? "var(--ch1)" : "var(--ch2)",
        },
        labelStyle: {
          fontSize: 10,
          fontWeight: 600,
          fill: isGateDrive ? "var(--ch1)" : "var(--ch2)",
        },
        labelBgStyle: { fill: "var(--bg)", fillOpacity: 0.9 },
        labelBgPadding: [4, 2],
        labelBgBorderRadius: 4,
        style: {
          stroke: isGateDrive ? "var(--ch1)" : "var(--ch2)",
          strokeWidth: 1.5,
          strokeDasharray: "5 3",
        },
      });
    }
  }

  return { nodes, edges };
}
