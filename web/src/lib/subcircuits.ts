import type { CircuitElement, CircuitIR, ElementLayout } from "../types";
import { getElementPins } from "./circuitLayout";

export interface SavedSubcircuitMacro {
  id: string;
  name: string;
  savedAt: number;
  elements: CircuitElement[];
  parameters: Record<string, number>;
  layout: Record<string, ElementLayout>;
  externalPorts: string[];
}

const STORAGE_KEY = "velopwl.subcircuit.library.v1";

export function listSubcircuitLibrary(): SavedSubcircuitMacro[] {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? parsed : [];
  } catch {
    return [];
  }
}

export function saveSubcircuitMacro(macro: SavedSubcircuitMacro): SavedSubcircuitMacro[] {
  const prev = listSubcircuitLibrary().filter((m) => m.id !== macro.id);
  const next = [macro, ...prev].slice(0, 30);
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(next));
  } catch {
    // ignore storage quota
  }
  return next;
}

export function deleteSubcircuitMacro(id: string): SavedSubcircuitMacro[] {
  const next = listSubcircuitLibrary().filter((m) => m.id !== id);
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(next));
  } catch {
    // ignore
  }
  return next;
}

/** Extract external boundary nets/signals connecting `memberIds` to the rest of `circuit`. */
export function computeSubcircuitBoundaryPorts(
  circuit: CircuitIR,
  memberIds: string[]
): Array<{ net: string; role: "elec" | "signal"; direction: "in" | "out" | "bi" }> {
  const gnd = circuit.ground || "gnd";
  const memSet = new Set(memberIds);
  const innerElec = new Set<string>();
  const outerElec = new Set<string>();
  const innerSigIn = new Set<string>();
  const innerSigOut = new Set<string>();
  const outerSig = new Set<string>();

  for (const el of circuit.elements) {
    const pins = getElementPins(el, gnd);
    if (memSet.has(el.id)) {
      for (const n of pins.elecNodes) if (n !== gnd) innerElec.add(n);
      for (const s of pins.signalInputs) innerSigIn.add(s);
      for (const s of pins.signalOutputs) innerSigOut.add(s);
    } else {
      for (const n of pins.elecNodes) if (n !== gnd) outerElec.add(n);
      for (const s of pins.signalInputs) outerSig.add(s);
      for (const s of pins.signalOutputs) outerSig.add(s);
    }
  }

  const ports: Array<{ net: string; role: "elec" | "signal"; direction: "in" | "out" | "bi" }> = [];
  const seen = new Set<string>();

  for (const n of innerElec) {
    if (outerElec.has(n) || outerSig.has(n)) {
      if (!seen.has(n)) {
        seen.add(n);
        ports.push({ net: n, role: "elec", direction: "bi" });
      }
    }
  }
  for (const s of innerSigIn) {
    if ((outerSig.has(s) || outerElec.has(s)) && !seen.has(s)) {
      seen.add(s);
      ports.push({ net: s, role: "signal", direction: "in" });
    }
  }
  for (const s of innerSigOut) {
    if ((outerSig.has(s) || outerElec.has(s)) && !seen.has(s)) {
      seen.add(s);
      ports.push({ net: s, role: "signal", direction: "out" });
    }
  }
  // Fallback if isolated group: expose first few inner nets so the macro always has pins
  if (ports.length === 0) {
    for (const n of Array.from(innerElec).slice(0, 4)) {
      ports.push({ net: n, role: "elec", direction: "bi" });
    }
  }
  return ports;
}

/** Package a SubcircuitGroup from `circuit` into a reusable library macro. */
export function buildMacroFromGroup(
  circuit: CircuitIR,
  name: string,
  memberIds: string[]
): SavedSubcircuitMacro {
  const memSet = new Set(memberIds);
  const elements = circuit.elements.filter((e) => memSet.has(e.id)).map((e) => structuredClone(e));
  const layout: Record<string, ElementLayout> = {};
  for (const id of memberIds) {
    if (circuit.layout?.[id]) layout[id] = { ...circuit.layout[id] };
  }
  const ports = computeSubcircuitBoundaryPorts(circuit, memberIds).map((p) => p.net);
  // Capture only $Param references used inside the group
  const parameters: Record<string, number> = {};
  const scan = (v: unknown) => {
    if (typeof v === "string" && v.startsWith("$")) {
      const k = v.slice(1);
      if (typeof circuit.parameters?.[k] === "number") parameters[k] = circuit.parameters[k];
    } else if (v && typeof v === "object") {
      for (const val of Object.values(v as Record<string, unknown>)) scan(val);
    }
  };
  scan(elements);
  return {
    id: `macro-${Date.now()}`,
    name: name.trim() || "Subcircuit",
    savedAt: Date.now(),
    elements,
    parameters,
    layout,
    externalPorts: ports,
  };
}
