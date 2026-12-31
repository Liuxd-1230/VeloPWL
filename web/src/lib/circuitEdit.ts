import type { CircuitElement, CircuitIR } from "../types";

export interface PortDef {
  id: string; // e.g. "p", "n", "cp", "cn", "inp", "inn", "out", "ins:0", "set", "reset"
  label: string;
  side: "left" | "right" | "top" | "bottom";
  role: "elec" | "signal";
  polarity?: "+" | "-" | "A" | "K" | "out" | "in";
}

export interface DeviceSchemaEntry {
  kind: string;
  label: string;
  prefix: string;
  group: "power" | "control" | "logic" | "port";
  description: string;
}

export const LOGIC_KINDS = new Set(["and", "or", "nand", "nor", "xor", "not", "sr_latch", "deadtime"]);
export const MULTI_INPUT_LOGIC_KINDS = new Set(["and", "or", "nand", "nor", "xor"]);

/**
 * Extensible device registry driving palette, pin handles, creation templates, and inspector.
 */
export const DEVICE_REGISTRY: DeviceSchemaEntry[] = [
  { kind: "resistor", label: "电阻 R", prefix: "R", group: "power", description: "线性电阻 (p+ → n-)" },
  { kind: "capacitor", label: "电容 C", prefix: "C", group: "power", description: "电容 (p+ → n-, 含 ESR/ESL)" },
  { kind: "inductor", label: "电感 L", prefix: "L", group: "power", description: "电感 (p+ → n-, 含 DCR)" },
  { kind: "diode", label: "二极管 D", prefix: "D", group: "power", description: "PWL 开关二极管 (A+ → K-)" },
  { kind: "pwl_switch", label: "开关 S", prefix: "S", group: "power", description: "二态 PWL 开关 (Clock/Signal)" },
  { kind: "vsource", label: "电压源 V", prefix: "V", group: "power", description: "DC / Pulse / PWL / Sin 电压源" },
  { kind: "isource", label: "电流源 I", prefix: "I", group: "power", description: "DC / Pulse / PWL / Sin 电流源" },
  { kind: "vcvs", label: "压控源 E", prefix: "E", group: "power", description: "4 端口压控电压源 (cp+/cn- → p+/n-)" },
  { kind: "vccs", label: "跨导源 G", prefix: "G", group: "power", description: "4 端口压控电流源 (cp+/cn- → p+/n-)" },
  { kind: "transformer", label: "变压器 TX", prefix: "TX", group: "power", description: "4 端口耦合隔离变压器 (p1/n1 : p2/n2, 含 Lm/N/DCR/Lk)" },
  { kind: "sawtooth", label: "锯齿波", prefix: "RAMP", group: "control", description: "PWM 周期载波源" },
  { kind: "summer", label: "加减器 Σ", prefix: "SUM", group: "control", description: "多输入加权加减器 (支持正负比例)" },
  { kind: "gain", label: "比例 K", prefix: "GAIN", group: "control", description: "正负比例增益模块" },
  { kind: "integrator", label: "积分器 ∫", prefix: "INT", group: "control", description: "连续积分器 (k/s)" },
  { kind: "limiter", label: "限幅器", prefix: "LIM", group: "control", description: "上下限饱和限幅" },
  { kind: "comparator", label: "比较器", prefix: "CMP", group: "control", description: "双输入带迟滞比较器 (inp+ / inn-)" },
  { kind: "compensator", label: "补偿器 COMP", prefix: "COMP", group: "control", description: "一体化 I/II/III 型误差补偿器 (vref+ / vfb- → out)" },
  { kind: "and", label: "AND 与门", prefix: "UAND", group: "logic", description: "多输入逻辑与门" },
  { kind: "or", label: "OR 或门", prefix: "UOR", group: "logic", description: "多输入逻辑或门" },
  { kind: "not", label: "NOT 非门", prefix: "UNOT", group: "logic", description: "逻辑反相器" },
  { kind: "nand", label: "NAND 与非", prefix: "UNAND", group: "logic", description: "多输入逻辑与非门" },
  { kind: "nor", label: "NOR 或非", prefix: "UNOR", group: "logic", description: "多输入逻辑或非门" },
  { kind: "xor", label: "XOR 异或", prefix: "UXOR", group: "logic", description: "多输入逻辑异或门" },
  { kind: "sr_latch", label: "SR 锁存", prefix: "USR", group: "logic", description: "复位优先 PWM SR 触发器 (S/R → Q/Q̄)" },
  { kind: "deadtime", label: "死区驱动 DT", prefix: "DT", group: "logic", description: "非交叠互补死区发生器 (in → H / L)" },
  { kind: "net_label", label: "网络标号", prefix: "LBL", group: "port", description: "同名网络无线互联标签（消除跨屏飞线）" },
  { kind: "ac_source", label: "AC 扰动源", prefix: "VAC", group: "port", description: "SIMPLIS 风格交流小信号注入源（DC/瞬态 0V 短路或 0A 开路，AC 扫频注入）" },
  { kind: "bode_probe", label: "Bode 探针", prefix: "BP", group: "port", description: "双端 Middlebrook 环路增益探针 T(s) = -V(num)/V(den)，零电气负载" },
  { kind: "port_vcc", label: "电源端口 VCC", prefix: "VCC", group: "port", description: "全局电源网络端口标号" },
  { kind: "port_in", label: "输入端口 IN", prefix: "PIN", group: "port", description: "信号/电气输入端口旗帜" },
  { kind: "port_out", label: "输出端口 OUT", prefix: "POUT", group: "port", description: "信号/电气输出端口旗帜" },
];

export const PALETTE_ITEMS = DEVICE_REGISTRY;

/** True when a 2-terminal electrical element has exactly one terminal tied to ground (vertical shunt). */
export function isShuntToGround(el: CircuitElement, ground = "gnd"): boolean {
  if (el.kind === "diode") {
    const aG = el.anode === ground;
    const kG = el.cathode === ground;
    return aG !== kG;
  }
  if (
    el.kind === "resistor" ||
    el.kind === "capacitor" ||
    el.kind === "inductor" ||
    el.kind === "vsource" ||
    el.kind === "isource" ||
    el.kind === "ac_source" ||
    el.kind === "pwl_switch"
  ) {
    const pG = el.p === ground;
    const nG = el.n === ground;
    return pG !== nG;
  }
  return false;
}

/** Return the non-ground electrical pin key for a shunt-to-ground element. */
export function getShuntTopPin(el: CircuitElement, ground = "gnd"): { pin: string; net: string; label: string } | null {
  if (!isShuntToGround(el, ground)) return null;
  if (el.kind === "diode") {
    return el.anode === ground
      ? { pin: "cathode", net: String(el.cathode), label: "K" }
      : { pin: "anode", net: String(el.anode), label: "A" };
  }
  return el.n === ground
    ? { pin: "p", net: String(el.p), label: "+" }
    : { pin: "n", net: String(el.n), label: "−" };
}

