import type { Edge, Node } from "@xyflow/react";
import { MarkerType, type Position } from "@xyflow/react";
import type { CircuitElement, CircuitIR, ProbeChannel, SimMetrics, SubcircuitGroup } from "../types";
import { computeOrthogonalWaypoints, TrackAllocator, type RouteBox } from "./autoRouter";
import { isShuntToGround, LOGIC_KINDS } from "./circuitEdit";
import { effectiveParams, formatSI, resolveNumExpr } from "./format";
import { computeSubcircuitBoundaryPorts } from "./subcircuits";

export interface CircuitNodeData extends Record<string, unknown> {
  element: CircuitElement;
  groundName: string;
  primaryValue: string;
  secondaryInfo: string;
  isControl: boolean;
  isLogic: boolean;
  isGrounded: boolean;
  isVerticalGnd: boolean;
  rot?: number;
  flipX?: boolean;
  flipY?: boolean;
  hasOverride: boolean;
  cleanSchematic: boolean;
  showProbeBadges: boolean;
  showAcMarkers: boolean;
  acInjectLabel?: string;
  bodeProbeLabel?: string;
  probeText?: string;
  probeChannel?: ProbeChannel;
  isProbed: boolean;
  toolMode: "select" | "probe";
}

export interface JunctionNodeData extends Record<string, unknown> {
  netName: string;
  isBode: boolean;
  isProbed: boolean;
}

export interface SubcircuitNodeData extends Record<string, unknown> {
  groupId: string;
  name: string;
  memberCount: number;
  ports: Array<{ net: string; role: "elec" | "signal"; direction: "in" | "out" | "bi" }>;
}

export type AnySchematicNode = Node<CircuitNodeData | JunctionNodeData | SubcircuitNodeData>;

export interface AcVisualSpec {
  mode: string; // gvd | gvr | loop_gain
  sourceId: string;
  outputNode: string;
}

export interface CircuitEdgeData extends Record<string, unknown> {
  edgeKind: "net" | "signal";
  netName: string;
  wireOffset?: number;
  corridorY?: number;
  sourceStub?: number;
  obstacles?: RouteBox[];
  verticalCrossings?: Array<{ x: number; y1: number; y2: number; net: string }>;
  onWireOffsetChange?: (edgeId: string, nextOffset: number) => void;
  onWireOffsetCommit?: (edgeId: string, nextOffset: number) => void;
}

const CONTROL_KINDS = new Set([
  "comparator",
  "compensator",
  "sawtooth",
  "gain",
  "limiter",
  "integrator",
  "summer",
  "and",
  "or",
  "nand",
  "nor",
  "xor",
  "not",
  "sr_latch",
  "deadtime",
]);

export function isControlElement(el: CircuitElement): boolean {
  if (CONTROL_KINDS.has(el.kind)) return true;
  if (el.kind === "bode_probe" || el.kind === "ac_source") return true;
  const uid = el.id.toUpperCase();
  if (
    el.kind === "vsource" &&
    (uid.endsWith("_TH") || uid.includes("REF") || uid.includes("CLK") || uid.includes("PWM"))
  ) {
    return true;
  }
  if (
    el.kind === "resistor" &&
    (uid.endsWith("_TH") || uid.includes("REF") || uid.includes("CLK") || uid.includes("PWM"))
  ) {
    return true;
  }
  return false;
}

/** 8px minor / 16px major schematic grid. */
export const SCH_GRID = 8;
export const RAIL_Y = 96;
export const VERT_W = 48;
export const VERT_H = 80;
export const VERT_CENTER_X = 24;
export const HORIZ_W = 96;
export const HORIZ_H = 80;
export const HORIZ_CENTER_OFFSET = 40;
export const VERT_DROP_Y = RAIL_Y;
export const CTRL_Y = 336;
export const COL_STEP = 192;
export const CTRL_COL_STEP = 192;
export const CTRL_ROW_STEP = 128;
export const JUNC_SIZE = 16;

export function snapToGrid(v: number, grid = SCH_GRID): number {
  return Math.round(v / grid) * grid;
}

export function estimateTextWidth(text: string, pxPerChar = 7): number {
  return Math.max(24, Math.ceil((text?.length ?? 0) * pxPerChar));
}

export function elementBoundingBox(
  id: string,
  pos: { x: number; y: number },
  data: Pick<CircuitNodeData, "isVerticalGnd" | "primaryValue" | "secondaryInfo" | "element">
): { id: string; x: number; y: number; w: number; h: number } {
  if (data.isVerticalGnd) {
    const labelW = Math.max(
      estimateTextWidth(data.element.id),
      estimateTextWidth(data.primaryValue, 6),
      data.secondaryInfo.includes("ESR") || data.secondaryInfo.includes("DCR") || data.secondaryInfo.includes("ESL")
        ? estimateTextWidth(data.secondaryInfo, 6)
        : 0
    );
    const parasiticH =
      data.secondaryInfo.includes("ESR") || data.secondaryInfo.includes("DCR") || data.secondaryInfo.includes("ESL")
        ? 16
        : 0;
    return {
      id,
      x: pos.x,
      y: pos.y,
      w: VERT_W + 8 + labelW,
      h: VERT_H + parasiticH,
    };
  }
  const textW = Math.max(
    HORIZ_W,
    estimateTextWidth(data.element.id) + 16,
    estimateTextWidth(data.primaryValue, 6) + 16
  );
  const parasiticH =
    data.secondaryInfo.includes("ESR") || data.secondaryInfo.includes("DCR") || data.secondaryInfo.includes("ESL")
      ? 16
      : 0;
  return { id, x: pos.x, y: pos.y, w: textW, h: HORIZ_H + parasiticH };
}

