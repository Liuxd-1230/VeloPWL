import type { CircuitIR } from "../types";

/** Representative closed-loop wizard topologies used by schematic lint (Buck / Boost / Flyback). */
export const WIZARD_BUCK: CircuitIR = {
  schemaVersion: "0.1.0",
  meta: { name: "Wizard Buck 24V→5V", description: "Design wizard Buck topology" },
  parameters: { Vin: 24, Vref: 5, Fsw: 200000, L: 22e-6, C: 100e-6, Rload: 1.67, Resr: 0.02 },
  nodes: ["gnd", "vin", "sw", "vout", "vref"],
  ground: "gnd",
  signals: ["dctrl", "ramp", "gate"],
  elements: [
    { id: "V1", kind: "vsource", p: "vin", n: "gnd", waveform: { type: "dc", value: "$Vin" } },
    { id: "S1", kind: "pwl_switch", p: "vin", n: "sw", on: { r: 0.03 }, off: { r: 1e7 }, control: { type: "signal", signal: "gate", vth: 0.5 } },
    { id: "D1", kind: "diode", anode: "gnd", cathode: "sw", vf: 0.35, ron: 0.03, roff: 1e7 },
    { id: "L1", kind: "inductor", p: "sw", n: "vout", l: "$L", ic: 3 },
    { id: "C1", kind: "capacitor", p: "vout", n: "gnd", c: "$C", ic: 5, esr: "$Resr" },
    { id: "R1", kind: "resistor", p: "vout", n: "gnd", r: "$Rload" },
    { id: "VREF", kind: "vsource", p: "vref", n: "gnd", waveform: { type: "dc", value: "$Vref" } },
    { id: "COMP1", kind: "compensator", vref: "vref", vfb: "vout", out: "dctrl", comp_type: "type3", f_ugf: 8000, lo: 0.05, hi: 0.92, ic: 0.2 },
    { id: "RAMP", kind: "sawtooth", out: "ramp", freq: "$Fsw", amp: 1, offset: 0, phaseDeg: 0 },
    { id: "CMP1", kind: "comparator", inp: "dctrl", inn: "ramp", out: "gate", voh: 1, vol: 0, hyst: 0 },
  ],
  analyses: [],
};

export const WIZARD_BOOST: CircuitIR = {
  schemaVersion: "0.1.0",
  meta: { name: "Wizard Boost 12V→24V", description: "Design wizard Boost topology" },
  parameters: { Vin: 12, Vref: 2.5, Fsw: 200000, L: 33e-6, C: 68e-6, Rload: 12, Resr: 0.03 },
  nodes: ["gnd", "vin", "sw", "vout", "vref"],
  ground: "gnd",
  signals: ["dctrl", "ramp", "gate"],
  elements: [
    { id: "V1", kind: "vsource", p: "vin", n: "gnd", waveform: { type: "dc", value: "$Vin" } },
    { id: "L1", kind: "inductor", p: "vin", n: "sw", l: "$L", ic: 4 },
    { id: "S1", kind: "pwl_switch", p: "sw", n: "gnd", on: { r: 0.03 }, off: { r: 1e7 }, control: { type: "signal", signal: "gate", vth: 0.5 } },
    { id: "D1", kind: "diode", anode: "sw", cathode: "vout", vf: 0.4, ron: 0.03, roff: 1e7 },
    { id: "C1", kind: "capacitor", p: "vout", n: "gnd", c: "$C", ic: 24, esr: "$Resr" },
    { id: "R1", kind: "resistor", p: "vout", n: "gnd", r: "$Rload" },
    { id: "VREF", kind: "vsource", p: "vref", n: "gnd", waveform: { type: "dc", value: "$Vref" } },
    { id: "COMP1", kind: "compensator", vref: "vref", vfb: "vout", out: "dctrl", comp_type: "type2", f_ugf: 4000, lo: 0.05, hi: 0.85, ic: 0.5 },
    { id: "RAMP", kind: "sawtooth", out: "ramp", freq: "$Fsw", amp: 1, offset: 0, phaseDeg: 0 },
    { id: "CMP1", kind: "comparator", inp: "dctrl", inn: "ramp", out: "gate", voh: 1, vol: 0, hyst: 0 },
  ],
  analyses: [],
};

export const WIZARD_FLYBACK: CircuitIR = {
  schemaVersion: "0.1.0",
  meta: { name: "Wizard Flyback 48V→12V", description: "Design wizard Flyback topology" },
  parameters: { Vin: 48, Fsw: 150000, Lm: 200e-6, C: 220e-6, Rload: 6, Resr: 0.04 },
  nodes: ["gnd", "vin", "sw", "sec", "vout"],
  ground: "gnd",
  signals: [],
  elements: [
    { id: "V1", kind: "vsource", p: "vin", n: "gnd", waveform: { type: "dc", value: "$Vin" } },
    { id: "TX1", kind: "transformer", p1: "vin", n1: "sw", p2: "sec", n2: "gnd", n_ratio: 0.25, lm: "$Lm" },
    { id: "S1", kind: "pwl_switch", p: "sw", n: "gnd", on: { r: 0.08 }, off: { r: 1e7 }, control: { type: "clock", freq: "$Fsw", duty: 0.4, phaseDeg: 0 } },
    { id: "D1", kind: "diode", anode: "sec", cathode: "vout", vf: 0.4, ron: 0.03, roff: 1e7 },
    { id: "C1", kind: "capacitor", p: "vout", n: "gnd", c: "$C", ic: 12, esr: "$Resr" },
    { id: "R1", kind: "resistor", p: "vout", n: "gnd", r: "$Rload" },
  ],
  analyses: [],
};