/** Return exact multi-port handle layout for any element (supports vertical-GND, 2/3/4/N-port devices). */
export function getDevicePorts(el: CircuitElement, ground = "gnd"): PortDef[] {
  if (isShuntToGround(el, ground)) {
    const top = getShuntTopPin(el, ground)!;
    const ports: PortDef[] = [
      { id: top.pin, label: top.label, side: "top", role: "elec", polarity: top.pin === "p" ? "+" : top.pin === "n" ? "-" : undefined },
    ];
    if (el.kind === "pwl_switch") {
      ports.push({ id: "control.signal", label: "G", side: "left", role: "signal", polarity: "in" });
    }
    return ports;
  }

  switch (el.kind) {
    case "diode":
      return [
        { id: "anode", label: "A", side: "left", role: "elec", polarity: "A" },
        { id: "cathode", label: "K", side: "right", role: "elec", polarity: "K" },
      ];
    case "vcvs":
    case "vccs":
      return [
        { id: "cp", label: "cp+", side: "left", role: "elec", polarity: "+" },
        { id: "cn", label: "cn−", side: "left", role: "elec", polarity: "-" },
        { id: "p", label: "p+", side: "right", role: "elec", polarity: "+" },
        { id: "n", label: "n−", side: "right", role: "elec", polarity: "-" },
      ];
    case "transformer":
      return [
        { id: "p1", label: "•1", side: "left", role: "elec", polarity: "+" },
        { id: "n1", label: "1−", side: "left", role: "elec", polarity: "-" },
        { id: "p2", label: "•2", side: "right", role: "elec", polarity: "+" },
        { id: "n2", label: "2−", side: "right", role: "elec", polarity: "-" },
      ];
    case "comparator":
      return [
        { id: "inp", label: "+", side: "left", role: "signal", polarity: "+" },
        { id: "inn", label: "−", side: "left", role: "signal", polarity: "-" },
        { id: "out", label: "", side: "right", role: "signal", polarity: "out" },
      ];
    case "compensator":
      return [
        { id: "vref", label: "+", side: "left", role: "signal", polarity: "+" },
        { id: "vfb", label: "−", side: "left", role: "signal", polarity: "-" },
        { id: "out", label: "", side: "right", role: "signal", polarity: "out" },
      ];
    case "summer": {
      const ins: string[] = Array.isArray(el.ins) ? el.ins : ["in1", "in2"];
      const weights: number[] = Array.isArray(el.weights) ? el.weights : [];
      const ports: PortDef[] = ins.map((_, idx) => {
        const w = weights[idx] ?? 1;
        const sign = w < 0 ? "−" : "+";
        const tag = Math.abs(w) === 1 ? sign : `${sign}${Math.abs(w)}`;
        return {
          id: `ins:${idx}`,
          label: tag,
          side: "left",
          role: "signal",
          polarity: w < 0 ? "-" : "+",
        };
      });
      ports.push({ id: "out", label: "", side: "right", role: "signal", polarity: "out" });
      return ports;
    }
    case "and":
    case "or":
    case "nand":
    case "nor":
    case "xor": {
      const ins: string[] = Array.isArray(el.ins) ? el.ins : ["a", "b"];
      const ports: PortDef[] = ins.map((_, idx) => ({
        id: `ins:${idx}`,
        label: String.fromCharCode(65 + (idx % 26)),
        side: "left",
        role: "signal",
        polarity: "in",
      }));
      ports.push({ id: "out", label: "Y", side: "right", role: "signal", polarity: "out" });
      return ports;
    }
    case "not":
      return [
        { id: "in", label: "A", side: "left", role: "signal", polarity: "in" },
        { id: "out", label: "Y", side: "right", role: "signal", polarity: "out" },
      ];
    case "sr_latch": {
      const ports: PortDef[] = [
        { id: "set", label: "S", side: "left", role: "signal", polarity: "+" },
        { id: "reset", label: "R", side: "left", role: "signal", polarity: "-" },
        { id: "out", label: "Q", side: "right", role: "signal", polarity: "out" },
      ];
      if (el.out_bar) {
        ports.push({ id: "out_bar", label: "Q̄", side: "right", role: "signal", polarity: "out" });
      }
      return ports;
    }
    case "deadtime":
      return [
        { id: "in", label: "PWM", side: "left", role: "signal", polarity: "in" },
        { id: "out_hi", label: "H", side: "right", role: "signal", polarity: "out" },
        { id: "out_lo", label: "L", side: "right", role: "signal", polarity: "out" },
      ];
    case "sawtooth":
      return [{ id: "out", label: "", side: "right", role: "signal", polarity: "out" }];
    case "gain":
    case "integrator":
    case "limiter":
      return [
        { id: "in", label: "", side: "left", role: "signal", polarity: "in" },
        { id: "out", label: "", side: "right", role: "signal", polarity: "out" },
      ];
    case "pwl_switch":
      return [
        { id: "p", label: "+", side: "left", role: "elec", polarity: "+" },
        { id: "n", label: "−", side: "right", role: "elec", polarity: "-" },
        { id: "control.signal", label: "G", side: "bottom", role: "signal", polarity: "in" },
      ];
    case "bode_probe":
      return [
        { id: "num", label: "A", side: "left", role: "signal", polarity: "+" },
        { id: "den", label: "B", side: "right", role: "signal", polarity: "-" },
      ];
    case "net_label":
      return [{ id: "net", label: "", side: el.role === "out" ? "left" : "right", role: "elec" }];
    default:
      return [
        { id: "p", label: "+", side: "left", role: "elec", polarity: "+" },
        { id: "n", label: "−", side: "right", role: "elec", polarity: "-" },
      ];
  }
}

function nextUniqueId(circuit: CircuitIR, prefix: string): string {
  const used = new Set(circuit.elements.map((e) => e.id));
  let idx = 1;
  while (used.has(`${prefix}${idx}`)) idx++;
  return `${prefix}${idx}`;
}

function nextUniqueNet(circuit: CircuitIR, base: string): string {
  const used = new Set([...(circuit.signals ?? []), ...circuit.nodes]);
  if (!used.has(base)) return base;
  let idx = 1;
  while (used.has(`${base}_${idx}`)) idx++;
  return `${base}_${idx}`;
}

export function pruneUnusedNets(circuit: CircuitIR): CircuitIR {
  const gnd = circuit.ground || "gnd";
  const usedNodes = new Set<string>([gnd]);
  const usedSignals = new Set<string>();
  for (const e of circuit.elements) {
    for (const k of ["p", "n", "anode", "cathode", "cp", "cn", "p1", "n1", "p2", "n2", "net"]) {
      if (typeof e[k] === "string" && e[k]) usedNodes.add(e[k]);
    }
    for (const k of ["out", "out_bar", "out_hi", "out_lo", "in", "inp", "inn", "vref", "vfb", "set", "reset", "num", "den"]) {
      if (typeof e[k] === "string" && e[k]) usedSignals.add(e[k]);
    }
    if (Array.isArray(e.ins)) {
      for (const s of e.ins) if (typeof s === "string") usedSignals.add(s);
    }
    if (e.control?.type === "signal" && e.control.signal) {
      usedSignals.add(e.control.signal);
    }
  }
  const nodes = Array.from(usedNodes);
  const nodeSet = new Set(nodes);
  const signals = Array.from(usedSignals).filter(
    (s) => !nodeSet.has(s) && !(s.startsWith("i(") && s.endsWith(")"))
  );
  return { ...circuit, nodes, signals };
}

export function createBlankSchematic(name = "new-schematic"): CircuitIR {
  return {
    schemaVersion: "0.1.0",
    meta: { name, description: "Blank schematic created in VeloPWL", tags: ["custom"] },
    parameters: { Vin: 12.0, Rload: 10.0 },
    nodes: ["gnd", "vin", "vout"],
    ground: "gnd",
    signals: [],
    elements: [
      { id: "V1", kind: "vsource", p: "vin", n: "gnd", waveform: { type: "dc", value: "$Vin" } },
      { id: "R1", kind: "resistor", p: "vin", n: "vout", r: 1.0 },
      { id: "R2", kind: "resistor", p: "vout", n: "gnd", r: "$Rload" },
    ],
    analyses: [
      {
        id: "tran",
        kind: "transient",
        tEnd: 0.005,
        hInit: 1e-8,
        hMin: 1e-11,
        hMax: 1e-6,
        metricsWindowCycles: 4,
        probes: ["v(vout)", "v(vin)", "i(V1)"],
      },
    ],
  };
}