export function getElementPins(el: CircuitElement, ground: string): {
  elecNodes: string[];
  signalInputs: string[];
  signalOutput: string | null;
  signalOutputs: string[];
  isGrounded: boolean;
} {
  const elecNodes: string[] = [];
  const signalInputs: string[] = [];
  let signalOutput: string | null = null;
  const signalOutputs: string[] = [];

  const pushNode = (n?: string) => {
    if (typeof n === "string" && n.length > 0) elecNodes.push(n);
  };

  switch (el.kind) {
    case "resistor":
    case "capacitor":
    case "inductor":
    case "vsource":
    case "isource":
    case "ac_source":
      pushNode(el.p);
      pushNode(el.n);
      break;
    case "bode_probe":
      if (el.num) signalInputs.push(el.num);
      if (el.den) signalInputs.push(el.den);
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
    case "transformer":
      pushNode(el.p1);
      pushNode(el.n1);
      pushNode(el.p2);
      pushNode(el.n2);
      break;
    case "comparator":
      if (el.inp) signalInputs.push(el.inp);
      if (el.inn) signalInputs.push(el.inn);
      if (el.out) {
        signalOutput = el.out;
        signalOutputs.push(el.out);
      }
      break;
    case "compensator":
      if (el.vref) signalInputs.push(el.vref);
      if (el.vfb) signalInputs.push(el.vfb);
      if (el.out) {
        signalOutput = el.out;
        signalOutputs.push(el.out);
      }
      break;
    case "sawtooth":
      if (el.out) {
        signalOutput = el.out;
        signalOutputs.push(el.out);
      }
      break;
    case "gain":
    case "limiter":
    case "integrator":
    case "not":
      if (el.in) signalInputs.push(el.in);
      if (el.out) {
        signalOutput = el.out;
        signalOutputs.push(el.out);
      }
      break;
    case "summer":
    case "and":
    case "or":
    case "nand":
    case "nor":
    case "xor":
      if (Array.isArray(el.ins)) {
        for (const s of el.ins) signalInputs.push(s);
      }
      if (el.out) {
        signalOutput = el.out;
        signalOutputs.push(el.out);
      }
      break;
    case "sr_latch":
      if (el.set) signalInputs.push(el.set);
      if (el.reset) signalInputs.push(el.reset);
      if (el.out) {
        signalOutput = el.out;
        signalOutputs.push(el.out);
      }
      if (el.out_bar) signalOutputs.push(el.out_bar);
      break;
    case "deadtime":
      if (el.in) signalInputs.push(el.in);
      if (el.out_hi) {
        signalOutput = el.out_hi;
        signalOutputs.push(el.out_hi);
      }
      if (el.out_lo) signalOutputs.push(el.out_lo);
      break;
    case "net_label":
      if (el.net) pushNode(el.net);
      break;
  }

  const isGrounded = elecNodes.includes(ground);
  return { elecNodes, signalInputs, signalOutput, signalOutputs, isGrounded };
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
    case "capacitor": {
      const esr = r(el.esr);
      const esl = r(el.esl);
      const tags: string[] = [];
      if (esr !== null && esr > 0) tags.push(`ESR ${formatSI(esr, "Ω", 2)}`);
      if (esl !== null && esl > 0) tags.push(`ESL ${formatSI(esl, "H", 2)}`);
      return {
        primary: formatSI(r(el.c), "F"),
        secondary: tags.length > 0 ? tags.join(" · ") : `${el.p} → ${el.n}`,
      };
    }
    case "inductor": {
      const dcr = r(el.dcr);
      return {
        primary: formatSI(r(el.l), "H"),
        secondary: dcr !== null && dcr > 0 ? `DCR ${formatSI(dcr, "Ω", 2)}` : `${el.p} → ${el.n}`,
      };
    }
    case "vsource": {
      const wf = el.waveform ?? {};
      if (wf.type === "dc") {
        return { primary: `${formatSI(r(wf.value), "V")}`, secondary: `${el.p} / ${el.n}` };
      }
      return { primary: String(wf.type ?? "src").toUpperCase(), secondary: `${el.p} / ${el.n}` };
    }
    case "isource": {
      const wf = el.waveform ?? {};
      if (wf.type === "dc") {
        return { primary: `${formatSI(r(wf.value), "A")}`, secondary: `${el.p} → ${el.n}` };
      }
      if (wf.type === "pulse") {
        return { primary: `${wf.v1 ?? 0}→${wf.v2 ?? 0} A`, secondary: `${el.p} → ${el.n}` };
      }
      return { primary: String(wf.type ?? "isrc").toUpperCase(), secondary: `${el.p} → ${el.n}` };
    }
    case "ac_source": {
      const isI = String(el.sourceType ?? "voltage").toLowerCase() === "current";
      const mag = el.acMag ?? 1;
      return {
        primary: `~AC ${isI ? "I" : "V"} ${mag}`,
        secondary: `${el.p} / ${el.n}`,
      };
    }
    case "bode_probe":
      return {
        primary: `BODE A/B`,
        secondary: `-${el.num ?? "A"}/${el.den ?? "B"}`,
      };
    case "vcvs":
    case "vccs":
      return { primary: `G=${formatSI(r(el.gain), "")}`, secondary: `${el.cp}/${el.cn}→${el.p}/${el.n}` };
    case "transformer": {
      const nr = r(el.n_ratio);
      const lm = r(el.lm);
      const dcr = r(el.dcr);
      return {
        primary: `1:${nr ?? "?"} · ${formatSI(lm, "H")}`,
        secondary: dcr !== null && dcr > 0 ? `DCR ${formatSI(dcr, "Ω", 2)}` : `${el.p1}/${el.n1} : ${el.p2}/${el.n2}`,
      };
    }
    case "diode":
      return { primary: `Vf ${formatSI(r(el.vf), "V")}`, secondary: `Ron ${formatSI(r(el.ron), "Ω")}` };
    case "pwl_switch": {
      const ron = r(el.on?.r);
      if (el.control?.type === "clock") {
        const f = r(el.control.freq);
        const d = r(el.control.duty);
        const dPct = d !== null ? `${(d * 100).toFixed(0)}%` : "—";
        return { primary: `${formatSI(f, "Hz")} · ${dPct}`, secondary: `Ron ${formatSI(ron, "Ω")}` };
      }
      return { primary: `G:${el.control?.signal ?? "?"}`, secondary: `Ron ${formatSI(ron, "Ω")}` };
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
      return { primary: `K=${formatSI(r(el.k), "")}`, secondary: `${el.in} → ${el.out}` };
    case "integrator":
      return { primary: `Ki=${formatSI(r(el.k), "")}`, secondary: `${el.in} → ${el.out}` };
    case "limiter":
      return { primary: `[${formatSI(r(el.lo), "")}, ${formatSI(r(el.hi), "")}]`, secondary: `${el.in} → ${el.out}` };
    case "sawtooth":
      return { primary: `${formatSI(r(el.freq), "Hz")}`, secondary: `→ ${el.out}` };
    case "comparator":
      return { primary: `${el.inp} > ${el.inn}`, secondary: `→ ${el.out}` };
    case "compensator": {
      const ct = String(el.comp_type ?? "type3").toUpperCase().replace("TYPE", "Type ");
      const fugf = r(el.f_ugf);
      const fz1 = r(el.f_z1);
      const fp1 = r(el.f_p1);
      return {
        primary: `${ct} · ${formatSI(fugf, "Hz", 2)}`,
        secondary:
          fz1 && fp1
            ? `z:${formatSI(fz1, "Hz", 2)} p:${formatSI(fp1, "Hz", 2)}`
            : `${el.vref}/${el.vfb} → ${el.out}`,
      };
    }
    case "and":
    case "or":
    case "nand":
    case "nor":
    case "xor":
      return { primary: el.kind.toUpperCase(), secondary: `${(el.ins ?? []).join(",")} → ${el.out}` };
    case "not":
      return { primary: "NOT", secondary: `¬${el.in} → ${el.out}` };
    case "sr_latch":
      return { primary: "SR-FF", secondary: `S:${el.set} R:${el.reset} → ${el.out}` };
    case "deadtime":
      return { primary: `DT ${formatSI(r(el.t_dead), "s", 2)}`, secondary: `${el.in} → H/L` };
    case "net_label":
      return { primary: String(el.net ?? "NET"), secondary: String(el.role ?? "label").toUpperCase() };
    default:
      return { primary: el.kind, secondary: "" };
  }
}

function getProbeMeta(
  el: CircuitElement,
  metrics: SimMetrics | null | undefined
): { probeText?: string; probeChannel?: ProbeChannel } {
  if (el.kind === "inductor") {
    return {
      probeChannel: "il",
      probeText: metrics ? `IL ${metrics.il_valley.toFixed(2)}~${metrics.il_peak.toFixed(2)}A` : undefined,
    };
  }
  if (el.kind === "capacitor" && (el.p === "vout" || el.n === "vout")) {
    return {
      probeChannel: "vout",
      probeText: metrics ? `Vout ${metrics.vout_avg.toFixed(3)}V` : undefined,
    };
  }
  return {};
}

// A passive branch wired across a series component belongs below it.
// Reflect the symbol when necessary, preserving the netlist and current sign.
function parallelBranches(circuit: CircuitIR) {
  const groups = new Map<string, CircuitElement[]>();
  for (const el of circuit.elements) {
    if (!["inductor", "resistor", "capacitor", "pwl_switch"].includes(el.kind) ||
        !el.p || !el.n || el.p === el.n || isShuntToGround(el, circuit.ground || "gnd")) continue;
    const key = JSON.stringify([el.p, el.n].sort());
    const group = groups.get(key) ?? [];
    group.push(el);
    groups.set(key, group);
  }
  const branches = new Map<string, { main: CircuitElement; row: number; reversed: boolean }>();
  for (const group of groups.values()) {
    const main = group.find(e => e.kind === "pwl_switch") ?? group.find(e => e.kind === "inductor") ?? group[0];
    let row = 0;
    for (const el of group) {
      if (el !== main && el.kind !== "pwl_switch") branches.set(el.id, { main, row: ++row, reversed: el.p === main.n });
    }
  }
  return branches;
}

export function reflowCircuit(circuit: CircuitIR): CircuitIR {
  const layout: NonNullable<CircuitIR["layout"]> = {};
  for (const [id, {reversed}] of parallelBranches(circuit)) {
    if (reversed) layout[id] = { flipX: true };
  }
  for (const probe of circuit.elements.filter(e => e.kind === "bode_probe")) {
    const source = circuit.elements.find(e => e.id === probe.source && e.kind === "ac_source");
    if (source && source.n === probe.num && source.p === probe.den) layout[source.id] = { flipX: true };
  }
  for (const [id,entry] of Object.entries(circuit.layout ?? {})) {
    if (entry.pinned) layout[id] = entry;
  }
  return { ...circuit, layout, wireOffsets: {} };
}