export function createTemplateSchematic(
  template: "blank" | "buck_ol" | "boost_ol",
  name?: string
): CircuitIR {
  if (template === "blank") return createBlankSchematic(name || "new-schematic");
  if (template === "boost_ol") {
    return {
      schemaVersion: "0.1.0",
      meta: { name: name || "new-boost", description: "12V->24V Boost template", tags: ["custom", "boost"] },
      parameters: { Vin: 12, D: 0.5, fsw: 200000, L: 100e-6, Rdcr: 0.02, C: 100e-6, Resr: 0.05, Rload: 20 },
      nodes: ["gnd", "vin", "sw", "vout"],
      ground: "gnd",
      signals: [],
      elements: [
        { id: "V1", kind: "vsource", p: "vin", n: "gnd", waveform: { type: "dc", value: "$Vin" } },
        { id: "L1", kind: "inductor", p: "vin", n: "sw", l: "$L", ic: 0, dcr: "$Rdcr" },
        {
          id: "S1",
          kind: "pwl_switch",
          p: "sw",
          n: "gnd",
          on: { r: 0.04 },
          off: { r: 1e7 },
          control: { type: "clock", freq: "$fsw", duty: "$D", phaseDeg: 0 },
        },
        { id: "D1", kind: "diode", anode: "sw", cathode: "vout", vf: 0.35, ron: 0.03, roff: 1e8 },
        { id: "C1", kind: "capacitor", p: "vout", n: "gnd", c: "$C", ic: 0, esr: "$Resr" },
        { id: "R1", kind: "resistor", p: "vout", n: "gnd", r: "$Rload" },
      ],
      analyses: [
        { id: "tran", kind: "transient", tEnd: 0.025, hInit: 1e-9, hMin: 1e-12, hMax: 1e-7, metricsWindowCycles: 4, probes: ["v(vout)", "i(L1)", "v(sw)"] },
      ],
    };
  }
  return {
    schemaVersion: "0.1.0",
    meta: { name: name || "new-buck", description: "12V->5V Buck template", tags: ["custom", "buck"] },
    parameters: { Vin: 12, D: 0.42, fsw: 200000, L: 47e-6, Rdcr: 0.02, C: 220e-6, Resr: 0.05, Rload: 5 },
    nodes: ["gnd", "vin", "sw", "vout"],
    ground: "gnd",
    signals: [],
    elements: [
      { id: "V1", kind: "vsource", p: "vin", n: "gnd", waveform: { type: "dc", value: "$Vin" } },
      {
        id: "S1",
        kind: "pwl_switch",
        p: "vin",
        n: "sw",
        on: { r: 0.05 },
        off: { r: 1e7 },
        control: { type: "clock", freq: "$fsw", duty: "$D", phaseDeg: 0 },
      },
      { id: "D1", kind: "diode", anode: "gnd", cathode: "sw", vf: 0.3, ron: 0.02, roff: 1e8 },
      { id: "L1", kind: "inductor", p: "sw", n: "vout", l: "$L", ic: 0, dcr: "$Rdcr" },
      { id: "C1", kind: "capacitor", p: "vout", n: "gnd", c: "$C", ic: 0, esr: "$Resr" },
      { id: "R1", kind: "resistor", p: "vout", n: "gnd", r: "$Rload" },
    ],
    analyses: [
      { id: "tran", kind: "transient", tEnd: 0.015, hInit: 1e-9, hMin: 1e-12, hMax: 1e-7, metricsWindowCycles: 4, probes: ["v(vout)", "i(L1)", "v(sw)"] },
    ],
  };
}

export function createElementInCircuit(
  circuit: CircuitIR,
  kind: string
): { circuit: CircuitIR; newId: string } {
  const item = DEVICE_REGISTRY.find((p) => p.kind === kind);
  const id = nextUniqueId(circuit, item?.prefix ?? "X");
  const gnd = circuit.ground || "gnd";

  const nodes = new Set(circuit.nodes);
  const signals = new Set(circuit.signals ?? []);
  nodes.add(gnd);

  const pFree = nextUniqueNet(circuit, `${id.toLowerCase()}_p`);
  const nFree = nextUniqueNet({ ...circuit, nodes: [...nodes, pFree] }, `${id.toLowerCase()}_n`);

  let el: CircuitElement;
  switch (kind) {
    case "resistor":
      nodes.add(pFree);
      nodes.add(nFree);
      el = { id, kind: "resistor", p: pFree, n: nFree, r: 10.0 };
      break;
    case "capacitor":
      nodes.add(pFree);
      nodes.add(nFree);
      el = { id, kind: "capacitor", p: pFree, n: nFree, c: 1e-5, ic: 0.0, esr: 0.05 };
      break;
    case "inductor":
      nodes.add(pFree);
      nodes.add(nFree);
      el = { id, kind: "inductor", p: pFree, n: nFree, l: 4.7e-5, ic: 0.0, dcr: 0.02 };
      break;
    case "diode":
      nodes.add(pFree);
      nodes.add(nFree);
      el = { id, kind: "diode", anode: pFree, cathode: nFree, vf: 0.3, ron: 0.02, roff: 1e8 };
      break;
    case "pwl_switch":
      nodes.add(pFree);
      nodes.add(nFree);
      el = {
        id,
        kind: "pwl_switch",
        p: pFree,
        n: nFree,
        on: { r: 0.05 },
        off: { r: 1e7 },
        control: { type: "clock", freq: 200000, duty: 0.5, phaseDeg: 0 },
      };
      break;
    case "vsource":
      nodes.add(pFree);
      el = { id, kind: "vsource", p: pFree, n: gnd, waveform: { type: "dc", value: 5.0 } };
      break;
    case "isource":
      nodes.add(pFree);
      el = { id, kind: "isource", p: pFree, n: gnd, waveform: { type: "dc", value: 0.5 } };
      break;
    case "vcvs": {
      const cp = nextUniqueNet({ ...circuit, nodes: [...nodes, pFree, nFree] }, `${id.toLowerCase()}_cp`);
      nodes.add(cp);
      nodes.add(pFree);
      nodes.add(nFree);
      el = { id, kind: "vcvs", cp, cn: gnd, p: pFree, n: nFree, gain: 1.0 };
      break;
    }
    case "vccs": {
      const cp = nextUniqueNet({ ...circuit, nodes: [...nodes, pFree, nFree] }, `${id.toLowerCase()}_cp`);
      nodes.add(cp);
      nodes.add(pFree);
      nodes.add(nFree);
      el = { id, kind: "vccs", cp, cn: gnd, p: pFree, n: nFree, gain: 0.1 };
      break;
    }
    case "transformer": {
      const p2 = nextUniqueNet({ ...circuit, nodes: [...nodes, pFree, nFree] }, `${id.toLowerCase()}_s`);
      nodes.add(pFree);
      nodes.add(nFree);
      nodes.add(p2);
      el = { id, kind: "transformer", p1: pFree, n1: nFree, p2: gnd, n2: p2, n_ratio: 0.25, lm: 250e-6, dcr: 0.04, ic: 0.0 };
      break;
    }
    case "sawtooth": {
      const out = nextUniqueNet(circuit, `${id.toLowerCase()}_out`);
      signals.add(out);
      el = { id, kind: "sawtooth", out, freq: 200000, amp: 1.0, offset: 0.0, phaseDeg: 0.0 };
      break;
    }
    case "summer": {
      const in1 = nextUniqueNet(circuit, `${id.toLowerCase()}_in1`);
      const in2 = nextUniqueNet({ ...circuit, signals: [...signals, in1] }, `${id.toLowerCase()}_in2`);
      const out = nextUniqueNet({ ...circuit, signals: [...signals, in1, in2] }, `${id.toLowerCase()}_out`);
      signals.add(in1);
      signals.add(in2);
      signals.add(out);
      el = { id, kind: "summer", out, ins: [in1, in2], weights: [1.0, -1.0] };
      break;
    }
    case "gain": {
      const inp = nextUniqueNet(circuit, `${id.toLowerCase()}_in`);
      const out = nextUniqueNet({ ...circuit, signals: [...signals, inp] }, `${id.toLowerCase()}_out`);
      signals.add(inp);
      signals.add(out);
      el = { id, kind: "gain", out, in: inp, k: 1.0 };
      break;
    }
    case "integrator": {
      const inp = nextUniqueNet(circuit, `${id.toLowerCase()}_in`);
      const out = nextUniqueNet({ ...circuit, signals: [...signals, inp] }, `${id.toLowerCase()}_out`);
      signals.add(inp);
      signals.add(out);
      el = { id, kind: "integrator", out, in: inp, k: 100.0, ic: 0.0 };
      break;
    }
    case "limiter": {
      const inp = nextUniqueNet(circuit, `${id.toLowerCase()}_in`);
      const out = nextUniqueNet({ ...circuit, signals: [...signals, inp] }, `${id.toLowerCase()}_out`);
      signals.add(inp);
      signals.add(out);
      el = { id, kind: "limiter", out, in: inp, lo: 0.05, hi: 0.9 };
      break;
    }
    case "comparator": {
      const inp = nextUniqueNet(circuit, `${id.toLowerCase()}_p`);
      const inn = nextUniqueNet({ ...circuit, signals: [...signals, inp] }, `${id.toLowerCase()}_n`);
      const out = nextUniqueNet({ ...circuit, signals: [...signals, inp, inn] }, `${id.toLowerCase()}_out`);
      signals.add(inp);
      signals.add(inn);
      signals.add(out);
      el = { id, kind: "comparator", out, inp, inn, voh: 1.0, vol: 0.0, hyst: 0.0 };
      break;
    }
    case "compensator": {
      const out = nextUniqueNet(circuit, `${id.toLowerCase()}_out`);
      signals.add(out);
      const vref = nodes.has("vref") ? "vref" : nextUniqueNet(circuit, `${id.toLowerCase()}_ref`);
      const vfb = nodes.has("vout") ? "vout" : nextUniqueNet({ ...circuit, signals: [...signals, out, vref] }, `${id.toLowerCase()}_fb`);
      if (!nodes.has(vref)) signals.add(vref);
      if (!nodes.has(vfb)) signals.add(vfb);
      el = {
        id,
        kind: "compensator",
        comp_type: "type3",
        vref,
        vfb,
        out,
        f_ugf: 1200,
        f_z1: 1800,
        f_p1: 70000,
        f_z2: 2500,
        f_p2: 90000,
        lo: 0.05,
        hi: 0.9,
        ic: 0.42,
        r1_ref: 10000,
      };
      break;
    }
    case "and":
    case "or":
    case "nand":
    case "nor":
    case "xor": {
      const a = nextUniqueNet(circuit, `${id.toLowerCase()}_a`);
      const b = nextUniqueNet({ ...circuit, signals: [...signals, a] }, `${id.toLowerCase()}_b`);
      const out = nextUniqueNet({ ...circuit, signals: [...signals, a, b] }, `${id.toLowerCase()}_y`);
      signals.add(a);
      signals.add(b);
      signals.add(out);
      el = { id, kind, out, ins: [a, b], vth: 0.5, voh: 1.0, vol: 0.0 };
      break;
    }
    case "not": {
      const inp = nextUniqueNet(circuit, `${id.toLowerCase()}_a`);
      const out = nextUniqueNet({ ...circuit, signals: [...signals, inp] }, `${id.toLowerCase()}_y`);
      signals.add(inp);
      signals.add(out);
      el = { id, kind: "not", out, in: inp, vth: 0.5, voh: 1.0, vol: 0.0 };
      break;
    }
    case "sr_latch": {
      const s = nextUniqueNet(circuit, `${id.toLowerCase()}_s`);
      const r = nextUniqueNet({ ...circuit, signals: [...signals, s] }, `${id.toLowerCase()}_r`);
      const q = nextUniqueNet({ ...circuit, signals: [...signals, s, r] }, `${id.toLowerCase()}_q`);
      const qb = nextUniqueNet({ ...circuit, signals: [...signals, s, r, q] }, `${id.toLowerCase()}_qb`);
      signals.add(s);
      signals.add(r);
      signals.add(q);
      signals.add(qb);
      el = { id, kind: "sr_latch", out: q, out_bar: qb, set: s, reset: r, vth: 0.5, voh: 1.0, vol: 0.0, init_high: false };
      break;
    }
    case "deadtime": {
      const inp = nextUniqueNet(circuit, `${id.toLowerCase()}_in`);
      const hi = nextUniqueNet({ ...circuit, signals: [...signals, inp] }, `${id.toLowerCase()}_hi`);
      const lo = nextUniqueNet({ ...circuit, signals: [...signals, inp, hi] }, `${id.toLowerCase()}_lo`);
      signals.add(inp);
      signals.add(hi);
      signals.add(lo);
      el = { id, kind: "deadtime", in: inp, out_hi: hi, out_lo: lo, t_dead: 80e-9, vth: 0.5, voh: 1.0, vol: 0.0 };
      break;
    }
    case "ac_source": {
      nodes.add(pFree);
      nodes.add(nFree);
      el = {
        id,
        kind: "ac_source",
        p: pFree,
        n: nFree,
        sourceType: "voltage",
        acMag: 1.0,
        acPhaseDeg: 0.0,
      };
      break;
    }
    case "bode_probe": {
      const numNet = nodes.has("vout") ? "vout" : pFree;
      const denNet = nodes.has("vfb") ? "vfb" : nFree;
      if (!nodes.has(numNet)) nodes.add(numNet);
      if (!nodes.has(denNet)) nodes.add(denNet);
      const firstAc = circuit.elements.find((e) => e.kind === "ac_source")?.id;
      el = {
        id,
        kind: "bode_probe",
        num: numNet,
        den: denNet,
        ...(firstAc ? { source: firstAc } : {}),
      };
      break;
    }
    case "net_label":
    case "port_vcc":
    case "port_in":
    case "port_out": {
      const role =
        kind === "port_vcc"
          ? "vcc"
          : kind === "port_in"
            ? "in"
            : kind === "port_out"
              ? "out"
              : "label";
      const defaultNet =
        role === "vcc"
          ? nodes.has("vin")
            ? "vin"
            : "vcc"
          : role === "out"
            ? nodes.has("vout")
              ? "vout"
              : "out"
            : nextUniqueNet(circuit, "net");
      if (!nodes.has(defaultNet) && !signals.has(defaultNet)) nodes.add(defaultNet);
      el = { id, kind: "net_label", net: defaultNet, role };
      break;
    }
    default:
      nodes.add(pFree);
      nodes.add(nFree);
      el = { id, kind: "resistor", p: pFree, n: nFree, r: 10.0 };
  }

  return {
    newId: id,
    circuit: {
      ...circuit,
      nodes: Array.from(nodes),
      signals: Array.from(signals),
      elements: [...circuit.elements, el],
    },
  };
}