export function buildCircuitGraph(
  circuit: CircuitIR | null,
  overrides: Record<string, number>,
  selectedId: string | null,
  selectedEdgeId: string | null,
  toolMode: "select" | "probe",
  probedExprs: Set<string>,
  metrics: SimMetrics | null | undefined,
  cleanSchematic: boolean,
  showProbeBadges: boolean,
  showAcMarkers: boolean,
  acVisual: AcVisualSpec | null,
  customPositions?: Record<string, { x: number; y: number }>,
  onWireOffsetChange?: (edgeId: string, nextOffset: number) => void,
  selectedIds?: Set<string>
): { nodes: AnySchematicNode[]; edges: Edge<CircuitEdgeData>[] } {
  if (!circuit) return { nodes: [], edges: [] };

  const params = effectiveParams(circuit, overrides);
  const gnd = circuit.ground || "gnd";
  const powerEls: CircuitElement[] = [];
  const ctrlEls: CircuitElement[] = [];

  for (const el of circuit.elements) {
    if (isControlElement(el)) ctrlEls.push(el);
    else powerEls.push(el);
  }

  const positions = new Map<string, { x: number; y: number }>();
  // Sync-Buck half-bridge has BOTH a high-side switch (vin->sw) AND a low-side switch (sw->gnd),
  // whereas Boost only has a low-side switch (sw->gnd) without a high-side switch.
  const hasHighSideSwitch = powerEls.some(
    (e) => e.kind === "pwl_switch" && e.p !== gnd && e.n !== gnd
  );
  const isBoostLike =
    !hasHighSideSwitch &&
    powerEls.some((e) => e.kind === "pwl_switch" && (e.p === gnd || e.n === gnd));

  // Classify power elements into clean left-to-right textbook rail stations:
  // x=90: input shunt (V1)
  // x=165: first series element (Buck S1 / Boost L1 / R1)
  // x=315: switch-node shunt (Buck D1 / Boost S1)
  // x=390: second series element (Buck L1 / Boost D1)
  // x=555, 690, 825: output shunt branch columns (C1, R1, ILOAD...)
  const inputShunts: CircuitElement[] = [];
  const seriesStage1: CircuitElement[] = [];
  const midShunts: CircuitElement[] = [];
  const seriesStage2: CircuitElement[] = [];
  const outShunts: CircuitElement[] = [];
  const otherPower: CircuitElement[] = [];

  const branches = parallelBranches(circuit);
  for (const el of powerEls) {
    if (branches.has(el.id)) continue;
    const shunt = isShuntToGround(el, gnd);
    const pins = getElementPins(el, gnd);
    const nonGnd = pins.elecNodes.filter((n) => n !== gnd);
    const touchesVout = nonGnd.includes("vout");
    const touchesVin = nonGnd.includes("vin");
    const touchesSw = nonGnd.includes("sw");

    if (shunt) {
      if (el.kind === "vsource" || touchesVin) inputShunts.push(el);
      else if (touchesSw && !touchesVout) midShunts.push(el);
      else if (touchesVout || el.kind === "capacitor" || el.kind === "resistor" || el.kind === "isource" || el.kind === "pwl_switch") outShunts.push(el);
      else midShunts.push(el);
    } else {
      if (el.kind === "transformer") {
        seriesStage1.push(el);
      } else if (isBoostLike) {
        if (el.kind === "inductor") seriesStage1.push(el);
        else if (el.kind === "diode") seriesStage2.push(el);
        else otherPower.push(el);
      } else {
        if (el.kind === "pwl_switch" || (touchesVin && !touchesVout)) seriesStage1.push(el);
        else if (el.kind === "inductor" || touchesVout) seriesStage2.push(el);
        else otherPower.push(el);
      }
    }
  }

  // Sort output shunts cleanly: Capacitor -> Resistor -> Current Source
  const outOrder = (el: CircuitElement) =>
    el.kind === "capacitor" ? 0 : el.kind === "resistor" ? 1 : el.kind === "isource" ? 2 : 3;
  const branch = (el: CircuitElement) => el.p === gnd ? el.n : el.p;
  outShunts.sort((a, b) => {
    const left = branch(a), right = branch(b);
    if (left === right) return outOrder(a) - outOrder(b);
    return left === "vout" ? -1 : right === "vout" ? 1 : String(left).localeCompare(String(right));
  });

  // Position power stage elements with mathematically aligned rail Y & shunt X
  // Shift downstream columns cleanly right whenever multiple input shunts (e.g. V1 + CIN) exist
  // so auxiliary series elements (e.g. ACOT R_TON) never overlap CIN.
  const hasTransformer = powerEls.some((e) => e.kind === "transformer");
  const inputExtraSpread = Math.max(0, inputShunts.length - 1) * 128;
  const extraMidSpread = Math.max(0, midShunts.length - 1) * 160;
  inputShunts.forEach((el, i) => {
    const cx = 96 + i * 112;
    positions.set(el.id, { x: snapToGrid(cx - VERT_CENTER_X), y: VERT_DROP_Y });
  });
  seriesStage1.forEach((el, i) => {
    const xPos = hasTransformer ? 240 + inputExtraSpread : 192 + inputExtraSpread;
    positions.set(el.id, { x: snapToGrid(xPos), y: RAIL_Y - HORIZ_CENTER_OFFSET + i * 96 });
  });
  midShunts.forEach((el, i) => {
    if (hasTransformer) {
      // Flyback primary low-side switch sits cleanly under primary side of TX1 (no crossing with secondary sec rail!)
      const cx = 224 + inputExtraSpread + i * 128;
      positions.set(el.id, { x: snapToGrid(cx - VERT_CENTER_X), y: VERT_DROP_Y + 96 });
    } else {
      const cx = 384 + inputExtraSpread + i * 160;
      positions.set(el.id, { x: snapToGrid(cx - VERT_CENTER_X), y: VERT_DROP_Y });
    }
  });
  seriesStage2.forEach((el, i) => {
    const xPos = hasTransformer
      ? 416 + inputExtraSpread
      : midShunts.length > 0
        ? 512 + inputExtraSpread + extraMidSpread
        : 384 + inputExtraSpread;
    positions.set(el.id, { x: snapToGrid(xPos), y: RAIL_Y - HORIZ_CENTER_OFFSET + i * 96 });
  });
  const outStartX = hasTransformer
    ? 576 + inputExtraSpread
    : midShunts.length > 0
      ? 672 + inputExtraSpread + extraMidSpread
      : seriesStage2.length > 0
        ? 576 + inputExtraSpread
        : 416 + inputExtraSpread;
  outShunts.forEach((el, i) => {
    const cx = outStartX + i * COL_STEP;
    positions.set(el.id, { x: snapToGrid(cx - VERT_CENTER_X), y: VERT_DROP_Y });
  });
  otherPower.forEach((el, i) => {
    positions.set(el.id, {
      x: snapToGrid(outStartX + (outShunts.length + i) * COL_STEP),
      y: RAIL_Y - HORIZ_CENTER_OFFSET,
    });
  });

  for (const [id, {main, row}] of branches) {
    const base = positions.get(main.id);
    if (base) positions.set(id, { x: base.x, y: base.y + row * 112 });
  }

  // Control & Digital Logic DAG layout below power stage
  const producerOf = new Map<string, { id: string; handle: string }>();
  for (const el of circuit.elements) {
    const pins = getElementPins(el, gnd);
    if (pins.signalOutput) producerOf.set(pins.signalOutput, { id: el.id, handle: "pin:out" });
    if (el.kind === "sr_latch" && el.out_bar) {
      producerOf.set(el.out_bar, { id: el.id, handle: "pin:out_bar" });
    }
    if (el.kind === "deadtime") {
      if (el.out_hi) producerOf.set(el.out_hi, { id: el.id, handle: "pin:out_hi" });
      if (el.out_lo) producerOf.set(el.out_lo, { id: el.id, handle: "pin:out_lo" });
    }
    if (el.kind === "vsource" && el.p && el.p !== gnd) {
      producerOf.set(el.p, { id: el.id, handle: "pin:p" });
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
      if (prod && ctrlIds.has(prod.id) && prod.id !== id) {
        maxD = Math.max(maxD, computeDepth(prod.id, stack) + 1);
      }
    }
    stack.delete(id);
    depth.set(id, maxD);
    return maxD;
  };
  for (const el of ctrlEls) computeDepth(el.id);

  const columnStep = Math.max(...depth.values(), 0) >= 3 ? CTRL_COL_STEP : 320;
  const controlTop = Math.max(CTRL_Y, ...Array.from(branches.keys(), id => (positions.get(id)?.y ?? 0) + 144)) + (columnStep === CTRL_COL_STEP ? 56 : 0);
  const depthRows = new Map<number, CircuitElement[]>();
  for (const el of ctrlEls) {
    const d = depth.get(el.id) ?? 0;
    if (!depthRows.has(d)) depthRows.set(d, []);
    depthRows.get(d)!.push(el);
  }

  // Sugiyama barycenter ordering across control columns to minimize wire crossings
  const sortedDepths = Array.from(depthRows.keys()).sort((a, b) => a - b);
  // A standalone differential measurement belongs between its two taps.
  // Keep the whole downstream chain aligned with the first control column.
  const roots = depthRows.get(0) ?? [];
  const sensor = roots.length === 1 && roots[0].kind === "summer" ? roots[0] : undefined;
  const measured = sensor?.ins?.length === 2 && powerEls.find(el =>
    el.p && el.n && el.p !== gnd && el.n !== gnd &&
    sensor.ins.includes(el.p) && sensor.ins.includes(el.n) && !branches.has(el.id));
  let columnX = measured ? Math.max(0, (positions.get(measured.id)?.x ?? 112) - 112) : 0;
  for (const d of sortedDepths) {
    const list = depthRows.get(d)!;
    if (d > 0 && list.length > 1) {
      list.sort((a, b) => {
        const bary = (el: CircuitElement) => {
          const pins = getElementPins(el, gnd);
          const ys: number[] = [];
          for (const s of pins.signalInputs) {
            const prod = producerOf.get(s);
            if (prod && positions.has(prod.id)) ys.push(positions.get(prod.id)!.y);
          }
          return ys.length > 0 ? ys.reduce((acc, v) => acc + v, 0) / ys.length : 9999;
        };
        return bary(a) - bary(b);
      });
    }
    // Place same-depth control parts in a 2-D cluster: shunt sources that share a net
    // sit side-by-side so high-fanout nets (clk/vref/pwm) never pierce a vertical stack.
    const shunts = list.filter((el) => isShuntToGround(el, gnd));
    const blocks = list.filter((el) => !isShuntToGround(el, gnd));
    const shuntNets = new Map<string, CircuitElement[]>();
    for (const el of shunts) {
      const pins = getElementPins(el, gnd);
      const net = pins.elecNodes.find((n) => n !== gnd) ?? el.id;
      if (!shuntNets.has(net)) shuntNets.set(net, []);
      shuntNets.get(net)!.push(el);
    }
    let shuntRow = 0;
    for (const group of shuntNets.values()) {
      group.forEach((el, col) => {
        const cx = 96 + columnX + col * 112;
        positions.set(el.id, {
          x: snapToGrid(cx - VERT_CENTER_X),
          y: controlTop + shuntRow * CTRL_ROW_STEP,
        });
      });
      shuntRow += 1;
    }
    blocks.forEach((el, idx) => {
      const row = shuntRow + idx;
      positions.set(el.id, {
        x: snapToGrid(80 + columnX),
        y: controlTop - HORIZ_CENTER_OFFSET + row * CTRL_ROW_STEP,
      });
    });
    const widestGroup = Math.max(1, ...Array.from(shuntNets.values(), group => group.length));
    columnX += Math.max(columnStep, widestGroup === 1 ? 192 : 208 + (widestGroup - 1) * 112);
  }

  // A synchronous one-shot shares the complementary gate between the low side
  // and timer reset. Put the reset below its capacitor and the latch beside it.
  const complementaryDrivers=new Set<string>();
  for (const latch of ctrlEls.filter(e=>e.kind==="sr_latch" && e.out_bar)) {
    const driven=powerEls.filter(e=>e.kind==="pwl_switch" && e.control?.signal===latch.out_bar);
    if (driven.length!==2 || !driven.some(e=>branch(e)==="sw")) continue;
    const reset=driven.find(e=>branch(e)!=="sw" && isShuntToGround(e,gnd));
    if (!reset) continue;
    const timer=outShunts.find(e=>e.kind==="capacitor" && branch(e)===branch(reset));
    const pos=timer && positions.get(timer.id);
    if (!pos || !ctrlEls.some(e=>e.kind==="comparator" && e.out===latch.reset && e.inp===branch(reset))) continue;
    const x=pos.x-VERT_CENTER_X;
    const moves=[{id:reset.id,x,y:pos.y+112},{id:latch.id,x:x-208,y:controlTop-32}];
    if (moves.every(m=>Array.from(positions).every(([id,q])=>id===m.id ||
        Math.abs(q.x-m.x)>=112 || Math.abs(q.y-m.y)>=96))) {
      complementaryDrivers.add(latch.id);
      for (const m of moves) positions.set(m.id,{x:m.x,y:m.y});
    }
  }

  // Keep the two comparator inputs on separate vertical returns. Align the
  // timer reference directly with the lower input so it needs no U-turn.
  for (const latch of ctrlEls.filter(e=>e.kind==="sr_latch")) {
    const fb=ctrlEls.find(e=>e.kind==="comparator" && e.out===latch.set && e.inn==="vout");
    const cmp=ctrlEls.find(e=>e.kind==="comparator" && e.out===latch.reset);
    const ref=cmp && ctrlEls.find(e=>e.kind==="vsource" && e.p===cmp.inn);
    if (!fb || !cmp || !ref || !outShunts.some(e=>e.kind==="capacitor" && branch(e)===cmp.inp)) continue;
    const p=positions.get(cmp.id)!, f=positions.get(fb.id)!;
    if(p.x!==f.x || p.y<f.y+112) continue;
    const x=p.x+144;
    if (Array.from(positions).some(([id,q])=>id!==cmp.id && id!==ref.id &&
        q.x>x-248 && q.x<x+128 && q.y>p.y-96 && q.y<p.y+160)) continue;
    positions.set(cmp.id,{x,y:p.y});
    positions.set(ref.id,{x:x-136,y:p.y+64});
  }

  // An explicitly placed driver is the origin of its downstream chain.
  // When a new receiver connects, do not put it behind or on top of that driver.
  const anchored = new Set<string>();
  for (const d of sortedDepths) {
    for (const el of depthRows.get(d) ?? []) {
      const manual = circuit.layout?.[el.id];
      if (manual?.x != null && manual.y != null) {
        anchored.add(el.id);
        continue;
      }
      const parents = getElementPins(el, gnd).signalInputs.map(s => producerOf.get(s)?.id)
        .filter((id): id is string => !!id && anchored.has(id));
      if (!parents.length) continue;
      const origins = parents.map(id => {
        const pos = positions.get(id)!;
        return {x: circuit.layout?.[id]?.x ?? pos.x, y: circuit.layout?.[id]?.y ?? pos.y};
      });
      const x = snapToGrid(Math.max(...origins.map(p => p.x)) + COL_STEP);
      let y = snapToGrid(origins[0].y);
      const occupied = Array.from(positions, ([id,pos]) => ({
        id, x: circuit.layout?.[id]?.x ?? pos.x, y: circuit.layout?.[id]?.y ?? pos.y,
      }));
      while (occupied.some(p => p.id !== el.id && Math.abs(p.x-x) < 128 && Math.abs(p.y-y) < 96))
        y += CTRL_ROW_STEP;
      positions.set(el.id, {x,y});
      anchored.add(el.id);
    }
  }

  // Loop Bode Kit: keep VAC/BP on the feedback path instead of dumping them on the power rail.
  const powerXs = powerEls.map((e) => positions.get(e.id)?.x ?? 0);
  const rightPower = Math.max(640, ...powerXs);
  const maxCtrlX = Math.max(
    640,
    ...circuit.elements
      .filter((e) => isControlElement(e) && e.kind !== "ac_source" && e.kind !== "bode_probe")
      .map((e) => positions.get(e.id)?.x ?? 0)
  );
  // Keep measurement pairs in their own column, outside the gate return.
  const kitX = snapToGrid(Math.max(rightPower, maxCtrlX) + COL_STEP);
  const sources = circuit.elements.filter(e => e.kind === "ac_source");
  const probes = circuit.elements.filter(e => e.kind === "bode_probe");
  const paired = new Map<string, string>();
  sources.forEach((source, index) => {
    const x = kitX + index * 240;
    positions.set(source.id, { x, y: RAIL_Y - HORIZ_CENTER_OFFSET });
    const probe = probes.find(p => p.source === source.id && p.num === source.n && p.den === source.p);
    if (probe) {
      paired.set(probe.id, source.id);
      positions.set(probe.id, { x, y: RAIL_Y - HORIZ_CENTER_OFFSET + 112 });
    }
  });
  probes.filter(p => !paired.has(p.id)).forEach((p, i) =>
    positions.set(p.id, { x: kitX + (sources.length + i) * 240, y: controlTop - HORIZ_CENTER_OFFSET }));
  const kitSources = new Set(paired.values());
  const flipped = (id: string) => circuit.layout?.[id]?.flipX ?? kitSources.has(id);

  // Helper to get current placed position of an element (transient drag > persisted layout > auto-layout)
  const posOf = (id: string): { x: number; y: number } => {
    if (customPositions?.[id]) return customPositions[id];
    const lay = circuit.layout?.[id];
    if (lay && typeof lay.x === "number" && typeof lay.y === "number") {
      return { x: lay.x, y: lay.y };
    }
    return positions.get(id) ?? { x: 60, y: 60 };
  };

  // Collapsed Subcircuit Groups: members are hidden behind a single hierarchical SubcircuitNode
  const collapsedGroups = (circuit.groups ?? []).filter(
    (g) => g.collapsed && Array.isArray(g.members) && g.members.length >= 2
  );
  const collapsedGroupByMember = new Map<string, SubcircuitGroup>();
  for (const g of collapsedGroups) {
    for (const m of g.members) collapsedGroupByMember.set(m, g);
  }

  const isNodeSelected = (id: string) =>
    selectedIds ? selectedIds.has(id) : selectedId === id;

  // Build Circuit Nodes (skip elements folded into a collapsed subcircuit)
  const nodes: AnySchematicNode[] = [];
  for (const el of circuit.elements) {
    if (collapsedGroupByMember.has(el.id)) continue;
    const pins = getElementPins(el, gnd);
    const desc = describeElement(el, params, overrides);
    const refParams = getElementReferencedParams(el);
    const hasOverride = refParams.some((p) => p in overrides);
    const probeMeta = getProbeMeta(el, metrics);
    const pos = posOf(el.id);
    const lay = circuit.layout?.[el.id];
    const isVerticalGnd = isShuntToGround(el, gnd);
    const isProbed =
      probedExprs.has(`i(${el.id})`) ||
      pins.signalOutputs.some((s) => probedExprs.has(`s(${s})`));

    let acInjectLabel: string | undefined;
    let bodeProbeLabel: string | undefined;
    if (acVisual) {
      if (acVisual.mode === "gvd" && el.kind === "pwl_switch") {
        acInjectLabel = "~AC Duty 注入";
      } else if (acVisual.mode === "gvr" && el.id === acVisual.sourceId) {
        acInjectLabel = `~AC ${el.id}`;
      } else if (
        acVisual.mode === "loop_gain" &&
        (el.id === acVisual.sourceId ||
          (el.kind === "summer" && Array.isArray(el.ins) && el.ins.includes(acVisual.outputNode)))
      ) {
        acInjectLabel = el.kind === "summer" ? "~AC 环路注入" : `~AC ${el.id}`;
      }

      if (
        (el.kind === "capacitor" || el.kind === "resistor") &&
        (el.p === acVisual.outputNode || el.n === acVisual.outputNode)
      ) {
        const capAtOut = circuit.elements.find(
          (x) => x.kind === "capacitor" && (x.p === acVisual.outputNode || x.n === acVisual.outputNode)
        );
        const targetId =
          capAtOut?.id ??
          circuit.elements.find(
            (x) =>
              (x.kind === "resistor" || x.kind === "inductor") &&
              (x.p === acVisual.outputNode || x.n === acVisual.outputNode)
          )?.id;
        if (el.id === targetId) {
          bodeProbeLabel = `BODE v(${acVisual.outputNode})`;
        }
      }
    }

    nodes.push({
      id: el.id,
      type: "circuit",
      className: lay?.pinned ? "auto-pinned" : undefined,
      position: pos,
      selected: isNodeSelected(el.id),
      data: {
        element: el,
        groundName: gnd,
        primaryValue: desc.primary,
        secondaryInfo: desc.secondary,
        isControl: isControlElement(el),
        isLogic: LOGIC_KINDS.has(el.kind),
        isGrounded: pins.isGrounded,
        isVerticalGnd,
        rot: lay?.rot ?? 0,
        flipX: flipped(el.id),
        flipY: !!lay?.flipY,
        hasOverride,
        cleanSchematic,
        showProbeBadges,
        showAcMarkers,
        acInjectLabel,
        bodeProbeLabel,
        toolMode,
        isProbed,
        ...probeMeta,
      },
    });
  }

  // Emit collapsed Subcircuit Macro Nodes positioned at persisted layout or member centroid
  const groupPositions = new Map<string, { x: number; y: number }>();
  for (const g of collapsedGroups) {
    const ports = computeSubcircuitBoundaryPorts(circuit, g.members);
    let gPos = customPositions?.[g.id];
    if (!gPos) {
      const lay = circuit.layout?.[g.id];
      if (lay && typeof lay.x === "number" && typeof lay.y === "number") {
        gPos = { x: lay.x, y: lay.y };
      } else {
        let sx = 0;
        let sy = 0;
        for (const m of g.members) {
          const p = posOf(m);
          sx += p.x;
          sy += p.y;
        }
        gPos = {
          x: Math.round(sx / Math.max(1, g.members.length) / 16) * 16,
          y: Math.round(sy / Math.max(1, g.members.length) / 16) * 16,
        };
      }
    }
    groupPositions.set(g.id, gPos);
    nodes.push({
      id: g.id,
      type: "subcircuit",
      position: gPos,
      selected: isNodeSelected(g.id),
      data: {
        groupId: g.id,
        name: g.name,
        memberCount: g.members.length,
        ports,
      },
    });
  }

  const wireOffsetOf = (eid: string) => circuit.wireOffsets?.[eid] ?? 0;

  // Snapshot bounding boxes of rendered components so orthogonal wires auto-avoid crossing symbols
  const obstacles: RouteBox[] = nodes
    .filter((n) => n.type === "circuit" || n.type === "subcircuit")
    .map((n) => {
      if (n.type === "subcircuit") {
        return { id: n.id, x: n.position.x, y: n.position.y, w: 160, h: 80 };
      }
      return elementBoundingBox(n.id, n.position, n.data as CircuitNodeData);
    });

  // Collect vertical drop wire segments for SVG bridge jump arcs on perpendicular crossings
  const verticalCrossings: Array<{ x: number; y1: number; y2: number; net: string }> = [];

  const edges: Edge<CircuitEdgeData>[] = [];
  const edgeKeys = new Set<string>();
  const addEdge = (edge: Edge<CircuitEdgeData>) => {
    if (edge.targetHandle && !String(edge.targetHandle).endsWith("-tgt")) {
      edge.targetHandle = `${edge.targetHandle}-tgt`;
    }
    const k = `${edge.source}:${edge.sourceHandle ?? ""}->${edge.target}:${edge.targetHandle ?? ""}:${edge.data?.netName ?? ""}`;
    if (edgeKeys.has(k)) return;
    edgeKeys.add(k);
    if (edge.data) {
      edge.data.obstacles = obstacles;
      edge.data.verticalCrossings = verticalCrossings;
    }
    edges.push(edge);
  };

  // Group electrical elements by non-ground net (skipping wireless net_label nodes & folding collapsed subcircuit members)
  type NetMember = {
    nodeId: string;
    el: CircuitElement;
    pinHandle: string;
    isVert: boolean;
    isGroup: boolean;
  };
  const netMembers = new Map<string, NetMember[]>();
  for (const el of circuit.elements) {
    if (el.kind === "net_label") continue;
    const grp = collapsedGroupByMember.get(el.id);
    const isVert = !grp && isShuntToGround(el, gnd);
    const pairs: Array<[string, string | undefined]> =
      el.kind === "diode"
        ? [
            ["anode", el.anode],
            ["cathode", el.cathode],
          ]
        : el.kind === "vcvs" || el.kind === "vccs"
          ? [
              ["cp", el.cp],
              ["cn", el.cn],
              ["p", el.p],
              ["n", el.n],
            ]
          : el.kind === "transformer"
            ? [
                ["p1", el.p1],
                ["n1", el.n1],
                ["p2", el.p2],
                ["n2", el.n2],
              ]
            : [
                ["p", el.p],
                ["n", el.n],
              ];
    for (const [pin, netName] of pairs) {
      if (!netName || netName === gnd) continue;
      const nodeId = grp ? grp.id : el.id;
      const pinHandle = grp ? `port:${netName}` : `pin:${pin}`;
      if (!netMembers.has(netName)) netMembers.set(netName, []);
      if (!netMembers.get(netName)!.some((x) => x.nodeId === nodeId && x.pinHandle === pinHandle)) {
        netMembers.get(netName)!.push({ nodeId, el, pinHandle, isVert, isGroup: !!grp });
      }
    }
  }

  const nodePosOf = (id: string) => groupPositions.get(id) ?? posOf(id);
  // Junction IDs and feedback references must survive both preview and persisted moves.
  const canonicalPos = (id: string) => positions.get(id) ?? nodePosOf(id);

  // Track primary junction node per net so control feedback wires tap cleanly off the rail dot!
  const netTapNode = new Map<string, { id: string; handle: string }>();

  const makeNetEdgeStyle = (netName: string, isSelected: boolean) => {
    const isNetProbed = probedExprs.has(`v(${netName})`);
    const isBodeNode = showAcMarkers && acVisual?.outputNode === netName;
    const stroke = isSelected
      ? "var(--accent)"
      : isBodeNode
        ? "var(--ch3)"
        : isNetProbed
          ? "var(--ch1)"
          : "var(--wire)";
    return {
      isNetProbed,
      isBodeNode,
      stroke,
      strokeWidth: isSelected ? 3.4 : isBodeNode || isNetProbed ? 2.5 : 1.8,
    };
  };

  for (const [netName, members] of netMembers.entries()) {
    // A single injection terminal feeds both the B input and feedback.
    // Put a real junction outside the symbol so they share one visible stem.
    if (members.length === 1) {
      const m = members[0];
      if (!m.isGroup && kitSources.has(m.nodeId) && m.pinHandle === "pin:p" &&
          flipped(m.nodeId) && !circuit.layout?.[m.nodeId]?.rot) {
        const p = nodePosOf(m.nodeId);
        const id = `__junc_${netName}_tap`;
        const probe = probes.find(bp => paired.get(bp.id) === m.nodeId)!;
        const bp = nodePosOf(probe.id);
        const aligned = bp.x === p.x && bp.y > p.y && !collapsedGroupByMember.has(probe.id) &&
          !circuit.layout?.[probe.id]?.rot && !circuit.layout?.[probe.id]?.flipX;
        const x = p.x + HORIZ_W + 40, y = (aligned ? bp.y : p.y) + HORIZ_CENTER_OFFSET;
        const st = makeNetEdgeStyle(netName, false);
        nodes.push({ id, type:"junction", draggable:false, selectable:false,
          position:{ x:x-JUNC_SIZE/2, y:y-JUNC_SIZE/2 },
          data:{netName, isBode:st.isBodeNode, isProbed:st.isNetProbed} });
        const eid = `net-${netName}-${m.nodeId}-${id}`;
        addEdge({id:eid, source:m.nodeId, sourceHandle:m.pinHandle, target:id, targetHandle:aligned ? "top" : "left",
          type:"orthogonal", selected:selectedEdgeId === eid,
          data:{edgeKind:"net",netName,wireOffset:wireOffsetOf(eid),onWireOffsetChange},
          style:{stroke:st.stroke,strokeWidth:st.strokeWidth}});
        netTapNode.set(netName,{id,handle:"bottom"});
      }
      continue;
    }

    // Sort left-to-right by X coordinate
    const sorted = [...members].sort((a, b) => canonicalPos(a.nodeId).x - canonicalPos(b.nodeId).x);
    const hasVert = sorted.some((m) => m.isVert);

    const hasBranch = sorted.some(m => branches.has(m.nodeId) &&
      sorted.some(other => other.nodeId === branches.get(m.nodeId)?.main.id));
    if (!hasVert && !hasBranch) {
      // Pure horizontal-to-horizontal net chain
      for (let i = 0; i < sorted.length - 1; i++) {
        const a = sorted[i];
        const b = sorted[i + 1];
        const eid = `net-${netName}-${a.nodeId}-${b.nodeId}`;
        const isSel = selectedEdgeId === eid;
        const st = makeNetEdgeStyle(netName, isSel);
        addEdge({
          id: eid,
          source: a.nodeId,
          sourceHandle: a.pinHandle,
          target: b.nodeId,
          targetHandle: b.pinHandle,
          type: "orthogonal",
          selected: isSel,
          className: isSel ? "edge-selected" : undefined,
          label: i === 0 ? (st.isBodeNode ? `${netName} [BODE]` : netName) : undefined,
          data: {
            edgeKind: "net",
            netName,
            wireOffset: wireOffsetOf(eid),
            onWireOffsetChange,
          },
          interactionWidth: 22,
          labelStyle: { fontSize: 10, fontWeight: 700, fill: st.stroke },
          labelBgStyle: { fill: "var(--bg)", fillOpacity: 0.94 },
          labelBgPadding: [4, 2],
          labelBgBorderRadius: 4,
          style: { stroke: st.stroke, strokeWidth: st.strokeWidth },
        });
      }
      netTapNode.set(netName, { id: sorted[0].nodeId, handle: sorted[0].pinHandle });
      continue;
    }

    // Rail + Vertical-Shunt Bus Topology with exact T-Junction dots!
    const isTxPrimaryDrop =
      sorted.length === 2 &&
      sorted.some((m) => !m.isGroup && m.el.kind === "transformer" && m.pinHandle === "pin:n1") &&
      sorted.some((m) => m.isVert);
    if (isTxPrimaryDrop) {
      const txM = sorted.find((m) => !m.isGroup && m.el.kind === "transformer")!;
      const swM = sorted.find((m) => m.isVert)!;
      const swPos = nodePosOf(swM.nodeId);
      const txPos = nodePosOf(txM.nodeId);
      const cornerX = swPos.x + VERT_CENTER_X;
      const cornerY = snapToGrid(txPos.y + HORIZ_CENTER_OFFSET + 8);
      const jId = `__junc_${netName}_tx`;
      const stBase = makeNetEdgeStyle(netName, false);
      nodes.push({
        id: jId,
        type: "junction",
        position: { x: cornerX - JUNC_SIZE / 2, y: cornerY - JUNC_SIZE / 2 },
        draggable: false,
        selectable: false,
        data: { netName, isBode: stBase.isBodeNode, isProbed: stBase.isNetProbed },
      });
      const eid1 = `net-${netName}-${jId}-${txM.nodeId}`;
      const isSel1 = selectedEdgeId === eid1;
      const st1 = makeNetEdgeStyle(netName, isSel1);
      addEdge({
        id: eid1,
        source: jId,
        sourceHandle: "right",
        target: txM.nodeId,
        targetHandle: txM.pinHandle,
        type: "orthogonal",
        selected: isSel1,
        className: isSel1 ? "edge-selected" : undefined,
        label: netName,
        data: { edgeKind: "net", netName, wireOffset: wireOffsetOf(eid1), onWireOffsetChange },
        interactionWidth: 22,
        labelStyle: { fontSize: 10, fontWeight: 700, fill: st1.stroke },
        labelBgStyle: { fill: "var(--bg)", fillOpacity: 0.94 },
        labelBgPadding: [4, 2],
        labelBgBorderRadius: 4,
        style: { stroke: st1.stroke, strokeWidth: st1.strokeWidth },
      });
      const eid2 = `net-${netName}-${jId}-${swM.nodeId}`;
      const isSel2 = selectedEdgeId === eid2;
      const st2 = makeNetEdgeStyle(netName, isSel2);
      addEdge({
        id: eid2,
        source: jId,
        sourceHandle: "bottom",
        target: swM.nodeId,
        targetHandle: swM.pinHandle,
        type: "orthogonal",
        selected: isSel2,
        className: isSel2 ? "edge-selected" : undefined,
        data: { edgeKind: "net", netName, wireOffset: wireOffsetOf(eid2), onWireOffsetChange },
        interactionWidth: 22,
        style: { stroke: st2.stroke, strokeWidth: st2.strokeWidth },
      });
      netTapNode.set(netName, { id: jId, handle: "bottom" });
      continue;
    }

    const controlOnly = sorted.every((m) => isControlElement(m.el) && m.el.kind !== "ac_source");
    const shuntYs = sorted
      .filter((m) => m.isVert)
      .map((m) => snapToGrid(canonicalPos(m.nodeId).y));
    // Anchor the rail to this net's shunt pins (or the canonical power/control rail).
    // Never follow a dragged/committed series part such as L1, or the bus slices through R1.
    const railY =
      shuntYs.length > 0
        ? shuntYs.slice().sort((a, b) => a - b)[0]
        : controlOnly
          ? CTRL_Y
          : RAIL_Y;
    const isNetProbed = probedExprs.has(`v(${netName})`);
    const isBodeNode = showAcMarkers && acVisual?.outputNode === netName;

    type BusAnchor = { nodeId: string; leftHandle: string; rightHandle: string; x: number };
    const busAnchors: BusAnchor[] = [];
    const branchTaps = new Map<number, string>();
    let jIdx = 0;

    for (const m of sorted) {
      const p = nodePosOf(m.nodeId);
      if (m.isVert) {
        let cx = p.x + VERT_CENTER_X;
        const pinY = snapToGrid(p.y);
        let jointY = railY;
        // Above the rail, a straight drop would pass through its own target.
        if (pinY < railY) {
          const box = obstacles.find(b => b.id === m.nodeId)!;
          const nearby = obstacles.filter(b => b.y <= railY && b.y + b.h >= pinY);
          const tracks = nearby.flatMap(b => [snapToGrid(b.x - 16), snapToGrid(b.x + b.w + 16)]);
          // Keep a raised shunt on the outgoing side of a nearby series pin.
          // Otherwise the rail doubles back through that pin to reach the tap.
          const series = sorted.find(other => !other.isVert && !other.isGroup &&
            !circuit.layout?.[other.nodeId]?.rot && !flipped(other.nodeId) &&
            Math.abs(nodePosOf(other.nodeId).x+HORIZ_W/2-cx) < HORIZ_W/2);
          const exit = series && nodePosOf(series.nodeId).x;
          if (series && nodePosOf(series.nodeId).y + HORIZ_CENTER_OFFSET < pinY) jointY = pinY;
          const penalty = (x:number) => {
            if (exit === undefined) return 0;
            if (series?.pinHandle === "pin:n" && x < exit+HORIZ_W+8) return HORIZ_W*2;
            if (series?.pinHandle === "pin:p" && x > exit-8) return HORIZ_W*2;
            return 0;
          };
          cx = tracks
            .filter(x => nearby.every(b => x < b.x || x > b.x + b.w))
            .sort((a, b) => Math.abs(a-cx)+penalty(a)-Math.abs(b-cx)-penalty(b))[0] ?? snapToGrid(box.x - 16);
        }
        const jId = `__junc_${netName}_${jIdx++}`;
        const jPos = customPositions?.[jId] ?? { x: cx - JUNC_SIZE / 2, y: jointY - JUNC_SIZE / 2 };
        nodes.push({
          id: jId,
          type: "junction",
          position: jPos,
          draggable: false,
          selectable: false,
          data: { netName, isBode: isBodeNode, isProbed: isNetProbed },
        });
        const dropEid = `net-${netName}-${jId}-${m.nodeId}`;
        const isSel = selectedEdgeId === dropEid;
        const st = makeNetEdgeStyle(netName, isSel);
        addEdge({
          id: dropEid,
          source: jId,
          sourceHandle: pinY < railY ? "top" : "bottom",
          target: m.nodeId,
          targetHandle: m.pinHandle,
          type: "orthogonal",
          selected: isSel,
          className: isSel ? "edge-selected" : undefined,
          data: {
            edgeKind: "net",
            netName,
            wireOffset: wireOffsetOf(dropEid),
            corridorY: pinY !== railY && pinY < railY ? pinY : undefined,
            onWireOffsetChange,
          },
          interactionWidth: 20,
          style: { stroke: st.stroke, strokeWidth: st.strokeWidth },
        });
        busAnchors.push({ nodeId: jId, leftHandle: "left", rightHandle: "right", x: cx });
        if (!netTapNode.has(netName)) {
          netTapNode.set(netName, { id: jId, handle: "bottom" });
        }
      } else {
        // Keep the main rail continuous. A parallel component is a drop
        // from a tee, never an intermediate stop along the rail.
        const branch = branches.get(m.nodeId);
        const main = branch && sorted.find(other => other.nodeId === branch.main.id);
        const right = (m.pinHandle === "pin:n") !== !!circuit.layout?.[m.nodeId]?.flipX;
        if (main && !m.isGroup && !main.isGroup && !circuit.layout?.[m.nodeId]?.rot &&
            !circuit.layout?.[main.nodeId]?.rot &&
            right === ((main.pinHandle === "pin:n") !== !!circuit.layout?.[main.nodeId]?.flipX) &&
            p.x === nodePosOf(main.nodeId).x && p.y + HORIZ_CENTER_OFFSET > railY) {
          const x = p.x + (right ? HORIZ_W + 32 : -32);
          let tap = branchTaps.get(x);
          if (!tap) {
            tap = `__junc_${netName}_${members.length + branchTaps.size}`;
            branchTaps.set(x, tap);
            nodes.push({ id: tap, type: "junction", draggable: false, selectable: false,
              position: { x: x - JUNC_SIZE / 2, y: railY - JUNC_SIZE / 2 },
              data: { netName, isBode: isBodeNode, isProbed: isNetProbed } });
            busAnchors.push({ nodeId: tap, leftHandle: "left", rightHandle: "right", x });
          }
          const eid = `net-${netName}-branch-${main.nodeId}-${m.nodeId}`;
          const selected = selectedEdgeId === eid;
          const {stroke, strokeWidth} = makeNetEdgeStyle(netName, selected);
          addEdge({ id: eid, source: tap, sourceHandle: "bottom", target: m.nodeId,
            targetHandle: m.pinHandle, type: "orthogonal", selected, interactionWidth: 22,
            data: { edgeKind: "net", netName, wireOffset: wireOffsetOf(eid), onWireOffsetChange },
            style: { stroke, strokeWidth } });
          continue;
        }
        busAnchors.push({
          nodeId: m.nodeId,
          leftHandle: m.pinHandle,
          rightHandle: m.pinHandle,
          x: p.x + HORIZ_W / 2,
        });
      }
    }

    const isSensedByControl = circuit.elements.some((e) => {
      if (!isControlElement(e)) return false;
      return getElementPins(e, gnd).signalInputs.includes(netName);
    });
    if (isSensedByControl && busAnchors.length > 0) {
      const railEnd = Math.max(...members.map(m =>
        canonicalPos(m.nodeId).x + (m.isVert ? VERT_CENTER_X : HORIZ_W / 2)
      ));
      // A left-facing terminal ends the rail. Extending past it would
      // route the sense wire across the component and onto the next net.
      const ordered = [...busAnchors].sort((a,b) => a.x - b.x);
      const end = ordered[ordered.length - 1];
      const last = sorted.find(m => m.nodeId === end.nodeId);
      const endsOnLeft = last && !last.isGroup &&
        (["pin:p", "pin:anode", "pin:p1"].includes(last.pinHandle) !== flipped(last.nodeId));
      const joints = ordered.filter(a => a.nodeId.startsWith("__junc_"));

      const rightJoint = joints.at(-1);
      // Prefer a clear vertical channel between consecutive rail anchors.
      // Include the shunt value label in its keep-out box.
      const gaps = ordered.slice(1).flatMap((anchor, i) => {
        const previous = ordered[i];
        const left = previous.x + (previous.nodeId.startsWith("__junc_") ? 0 : HORIZ_W / 2);
        const right = anchor.x - (anchor.nodeId.startsWith("__junc_") ? 0 : HORIZ_W / 2);
        const x = snapToGrid((left + right) / 2);
        if (right - left < 48 || obstacles.some(b => b.y + b.h > railY && b.y < controlTop &&
            x >= b.x - 8 && x <= b.x + b.w + 8)) return [];
        return [x];
      });
      const tapX = endsOnLeft && kitSources.has(end.nodeId) && !circuit.layout?.[end.nodeId]?.rot
        ? nodePosOf(end.nodeId).x - 40
        : endsOnLeft && rightJoint
        ? gaps.at(-1) ?? snapToGrid((rightJoint.x + nodePosOf(end.nodeId).x) / 2)
        : snapToGrid(railEnd + 128);
      const tapId = `__junc_${netName}_tap`;
      const tapPos = customPositions?.[tapId] ?? { x: tapX - JUNC_SIZE / 2, y: railY - JUNC_SIZE / 2 };
      nodes.push({
        id: tapId,
        type: "junction",
        position: tapPos,
        draggable: false,
        selectable: false,
        data: { netName, isBode: isBodeNode, isProbed: isNetProbed },
      });
      busAnchors.push({ nodeId: tapId, leftHandle: "left", rightHandle: "right", x: tapX });
      netTapNode.set(netName, { id: tapId, handle: "bottom" });
    }
    // A series device moved above/below its neighbour must remain a leaf
    // on this net. Passing the bus through its pin would draw two returns.
    busAnchors.sort((a, b) => a.x - b.x);
    const joint = busAnchors.find(a => a.nodeId.startsWith("__junc_"));
    if (joint && busAnchors.length === 3) {
      const series = busAnchors.filter(a => !a.nodeId.startsWith("__junc_"));
      if (series.length === 2 && Math.abs(series[0].x-series[1].x)<HORIZ_W) {
        const onRail = series.find(a => nodePosOf(a.nodeId).y + HORIZ_CENTER_OFFSET === railY);
        const offRail = series.find(a => nodePosOf(a.nodeId).y + HORIZ_CENTER_OFFSET !== railY);
        if (onRail && offRail) {
          const order = [onRail,joint,offRail];
          busAnchors.splice(0,3,...(joint.x >= onRail.x ? order : order.reverse()));
        }
      }
    }
    for (let i = 0; i < busAnchors.length - 1; i++) {
      const a = busAnchors[i];
      const b = busAnchors[i + 1];
      // The vertical side of an existing branch tee is also the shortest
      // path to a raised main component. Avoid a second, offset dogleg.
      const teeSide = (anchor: BusAnchor, other: BusAnchor, fallback: string) => {
        if (branchTaps.get(anchor.x) !== anchor.nodeId || other.nodeId.startsWith("__junc_")) return fallback;
        const dy = nodePosOf(other.nodeId).y + HORIZ_CENTER_OFFSET - railY;
        return dy < 0 ? "top" : dy > 0 ? "bottom" : fallback;
      };
      const eid = `net-${netName}-bus-${a.nodeId}-${b.nodeId}`;
      const isSel = selectedEdgeId === eid;
      const st = makeNetEdgeStyle(netName, isSel);
      addEdge({
        id: eid,
        source: a.nodeId,
        sourceHandle: teeSide(a, b, a.rightHandle),
        target: b.nodeId,
        targetHandle: teeSide(b, a, b.leftHandle),
        type: "orthogonal",
        selected: isSel,
        className: isSel ? "edge-selected" : undefined,
        label: i === 0 ? (st.isBodeNode ? `${netName} [BODE]` : netName) : undefined,
        data: { edgeKind: "net", netName, wireOffset: wireOffsetOf(eid), onWireOffsetChange },
        interactionWidth: 22,
        labelStyle: { fontSize: 10, fontWeight: 700, fill: st.stroke },
        labelBgStyle: { fill: "var(--bg)", fillOpacity: 0.94 },
        labelBgPadding: [4, 2],
        labelBgBorderRadius: 4,
        style: { stroke: st.stroke, strokeWidth: st.strokeWidth },
      });
    }
  }

  // Fallback node tap for single-member electrical nets (e.g. VREF feeding SUMERR directly)
  for (const [netName, members] of netMembers.entries()) {
    if (!netTapNode.has(netName) && members[0]) {
      const m = members[0];
      if (m.isVert) {
        const p = nodePosOf(m.nodeId);
        const cx = p.x + VERT_CENTER_X;
        // Align a dedicated reference source with the upper input it feeds.
        const consumer = circuit.elements.find(e => e.kind === "comparator" && e.inp === netName);
        const inputY = consumer && nodePosOf(consumer.id).y + HORIZ_CENTER_OFFSET - 8;
        const railY = inputY !== undefined && inputY === p.y - 8 ? inputY : snapToGrid(p.y) - 16;
        const jId = `__junc_${netName}_0`;
        nodes.push({
          id: jId,
          type: "junction",
          position: { x: cx - JUNC_SIZE / 2, y: railY - JUNC_SIZE / 2 },
          draggable: false,
          selectable: false,
          data: { netName, isBode: false, isProbed: probedExprs.has(`v(${netName})`) },
        });
        const eid = `net-${netName}-${jId}-${m.nodeId}`;
        addEdge({
          id: eid,
          source: jId,
          sourceHandle: "bottom",
          target: m.nodeId,
          targetHandle: m.pinHandle,
          type: "orthogonal",
          data: { edgeKind: "net", netName, wireOffset: wireOffsetOf(eid), onWireOffsetChange },
          style: { stroke: "var(--wire)", strokeWidth: 1.8 },
        });
        netTapNode.set(netName, { id: jId, handle: "right" });
      } else {
        netTapNode.set(netName, { id: m.nodeId, handle: m.pinHandle });
      }
    }
  }

  // Control & Logic Signal Edges with dedicated Central & Lower Track-Allocated Corridors (ZERO tangles!)
  const midTracks = new TrackAllocator();
  const lowTracks = new TrackAllocator();
  const placedNodes = new Map(nodes.map(n => [n.id, n]));
  // Corridor Y is derived from committed/auto layout, never from live drag positions,
  // so moving R1/L1 cannot shove unrelated gate/feedback wires.
  const committedBox = (id: string): RouteBox | undefined => {
    const auto = positions.get(id);
    const lay = circuit.layout?.[id];
    const x = typeof lay?.x === "number" ? lay.x : auto?.x;
    const y = typeof lay?.y === "number" ? lay.y : auto?.y;
    if (typeof x !== "number" || typeof y !== "number") return obstacles.find((b) => b.id === id);
    const live = obstacles.find((b) => b.id === id);
    return { id, x, y, w: live?.w ?? HORIZ_W, h: live?.h ?? HORIZ_H };
  };
  const localCorridorBase = (_srcId: string, _dstId: string, belowControl: boolean) => {
    if (!belowControl) {
      // Gate / current-sense wires stay in the gap between the power GND rail and the control row.
      return snapToGrid(RAIL_Y + VERT_H + 32);
    }
    const ctrlBottom = circuit.elements
      .filter((e) => isControlElement(e) && e.kind !== "ac_source" && e.kind !== "bode_probe")
      .reduce((m, e) => {
        const box = committedBox(e.id);
        return Math.max(m, box ? box.y + box.h : CTRL_Y + 80);
      }, CTRL_Y + 80);
    return snapToGrid(ctrlBottom + 24);
  };

  for (const el of circuit.elements) {
    const pins = getElementPins(el, gnd);
    const dstGrp = collapsedGroupByMember.get(el.id);
    pins.signalInputs.forEach((sig, sIdx) => {
      const currMatch = sig.match(/^i\((.+)\)$/);
      const isCurrSense = !!currMatch;
      const isElecFeedback = netMembers.has(sig);
      const rawSrc = isCurrSense
        ? { id: currMatch![1].trim(), handle: "pin:n" }
        : isElecFeedback
          ? netTapNode.get(sig)
          : producerOf.get(sig);
      if (!rawSrc || rawSrc.id === el.id) return;

      const srcGrp = collapsedGroupByMember.get(rawSrc.id);
      if (srcGrp && dstGrp && srcGrp.id === dstGrp.id) return; // internal to collapsed subcircuit

      const effSrcId = srcGrp ? srcGrp.id : rawSrc.id;
      const probeTee = paired.has(el.id) && sig === el.den && !dstGrp && !srcGrp &&
        rawSrc.id === `__junc_${sig}_tap` &&
        placedNodes.get(rawSrc.id)?.position.y === nodePosOf(el.id).y + HORIZ_CENTER_OFFSET - JUNC_SIZE/2;
      const effSrcHandle = srcGrp ? `port:${sig}` : probeTee ? "left" : rawSrc.handle;
      const effDstId = dstGrp ? dstGrp.id : el.id;

      const isGateDrive = el.kind === "pwl_switch";
      const isSigProbed = isCurrSense
        ? probedExprs.has(sig)
        : probedExprs.has(isElecFeedback ? `v(${sig})` : `s(${sig})`);
      const eid = `sig-${sig}-${effSrcId}-${effDstId}-${sIdx}`;
      const isSelected = selectedEdgeId === eid;

      let targetHandle: string | undefined;
      if (dstGrp) targetHandle = `port:${sig}`;
      else if (el.kind === "pwl_switch") targetHandle = "pin:control.signal";
      else if (el.kind === "comparator") targetHandle = sig === el.inn ? "pin:inn" : "pin:inp";
      else if (el.kind === "compensator") targetHandle = sig === el.vfb ? "pin:vfb" : "pin:vref";
      else if (el.kind === "sr_latch") targetHandle = sig === el.reset ? "pin:reset" : "pin:set";
      else if (el.kind === "bode_probe") targetHandle = sig === el.den ? "pin:den" : "pin:num";
      else if (Array.isArray(el.ins)) targetHandle = `pin:ins:${sIdx}`;
      else if ("in" in el) targetHandle = "pin:in";

      // Allocate dedicated non-overlapping horizontal corridor lane for cross-zone & backward feedback wires!
      // Synthetic tap IDs have no persisted element position.
      const sp = placedNodes.get(effSrcId)?.position ?? nodePosOf(effSrcId);
      const dp = nodePosOf(effDstId);
      const isBackward = dp.x < sp.x + (effSrcHandle.startsWith("pin:out") ? HORIZ_W + 16 : -16);
      let corridorY: number | undefined;
      const localProbe = paired.has(el.id) && !dstGrp && effSrcId.startsWith("__junc_") &&
        (targetHandle === "pin:num" ? sp.x < dp.x : sp.x > dp.x + HORIZ_W);
      if (localProbe) {
        // The two short sense wires approach opposite sides directly.
        corridorY = undefined;
      } else if (isGateDrive || isCurrSense) {
        const lane = midTracks.alloc(sp.x, dp.x, 16);
        const track = complementaryDrivers.has(effSrcId) && lane < 2 ? 1-lane : lane;
        corridorY = localCorridorBase(effSrcId, effDstId, false) + track * 16;
      } else if (isElecFeedback && isBackward && el.kind === "summer" &&
                 effSrcId.startsWith("__junc_") && dp.y > sp.y + 128) {
        // Enter the left pins from above the summer, clear of the parallel branch.
        const lane = midTracks.alloc(sp.x, dp.x, 16);
        corridorY = snapToGrid(dp.y - 32 - lane * 16);
      } else if (isElecFeedback && isBackward) {
        // Feedback from right-side output (e.g. vout) back to left-side compensator runs cleanly below control stage!
        const lane = lowTracks.alloc(sp.x, dp.x, 16);
        corridorY = localCorridorBase(effSrcId, effDstId, true) + lane * 16;
      } else if (isBackward && effSrcHandle.startsWith("pin:out")) {
        const lane = lowTracks.alloc(sp.x, dp.x, 16);
        corridorY = localCorridorBase(effSrcId, effDstId, true) + lane * 16;
      } else if (isBackward) {
        const lane = midTracks.alloc(sp.x, dp.x, 16);
        corridorY = localCorridorBase(effSrcId, effDstId, false) + lane * 16;
      }

      const color = isSelected
        ? "var(--accent)"
        : isCurrSense
          ? "var(--ch4)"
          : isSigProbed
            ? "var(--ch4)"
            : isGateDrive
              ? "var(--ch1)"
              : "var(--ch2)";

      addEdge({
        id: eid,
        source: effSrcId,
        sourceHandle: effSrcHandle,
        target: effDstId,
        targetHandle,
        type: "orthogonal",
        selected: isSelected,
        className: isSelected ? "edge-selected" : undefined,
        animated: isGateDrive || isSelected,
        label: localProbe ? undefined : sig,
        interactionWidth: 20,
        data: {
          edgeKind: isElecFeedback ? "net" : "signal",
          netName: sig,
          wireOffset: wireOffsetOf(eid),
          corridorY,
          sourceStub: isGateDrive && effSrcHandle==="pin:out_bar" ? 32 : undefined,
          onWireOffsetChange,
        },
        markerEnd: { type: MarkerType.ArrowClosed, width: 12, height: 12, color },
        labelStyle: { fontSize: 10, fontWeight: 700, fill: color },
        labelBgStyle: { fill: "var(--bg)", fillOpacity: 0.94 },
        labelBgPadding: [4, 2],
        labelBgBorderRadius: 4,
        style: {
          stroke: color,
          strokeWidth: isSelected ? 3.2 : isSigProbed ? 2.4 : 1.5,
          strokeDasharray: "5 3",
        },
      });
    });
  }

  // A detour or manual wire offset can add, move or remove vertical spans.
  // Derive jump arcs from routed spans, never from nominal rail drops.
  const endpoints = new Map(nodes.map(n => [n.id,n]));
  for (const edge of edges) {
    const src = endpoints.get(edge.source), dst = endpoints.get(edge.target);
    if (!src || !dst || !edge.data) continue;
    const a = pinWorldPos(src, edge.sourceHandle), b = pinWorldPos(dst, edge.targetHandle);
    const {pts} = computeOrthogonalWaypoints(a.x,a.y,b.x,b.y,a.side as Position,b.side as Position,
      src.id,dst.id,edge.data.wireOffset ?? 0,obstacles,edge.data.corridorY,edge.data.sourceStub);
    for (let i=1; i<pts.length; i++) {
      const u = pts[i-1], v = pts[i];
      if (u.x === v.x && u.y !== v.y) {
        verticalCrossings.push({x:u.x,y1:u.y,y2:v.y,net:edge.data.netName});
      }
    }
  }
  return { nodes, edges };
}