export function renameElementId(circuit: CircuitIR, oldId: string, rawNewId: string): CircuitIR | null {
  const newId = rawNewId.trim();
  if (!newId || newId === oldId) return null;
  if (!circuit.elements.some(e => e.id === oldId) || newId.startsWith("__junc_") ||
      circuit.groups?.some(g => g.id === newId) || circuit.elements.some(e => e.id === newId)) return null;
  const elements = circuit.elements.map((e) => {
    const next: CircuitElement = e.id === oldId ? { ...e, id: newId } : { ...e };
    const renameSense = (v: string) => v === `i(${oldId})` ? `i(${newId})` : v;
    if (Array.isArray(next.ins)) next.ins = next.ins.map(renameSense);
    for (const k of ["in", "inp", "inn", "vref", "vfb", "set", "reset", "num", "den"]) {
      if (typeof next[k] === "string") next[k] = renameSense(next[k]);
    }
    if (next.kind === "bode_probe" && next.source === oldId) {
      next.source = newId;
    }
    return next;
  });
  const analyses = circuit.analyses.map((a) => {
    if (a.kind === "transient" && Array.isArray(a.probes)) {
      return {
        ...a,
        probes: a.probes.map((p: string) => (p === `i(${oldId})` ? `i(${newId})` : p)),
      };
    }
    return a;
  });
  const layout = { ...circuit.layout };
  if (Object.hasOwn(layout, oldId)) {
    layout[newId] = layout[oldId];
    delete layout[oldId];
  }
  const groups = circuit.groups?.map(g => ({
    ...g, members: g.members.map(id => id === oldId ? newId : id),
  }));
  const regions = circuit.regions?.map(r => ({
    ...r, members: r.members.map(id => id === oldId ? newId : id),
  }));
  return { ...circuit, elements, analyses, layout, groups, regions };
}