export function pinWorldPos(
  node: AnySchematicNode,
  handle: string | null | undefined
): { x: number; y: number; side: "left" | "right" | "top" | "bottom" } {
  const x = node.position.x;
  const y = node.position.y;
  if (node.type === "junction") {
    const cx = x + JUNC_SIZE / 2;
    const cy = y + JUNC_SIZE / 2;
    const side = String(handle ?? "bottom").replace(/-tgt$/, "");
    handle = side;
    if (side === "left") return { x: cx, y: cy, side: "left" };
    if (side === "right") return { x: cx, y: cy, side: "right" };
    if (side === "top") return { x: cx, y: cy, side: "top" };
    return { x: cx, y: cy, side: "bottom" };
  }
  const data = node.data as CircuitNodeData;
  handle = String(handle ?? "").replace(/-tgt$/, "") || handle;
  if (data.isVerticalGnd) {
    if (handle?.includes("control")) return { x, y: y + 32, side: "left" };
    return { x: x + VERT_CENTER_X, y, side: "top" };
  }
  if (data.flipX && !data.rot && (handle === "pin:p" || handle === "pin:n") &&
      ["inductor", "resistor", "capacitor", "pwl_switch", "ac_source"].includes(data.element.kind)) {
    const right = handle === "pin:p";
    return {x: right ? x + HORIZ_W : x, y: y + HORIZ_CENTER_OFFSET, side: right ? "right" : "left"};
  }
  if (handle === "pin:p1" || handle === "pin:p2") {
    const side = handle === "pin:p1" ? "left" : "right";
    return { x: side === "left" ? x : x + HORIZ_W, y: y + HORIZ_CENTER_OFFSET - 8, side };
  }
  if (handle === "pin:n1" || handle === "pin:n2") {
    const side = handle === "pin:n1" ? "left" : "right";
    return { x: side === "left" ? x : x + HORIZ_W, y: y + HORIZ_CENTER_OFFSET + 8, side };
  }
  if (
    handle === "pin:n" ||
    handle === "pin:cathode" ||
    handle === "pin:out" ||
    handle === "pin:den" ||
    handle === "pin:out_hi" ||
    handle === "pin:out_bar"
  ) {
    const dy = handle === "pin:out_bar" ? 8 :
      handle === "pin:out_hi" || (handle === "pin:out" && data.element.kind==="sr_latch" && data.element.out_bar) ? -8 : 0;
    return { x: x + HORIZ_W, y: y + HORIZ_CENTER_OFFSET + dy, side: "right" };
  }
  if (handle === "pin:out_lo") {
    return { x: x + HORIZ_W, y: y + HORIZ_CENTER_OFFSET + 8, side: "right" };
  }
  if (handle === "pin:control.signal") {
    return { x: x + HORIZ_W / 2, y: y + HORIZ_H, side: "bottom" };
  }
  if (
    handle?.startsWith("pin:ins:") ||
    handle === "pin:inp" ||
    handle === "pin:vref" ||
    handle === "pin:in" ||
    handle === "pin:set" ||
    handle === "pin:num" ||
    handle === "pin:p" ||
    handle === "pin:anode"
  ) {
    const idx = handle?.startsWith("pin:ins:") ? Number(handle.slice(8)) || 0 : 0;
    const twoPinLeft = handle === "pin:inp" || handle === "pin:vref" || handle === "pin:set";
    const dy = handle?.startsWith("pin:ins:") ? (idx === 0 ? -8 : 8) : twoPinLeft ? -8 : 0;
    return { x, y: y + HORIZ_CENTER_OFFSET + dy, side: "left" };
  }
  if (handle === "pin:inn" || handle === "pin:vfb" || handle === "pin:reset") {
    return { x, y: y + HORIZ_CENTER_OFFSET + 8, side: "left" };
  }
  return { x: x + HORIZ_W, y: y + HORIZ_CENTER_OFFSET, side: "right" };
}