export function renameNetLabel(circuit: CircuitIR, oldNet: string, rawNewNet: string): CircuitIR | null {
  const newNet = rawNewNet.trim();
  if (!newNet || newNet === oldNet || oldNet === circuit.ground || /^i\(/i.test(oldNet) ||
      [circuit.ground, ...circuit.nodes, ...circuit.signals ?? []].includes(newNet)) return null;
  const elements = circuit.elements.map((el) => {
    const next = { ...el };
    for (const k of ["p", "n", "anode", "cathode", "cp", "cn", "p1", "n1", "p2", "n2", "out", "out_bar", "out_hi", "out_lo", "in", "inp", "inn", "vref", "vfb", "set", "reset", "net", "num", "den"]) {
      if (next[k] === oldNet) next[k] = newNet;
    }
    if (Array.isArray(next.ins)) {
      next.ins = next.ins.map((s: string) => (s === oldNet ? newNet : s));
    }
    if (next.control?.type === "signal" && next.control.signal === oldNet) {
      next.control = { ...next.control, signal: newNet };
    }
    return next;
  });
  const analyses = circuit.analyses.map((a) => {
    if (a.kind === "transient" && Array.isArray(a.probes)) {
      return {
        ...a,
        probes: a.probes.map((p: string) =>
          p === `v(${oldNet})` ? `v(${newNet})` : p === `s(${oldNet})` ? `s(${newNet})` : p
        ),
      };
    }
    return a;
  });
  return pruneUnusedNets({ ...circuit, elements, analyses });
}

export function deleteElementFromCircuit(circuit: CircuitIR, elId: string): CircuitIR {
  return deleteElementsFromCircuit(circuit, [elId]);
}

export function updateElementPin(
  circuit: CircuitIR,
  elId: string,
  field: string,
  newValue: string
): CircuitIR {
  const trimmed = newValue.trim();
  const target = circuit.elements.find(el => el.id === elId);
  if (!trimmed || !target || getPinValue(target, field) === trimmed) return circuit;
  const elements = circuit.elements.map((el) => {
    if (el.id !== elId) return el;
    if (field === "control.signal") {
      return { ...el, control: { type: "signal", signal: trimmed, vth: el.control?.vth ?? 0.5 } };
    }
    if (field.startsWith("ins:")) {
      const idx = Number(field.slice(4));
      const ins = Array.isArray(el.ins) ? [...el.ins] : [];
      if (idx >= 0 && idx < ins.length) ins[idx] = trimmed;
      return { ...el, ins };
    }
    return { ...el, [field]: trimmed };
  });
  return pruneUnusedNets({ ...circuit, elements });
}

export function groundElementPin(circuit: CircuitIR, elId: string): CircuitIR {
  const gnd = circuit.ground || "gnd";
  const el = circuit.elements.find((e) => e.id === elId);
  if (!el) return circuit;
  if (el.kind === "diode") return updateElementPin(circuit, elId, "anode", gnd);
  if ("n" in el) return updateElementPin(circuit, elId, "n", gnd);
  return circuit;
}

function getPinValue(el: CircuitElement, pin: string): string | null {
  if (pin === "control.signal") return el.control?.type === "signal" ? el.control.signal : null;
  if (pin.startsWith("ins:")) {
    const idx = Number(pin.slice(4));
    return Array.isArray(el.ins) ? el.ins[idx] ?? null : null;
  }
  const v = el[pin];
  return typeof v === "string" ? v : null;
}

function isFreeTempNet(name: string): boolean {
  return /_(p|n|cp|cn|in|in1|in2|a|b|s|r|q|qb|y|out|free)(_\d+)?$/i.test(name);
}

export const isSignalOutput = (pin: string) => ["out", "out_hi", "out_lo", "out_bar"].includes(pin);

export function outputConflict(circuit: CircuitIR, id: string, pin: string, name: string) {
  if (!isSignalOutput(pin)) return null;
  if (circuit.nodes.includes(name) || name === circuit.ground)
    return `${id} 的输出「${name}」与电气节点重名。请使用独立信号名，或将输出连到控制模块的输入端。`;
  if (circuit.elements.some(e => Object.keys(e).some(k =>
    isSignalOutput(k) && (e.id !== id || k !== pin) && e[k] === name)))
    return `信号「${name}」已有输出端驱动，请换一个名称。`;
  return null;
}

export function outputDiagnostics(circuit: CircuitIR) {
  return circuit.elements.flatMap(el => Object.keys(el).filter(isSignalOutput).flatMap(pin => {
    const message = el[pin] && outputConflict(circuit, el.id, pin, el[pin]);
    return message ? [{severity: "error", code: "OUT-CONFLICT", message, elements: [el.id]}] : [];
  }));
}

export function connectElementPins(
  circuit: CircuitIR,
  srcId: string,
  srcPinRaw: string | null | undefined,
  dstId: string,
  dstPinRaw: string | null | undefined
): CircuitIR | null {
  if (srcId === dstId) return null;
  // XYFlow renders overlapping source/target handles for a physical pin.
  srcPinRaw = srcPinRaw?.replace(/-tgt$/, "");
  dstPinRaw = dstPinRaw?.replace(/-tgt$/, "");
  // Support connecting directly to a junction node `__junc_<net>_<idx>`
  const juncNetOf = (id: string) => {
    const m = id.match(/^__junc_(.+)_(?:\d+|tap|tx)$/);
    return m ? m[1] : null;
  };
  const srcJuncNet = juncNetOf(srcId);
  const dstJuncNet = juncNetOf(dstId);
  if (srcJuncNet && dstJuncNet) return null;
  if (srcJuncNet && isSignalOutput(dstPinRaw?.replace(/^pin:/, "") ?? "")) return null;
  if (dstJuncNet && isSignalOutput(srcPinRaw?.replace(/^pin:/, "") ?? "")) return null;
  if (srcJuncNet) {
    const dst = circuit.elements.find((e) => e.id === dstId);
    if (!dst) return null;
    const dstPin = dstPinRaw?.replace(/^pin:/, "") || "p";
    return updateElementPin(circuit, dstId, dstPin, srcJuncNet);
  }
  if (dstJuncNet) {
    const src = circuit.elements.find((e) => e.id === srcId);
    if (!src) return null;
    const srcPin = srcPinRaw?.replace(/^pin:/, "") || "p";
    return updateElementPin(circuit, srcId, srcPin, dstJuncNet);
  }

  const src = circuit.elements.find((e) => e.id === srcId);
  const dst = circuit.elements.find((e) => e.id === dstId);
  if (!src || !dst) return null;

  const srcPin = srcPinRaw?.replace(/^pin:/, "") || ("out" in src ? "out" : src.kind === "diode" ? "cathode" : "n");
  const dstPin = dstPinRaw?.replace(/^pin:/, "") || ("in" in dst ? "in" : dst.kind === "comparator" ? "inp" : dst.kind === "diode" ? "anode" : "p");

  const srcNet = getPinValue(src, srcPin);
  const dstNet = getPinValue(dst, dstPin);

  // A signal output drives a receiver, regardless of drag direction.
  // Never rename the driver (and strand its other loads) or a power node.
  const srcOut = isSignalOutput(srcPin);
  const dstOut = isSignalOutput(dstPin);
  if (srcOut || dstOut) {
    if (srcOut && dstOut) return null;
    const [driver, output, receiver, input] = srcOut
      ? [src, srcPin, dst, dstPin] as const : [dst, dstPin, src, srcPin] as const;
    const port = getDevicePorts(receiver, circuit.ground).find(p => p.id === input);
    if (port?.role !== "signal") return null;
    const name = getPinValue(driver, output);
    if (!name) return null;
    const signal = outputConflict(circuit, driver.id, output, name)
      ? nextUniqueNet(circuit, `${driver.id.toLowerCase()}_${output}`) : name;
    const next = signal === name ? circuit : updateElementPin(circuit, driver.id, output, signal);
    return getPinValue(receiver, input) === signal ? circuit : updateElementPin(next, receiver.id, input, signal);
  }
  if (srcNet && srcNet === dstNet) return circuit;
  const srcSignal = getDevicePorts(src, circuit.ground).find(p => p.id === srcPin)?.role === "signal";
  const dstSignal = getDevicePorts(dst, circuit.ground).find(p => p.id === dstPin)?.role === "signal";
  if (srcSignal && dstSignal) return null;
  if (srcSignal && !dstSignal && dstNet) return updateElementPin(circuit, srcId, srcPin, dstNet);
  if (dstSignal && !srcSignal && srcNet) return updateElementPin(circuit, dstId, dstPin, srcNet);
  if (srcNet && dstPin === "control.signal") return updateElementPin(circuit, dstId, dstPin, srcNet);
  if (dstNet && srcPin === "control.signal") return updateElementPin(circuit, srcId, srcPin, dstNet);
  if (!srcNet || !dstNet) return null;

  let sharedNet = srcNet || dstNet;
  if (srcNet && dstNet) {
    if (isFreeTempNet(srcNet) && !isFreeTempNet(dstNet)) {
      sharedNet = dstNet;
    } else if (!isFreeTempNet(srcNet) && isFreeTempNet(dstNet)) {
      sharedNet = srcNet;
    } else if (isFreeTempNet(srcNet) && isFreeTempNet(dstNet)) {
      sharedNet = nextUniqueNet(circuit, "net");
    } else {
      sharedNet = srcNet;
    }
  }
  if (!sharedNet) return null;

  let next = updateElementPin(circuit, srcId, srcPin, sharedNet);
  next = updateElementPin(next, dstId, dstPin, sharedNet);
  return next;
}

export function disconnectEdgeInCircuit(
  circuit: CircuitIR,
  targetId: string,
  netName: string,
  pin?: string
): CircuitIR {
  const dst = circuit.elements.find((e) => e.id === targetId);
  if (!dst) return circuit;
  const fresh = nextUniqueNet(circuit, `${targetId.toLowerCase()}_free`);

  if (pin) {
    if (getPinValue(dst, pin) !== netName) return circuit;
    return updateElementPin(circuit, targetId, pin, fresh);
  }
  if (Array.isArray(dst.ins) && dst.ins.includes(netName)) {
    return updateElementPin(circuit, targetId, `ins:${dst.ins.indexOf(netName)}`, fresh);
  }
  if (dst.control?.type === "signal" && dst.control.signal === netName) {
    return updateElementPin(circuit, targetId, "control.signal", fresh);
  }

  for (const field of ["p", "n", "anode", "cathode", "in", "inp", "inn", "vref", "vfb", "cp", "cn", "p1", "n1", "p2", "n2", "set", "reset"]) {
    if (dst[field] === netName) {
      return updateElementPin(circuit, targetId, field, fresh);
    }
  }
  return circuit;
}

export function getEditablePinFields(el: CircuitElement): Array<{ field: string; label: string; value: string }> {
  const out: Array<{ field: string; label: string; value: string }> = [];
  if (el.kind === "diode") {
    out.push({ field: "anode", label: "阳极 (A+)", value: String(el.anode ?? "") });
    out.push({ field: "cathode", label: "阴极 (K−)", value: String(el.cathode ?? "") });
  } else if (el.kind === "vcvs" || el.kind === "vccs") {
    out.push({ field: "cp", label: "控制正 (cp+)", value: String(el.cp ?? "") });
    out.push({ field: "cn", label: "控制负 (cn−)", value: String(el.cn ?? "") });
    out.push({ field: "p", label: "输出正 (p+)", value: String(el.p ?? "") });
    out.push({ field: "n", label: "输出负 (n−)", value: String(el.n ?? "") });
  } else if (el.kind === "transformer") {
    out.push({ field: "p1", label: "原边同名端 (•p1)", value: String(el.p1 ?? "") });
    out.push({ field: "n1", label: "原边异名端 (n1)", value: String(el.n1 ?? "") });
    out.push({ field: "p2", label: "副边同名端 (•p2)", value: String(el.p2 ?? "") });
    out.push({ field: "n2", label: "副边异名端 (n2)", value: String(el.n2 ?? "") });
  } else if ("p" in el && "n" in el) {
    out.push({ field: "p", label: "正端 (p+)", value: String(el.p ?? "") });
    out.push({ field: "n", label: "负端 (n−)", value: String(el.n ?? "") });
    if (el.kind === "pwl_switch" && el.control?.type === "signal") {
      out.push({ field: "control.signal", label: "控制信号 (G)", value: String(el.control.signal ?? "") });
    }
  } else if (el.kind === "sr_latch") {
    out.push({ field: "set", label: "置位 (S)", value: String(el.set ?? "") });
    out.push({ field: "reset", label: "复位 (R)", value: String(el.reset ?? "") });
    out.push({ field: "out", label: "输出 (Q)", value: String(el.out ?? "") });
    if (el.out_bar) out.push({ field: "out_bar", label: "反相输出 (Q̄)", value: String(el.out_bar ?? "") });
  } else if (el.kind === "net_label") {
    out.push({ field: "net", label: "绑定网络/信号 (net)", value: String(el.net ?? "") });
  } else if (el.kind === "compensator") {
    out.push({ field: "vref", label: "参考正端 (vref+)", value: String(el.vref ?? "") });
    out.push({ field: "vfb", label: "反馈负端 (vfb−)", value: String(el.vfb ?? "") });
    out.push({ field: "out", label: "补偿输出 (out)", value: String(el.out ?? "") });
  } else if (el.kind === "deadtime") {
    out.push({ field: "in", label: "输入 PWM (in)", value: String(el.in ?? "") });
    out.push({ field: "out_hi", label: "上管驱动 (out_hi)", value: String(el.out_hi ?? "") });
    out.push({ field: "out_lo", label: "下管驱动 (out_lo)", value: String(el.out_lo ?? "") });
  } else if (el.kind === "summer" || MULTI_INPUT_LOGIC_KINDS.has(el.kind)) {
    if ("out" in el) out.push({ field: "out", label: "输出信号 (out)", value: String(el.out ?? "") });
  } else {
    if ("in" in el) out.push({ field: "in", label: "输入 (in)", value: String(el.in ?? "") });
    if ("inp" in el) out.push({ field: "inp", label: "同相输入 (inp+)", value: String(el.inp ?? "") });
    if ("inn" in el) out.push({ field: "inn", label: "反相输入 (inn−)", value: String(el.inn ?? "") });
    if ("out" in el) out.push({ field: "out", label: "输出信号 (out)", value: String(el.out ?? "") });
  }
  return out;
}

// ============================================================================
// M11 CAD Free-Drawing Primitives: Rotate, Mirror, Copy/Paste, Batch Delete,
// Wire Offsets & Subcircuit Macro Grouping / Instantiation
// ============================================================================

export function rotateElementsInCircuit(
  circuit: CircuitIR,
  ids: string[],
  deltaDeg = 90
): CircuitIR {
  if (ids.length === 0) return circuit;
  const layout = { ...(circuit.layout ?? {}) };
  for (const id of ids) {
    const cur = layout[id] ?? {};
    const nextRot = ((((cur.rot ?? 0) + deltaDeg) % 360) + 360) % 360;
    layout[id] = { ...cur, rot: nextRot };
  }
  return { ...circuit, layout };
}

export function flipElementsInCircuit(
  circuit: CircuitIR,
  ids: string[],
  axis: "x" | "y"
): CircuitIR {
  if (ids.length === 0) return circuit;
  const layout = { ...(circuit.layout ?? {}) };
  for (const id of ids) {
    const cur = layout[id] ?? {};
    layout[id] =
      axis === "x"
        ? { ...cur, flipX: !cur.flipX }
        : { ...cur, flipY: !cur.flipY };
  }
  return { ...circuit, layout };
}

export function deleteElementsFromCircuit(circuit: CircuitIR, ids: string[]): CircuitIR {
  if (ids.length === 0) return circuit;
  const delSet = new Set(ids);
  const remaining = circuit.elements.filter((e) => !delSet.has(e.id));
  const layout = { ...(circuit.layout ?? {}) };
  for (const id of ids) delete layout[id];
  const groups = (circuit.groups ?? [])
    .filter((g) => !delSet.has(g.id))
    .map((g) => ({ ...g, members: g.members.filter((m) => !delSet.has(m)) }))
    .filter((g) => g.members.length >= 2);
  const seenRegions = new Set<string>();
  const regions = circuit.regions?.map(r => ({...r, members: r.members.filter(id => !delSet.has(id))}))
    .filter(r => {
      const key = JSON.stringify([...r.members].sort());
      if (!r.members.length || seenRegions.has(key)) return false;
      seenRegions.add(key);
      return true;
    });
  return pruneUnusedNets({ ...circuit, elements: remaining, layout, groups, regions });
}

export function duplicateElementsInCircuit(
  circuit: CircuitIR,
  sourceElements: CircuitElement[],
  sourceLayout: Record<string, { x?: number; y?: number; rot?: number; flipX?: boolean; flipY?: boolean }>,
  offsetPx = { x: 48, y: 48 }
): { circuit: CircuitIR; newIds: string[] } {
  if (sourceElements.length === 0) return { circuit, newIds: [] };
  const gnd = circuit.ground || "gnd";
  const usedIds = new Set(circuit.elements.map((e) => e.id));
  const usedNets = new Set([...circuit.nodes, ...(circuit.signals ?? [])]);

  const allocId = (baseId: string): string => {
    const m = baseId.match(/^([A-Za-z_]+)(\d*)$/);
    const prefix = m ? m[1] : baseId;
    let n = m && m[2] ? Number(m[2]) + 1 : 2;
    while (usedIds.has(`${prefix}${n}`)) n++;
    const id = `${prefix}${n}`;
    usedIds.add(id);
    return id;
  };

  // Remap nets that are strictly internal to the copied selection; preserve external / gnd / net_label nets
  const selIds = new Set(sourceElements.map((e) => e.id));
  const extNets = new Set<string>([gnd]);
  for (const e of circuit.elements) {
    if (selIds.has(e.id)) continue;
    for (const k of ["p", "n", "anode", "cathode", "cp", "cn", "p1", "n1", "p2", "n2", "out", "out_bar", "out_hi", "out_lo", "in", "inp", "inn", "vref", "vfb", "set", "reset", "net"]) {
      if (typeof e[k] === "string") extNets.add(e[k]);
    }
    if (Array.isArray(e.ins)) for (const s of e.ins) extNets.add(s);
    if (e.control?.type === "signal" && e.control.signal) extNets.add(e.control.signal);
  }

  // A duplicated driver needs its own net even when the original has external loads.
  // Receivers copied with it follow the new driver. Other loads stay on the original.
  for (const element of sourceElements) {
    for (const field of Object.keys(element).filter(isSignalOutput)) {
      if (element[field] && element[field] !== gnd) extNets.delete(element[field]);
    }
  }
  const netMap = new Map<string, string>();
  const mapNet = (n: string): string => {
    if (n === gnd || extNets.has(n) || /^i\(.+\)$/.test(n)) return n;
    if (netMap.has(n)) return netMap.get(n)!;
    let idx = 2;
    while (usedNets.has(`${n}_${idx}`)) idx++;
    const fresh = `${n}_${idx}`;
    usedNets.add(fresh);
    netMap.set(n, fresh);
    return fresh;
  };

  const nextLayout = { ...(circuit.layout ?? {}) };
  const added: CircuitElement[] = [];
  const newIds: string[] = [];
  // Keep a copied group intact and stagger repeated pastes from the same clipboard.
  const occupied = [...Object.values(nextLayout), ...Object.values(sourceLayout)];
  const delta = { ...offsetPx };
  while (sourceElements.some(e => occupied.some(p =>
    p.x != null && p.y != null &&
    Math.abs((sourceLayout[e.id]?.x ?? 260) + delta.x - p.x) < 144 &&
    Math.abs((sourceLayout[e.id]?.y ?? 160) + delta.y - p.y) < 96
  ))) {
    delta.x += 160;
  }

  for (const raw of sourceElements) {
    const clone: CircuitElement = structuredClone(raw);
    const oldId = clone.id;
    const newId = allocId(oldId);
    clone.id = newId;
    if (clone.kind !== "net_label") {
      for (const k of ["p", "n", "anode", "cathode", "cp", "cn", "p1", "n1", "p2", "n2", "out", "out_bar", "out_hi", "out_lo", "in", "inp", "inn", "vref", "vfb", "set", "reset"]) {
        if (typeof clone[k] === "string") clone[k] = mapNet(clone[k]);
      }
      if (Array.isArray(clone.ins)) {
        clone.ins = clone.ins.map((s: string) => mapNet(s));
      }
      if (clone.control?.type === "signal" && clone.control.signal) {
        clone.control = { ...clone.control, signal: mapNet(clone.control.signal) };
      }
    }
    const prevL = sourceLayout[oldId];
    nextLayout[newId] = {
      ...(prevL ?? {}),
      pinned: undefined,
      x: (prevL?.x ?? 260) + delta.x,
      y: (prevL?.y ?? 160) + delta.y,
    };
    added.push(clone);
    newIds.push(newId);
  }

  return {
    newIds,
    circuit: pruneUnusedNets({
      ...circuit,
      elements: [...circuit.elements, ...added],
      layout: nextLayout,
    }),
  };
}

export function groupElementsIntoSubcircuit(
  circuit: CircuitIR,
  memberIds: string[],
  name?: string
): { circuit: CircuitIR; groupId: string } | null {
  const valid = memberIds.filter((id) => circuit.elements.some((e) => e.id === id));
  if (valid.length < 2) return null;
  const existing = circuit.groups ?? [];
  let idx = 1;
  while (existing.some((g) => g.id === `SUB${idx}`)) idx++;
  const groupId = `SUB${idx}`;
  const cleanName = name?.trim() || `Subcircuit ${idx}`;
  const memSet = new Set(valid);
  const nextGroups = existing
    .map((g) => ({ ...g, members: g.members.filter((m) => !memSet.has(m)) }))
    .filter((g) => g.members.length >= 2);
  nextGroups.push({ id: groupId, name: cleanName, members: valid, collapsed: true });
  return {
    groupId,
    circuit: { ...circuit, groups: nextGroups },
  };
}

export function toggleSubcircuitCollapse(circuit: CircuitIR, groupId: string): CircuitIR {
  const groups = (circuit.groups ?? []).map((g) =>
    g.id === groupId ? { ...g, collapsed: !g.collapsed } : g
  );
  return { ...circuit, groups };
}

export function ungroupSubcircuit(circuit: CircuitIR, groupId: string): CircuitIR {
  const groups = (circuit.groups ?? []).filter((g) => g.id !== groupId);
  const layout = { ...(circuit.layout ?? {}) };
  delete layout[groupId];
  return { ...circuit, groups, layout };
}

export function updateWireOffsetInCircuit(
  circuit: CircuitIR,
  edgeId: string,
  offset: number
): CircuitIR {
  const wireOffsets = { ...(circuit.wireOffsets ?? {}) };
  if (Math.abs(offset) < 0.5) {
    delete wireOffsets[edgeId];
  } else {
    wireOffsets[edgeId] = offset;
  }
  return { ...circuit, wireOffsets };
}

export type AlignMode = "left" | "top" | "center-x" | "center-y" | "dist-x" | "dist-y";

export function alignElementsInCircuit(
  circuit: CircuitIR,
  ids: string[],
  currentPos: Record<string, { x: number; y: number }>,
  mode: AlignMode
): CircuitIR {
  if (ids.length < 2) return circuit;
  const snap16 = (v: number) => Math.round(v / 16) * 16;
  const items = ids.map((id) => {
    const p = currentPos[id] ?? {
      x: circuit.layout?.[id]?.x ?? 0,
      y: circuit.layout?.[id]?.y ?? 0,
    };
    return { id, x: p.x, y: p.y };
  });

  const layout = { ...(circuit.layout ?? {}) };
  const setPos = (id: string, x: number, y: number) => {
    layout[id] = { ...(layout[id] ?? {}), x: snap16(x), y: snap16(y) };
  };

  if (mode === "left") {
    const minX = Math.min(...items.map((i) => i.x));
    for (const it of items) setPos(it.id, minX, it.y);
  } else if (mode === "top") {
    const minY = Math.min(...items.map((i) => i.y));
    for (const it of items) setPos(it.id, it.x, minY);
  } else if (mode === "center-x") {
    const avgX = items.reduce((s, i) => s + i.x, 0) / items.length;
    for (const it of items) setPos(it.id, avgX, it.y);
  } else if (mode === "center-y") {
    const avgY = items.reduce((s, i) => s + i.y, 0) / items.length;
    for (const it of items) setPos(it.id, it.x, avgY);
  } else if (mode === "dist-x" && items.length >= 3) {
    const sorted = [...items].sort((a, b) => a.x - b.x);
    const first = sorted[0].x;
    const last = sorted[sorted.length - 1].x;
    const step = (last - first) / (sorted.length - 1);
    sorted.forEach((it, idx) => setPos(it.id, first + idx * step, it.y));
  } else if (mode === "dist-y" && items.length >= 3) {
    const sorted = [...items].sort((a, b) => a.y - b.y);
    const first = sorted[0].y;
    const last = sorted[sorted.length - 1].y;
    const step = (last - first) / (sorted.length - 1);
    sorted.forEach((it, idx) => setPos(it.id, it.x, first + idx * step));
  }

  return { ...circuit, layout };
}

/**
 * One-click insert a SIMPLIS-style Middlebrook loop-gain Bode kit (`ac_source` + `bode_probe`)
 * spliced cleanly between the converter output node (`vout`) and the feedback loop input.
 */
export function insertLoopBodeKit(circuit: CircuitIR): {
  circuit: CircuitIR;
  acId: string;
  probeId: string;
} {
  const gnd = circuit.ground || "gnd";
  const outNet = circuit.nodes.includes("vout")
    ? "vout"
    : circuit.nodes.find((n) => n !== gnd) ?? "vout";
  const fbNet = nextUniqueNet(circuit, "vfb_inj");
  const acId = nextUniqueId(circuit, "VAC");
  const probeId = nextUniqueId(circuit, "BP");

  let spliced = false;
  const elements = circuit.elements.map((el) => {
    if (el.kind === "compensator" && el.vfb === outNet) {
      spliced = true;
      return { ...el, vfb: fbNet };
    }
    if (el.kind === "summer" && Array.isArray(el.ins) && el.ins.includes(outNet)) {
      spliced = true;
      return { ...el, ins: el.ins.map((s: string) => (s === outNet ? fbNet : s)) };
    }
    if (el.kind === "comparator" && (el.inn === outNet || el.inp === outNet)) {
      spliced = true;
      return {
        ...el,
        inp: el.inp === outNet ? fbNet : el.inp,
        inn: el.inn === outNet ? fbNet : el.inn,
      };
    }
    return el;
  });

  // If no direct control block touched outNet, check if an upper feedback resistor R* connects to outNet
  if (!spliced) {
    for (let i = 0; i < elements.length; i++) {
      const el = elements[i];
      if (el.kind === "resistor" && el.p === outNet && el.n !== gnd) {
        elements[i] = { ...el, p: fbNet };
        spliced = true;
        break;
      }
    }
  }

  const vacEl: CircuitElement = {
    id: acId,
    kind: "ac_source",
    p: fbNet,
    n: outNet,
    sourceType: "voltage",
    acMag: 1.0,
    acPhaseDeg: 0.0,
  };
  const bpEl: CircuitElement = {
    id: probeId,
    kind: "bode_probe",
    num: outNet,
    den: fbNet,
    source: acId,
  };

  const next = pruneUnusedNets({
    ...circuit,
    nodes: Array.from(new Set([...circuit.nodes, outNet, fbNet])),
    elements: [...elements, vacEl, bpEl],
    layout: { ...circuit.layout, [acId]: { flipX: true } },
  });
  return { circuit: next, acId, probeId };
}
